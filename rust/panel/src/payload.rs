//! Рабочий процесс обновления движка: распаковка архивов, подмена «полезной
//! нагрузки», скрипты запуска, локальное окружение uv (Python: разделы 9b/9c).
//!
//! Архивы релиза движка не содержат ни uv, ни run.sh/run.bat — менеджер сам
//! кладёт закреплённый uv в .tools/ движка и генерирует скрипты запуска. Всё
//! локально: в системные каталоги ничего не устанавливается.
//!
//! Подмена нагрузки безопасная: каждый элемент верхнего уровня архива
//! замещает одноимённый элемент в папке движка, старый откладывается рядом
//! (.swap-old) и возвращается при сбое. Модели, конфиги и окружение
//! (.venv, .python, .tools, .uv-cache, run.sh, .home) не двигаются.

use crate::fork;
use crate::util::now_f;
use serde_json::Value;
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

/// EXDEV («Cross-device link») на Linux: rename между устройствами не
/// получается, переносим копированием (как shutil.move).
const EXDEV: i32 = 18;

/// Python: UV_VERSION — закреплённая версия uv (кладётся в .tools/ движка).
pub const UV_VERSION: &str = "0.13.15";

/// Python: RUN_SH_TEMPLATE — скрипт запуска Linux (байт в байт как в Python;
/// в Python-исходнике это не-raw строка, здесь raw: содержимое одинаковое).
pub const RUN_SH_TEMPLATE: &str = r#"#!/usr/bin/env bash
# Запуск Basalt. Всё локально: Python и cuBLAS лежат внутри этой папки,
# системные библиотеки и пакеты не используются и не меняются.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$HERE"

# cuBLAS 13 из локального .venv (колесо nvidia-cublas)
CUBLAS_DIR="$(dirname "$(find "$HERE/.venv" -name 'libcublasLt.so.13' -print -quit)")"
if [ -n "$CUBLAS_DIR" ]; then
  export LD_LIBRARY_PATH="$CUBLAS_DIR${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
else
  echo "run.sh: cuBLAS не найден в .venv — запустите: .tools/uv pip install --python .venv/bin/python nvidia-cublas" >&2
  exit 1
fi

# кэш движка (~/.cache/basalt) держим внутри папки движка
export HOME="$HERE/.home"
mkdir -p "$HOME"

exec "$HERE/bin/basalt" serve --config "$HERE/basalt_config.json" "$@"
"#;

/// Python: RUN_BAT_TEMPLATE — скрипт запуска Windows (в Python-исходнике
/// обратные слэши удвоены экранированием; здесь raw-строка уже с одним
/// слэшем, как получается в файле Python). Пишется на всех платформах
/// (Python — тоже), на Windows с CRLF.
pub const RUN_BAT_TEMPLATE: &str = r#"@echo off
rem Запуск Basalt. Всё локально: Python и DLL cuBLAS лежат внутри этой папки,
rem системные библиотеки и пакеты не используются и не меняются.
cd /d "%~dp0"
set "PATH=%CD%\.venv\Lib\site-packages\nvidia\cu13\bin\x86_64;%PATH%"
if not exist ".home" mkdir ".home"
set "USERPROFILE=%CD%\.home"
set "HOME=%CD%\.home"
bin\basalt.exe serve --config "%CD%\basalt_config.json" %*
"#;

// -------------------------------------------------------------  файловые помощники

/// Перенос файла/каталога: rename, а при переходе между устройствами —
/// рекурсивное копирование (Python: shutil.move).
pub(crate) fn move_path(src: &Path, dst: &Path) -> std::io::Result<()> {
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(EXDEV) => copy_tree(src, dst),
        Err(e) => Err(e),
    }
}

/// Рекурсивное копирование дерева каталогов и файлов.
fn copy_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    let md = fs::metadata(src)?;
    if md.is_dir() {
        fs::create_dir_all(dst)?;
        for e in fs::read_dir(src)? {
            let e = e?;
            copy_tree(&e.path(), &dst.join(e.file_name()))?;
        }
        Ok(())
    } else if md.is_file() {
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(src, dst)?;
        Ok(())
    } else {
        Err(std::io::Error::other("не обычный файл и не каталог"))
    }
}

/// Python: `_http_download` — скачивает url в файл dest; on_progress(got)
/// примерно раз в секунду. Возвращает скачано байт. Ошибки — в форме str(e)
/// Python (py_like_err из dl.rs): их workers пишут в VER/UPD дословно.
pub(crate) fn http_download(url: &str, dest: &Path, on_progress: &dyn Fn(i64)) -> Result<u64, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(120))
        .timeout_read(Duration::from_secs(120))
        .build();
    let resp = agent
        .get(url)
        .set(
            "User-Agent",
            &format!("basalt-manager/{}", crate::state::MANAGER_VERSION),
        )
        .call()
        .map_err(|e| crate::dl::py_like_err(&e))?;
    let mut reader = resp.into_reader();
    let mut file = fs::File::create(dest).map_err(|e| format!("{e}"))?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut got: u64 = 0;
    let mut last = now_f();
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                file.write_all(&buf[..n])
                    .map_err(|e| format!("{e}"))?;
                got += n as u64;
                let now = now_f();
                if now - last >= 1.0 {
                    on_progress(got as i64);
                    last = now;
                }
            }
            Err(e) => return Err(format!("{e}")),
        }
    }
    on_progress(got as i64);
    Ok(got)
}

/// Python: `new_tree_dir` — временная папка распаковки нового дерева
/// при обновлении/откате (сосед папки движка).
pub(crate) fn new_tree_dir(engine: &Path) -> PathBuf {
    let parent = engine.parent().unwrap_or_else(|| Path::new("."));
    let name = engine
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "Basalt".to_string());
    parent.join(format!("{name}.new-tmp"))
}

// -------------------------------------------------------------  распаковка архивов

/// Путь безопасен: относительный и без компонентов «..» (Python: проверка
/// в `_extract_safe` и filter="data" у tarfile).
fn safe_rel(p: &Path) -> bool {
    if p.is_absolute() {
        return false;
    }
    !p.components()
        .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
}

/// gzip или обычный tar — по магии в первых двух байтах (Python:
/// tarfile.open определяет сжатие сам). Читаем магию и возвращаемся к
/// нулю: GzDecoder получит весь поток.
fn open_maybe_gz(file: fs::File) -> std::io::Result<Box<dyn Read>> {
    use std::io::Seek;
    let mut f = file;
    let mut magic = [0u8; 2];
    let n = f.read(&mut magic)?;
    let is_gz = n == 2 && magic == [0x1f, 0x8b];
    f.seek(std::io::SeekFrom::Start(0))?;
    let br = std::io::BufReader::new(f);
    Ok(if is_gz {
        Box::new(flate2::read::GzDecoder::new(br))
    } else {
        Box::new(br)
    })
}

/// Python: `_extract_safe` — распаковка архива с защитой от path traversal
/// (абсолютные пути и «..»). .zip — только ветка Windows-релизов, на Linux
/// архивы всегда .tar.gz; поддерживаем оба, как Python.
pub(crate) fn extract_safe(src: &Path, tmp: &Path) -> Result<(), String> {
    if src
        .extension()
        .map(|e| e.eq_ignore_ascii_case("zip"))
        .unwrap_or(false)
    {
        return extract_zip(src, tmp);
    }
    let file = fs::File::open(src)
        .map_err(|e| format!("не удалось открыть архив {}: {e}", src.display()))?;
    let reader = open_maybe_gz(file).map_err(|e| format!("{e}"))?;
    let mut archive = tar::Archive::new(reader);
    let entries = archive
        .entries()
        .map_err(|e| format!("архив не открывается как tar: {e}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("повреждённый архив: {e}"))?;
        let path = entry
            .path()
            .map_err(|e| format!("повреждённый архив: {e}"))?
            .to_path_buf();
        if !safe_rel(&path) {
            return Err(format!("небезопасный путь в архиве: {}", path.display()));
        }
        // символьные ссылки и жёсткие связи — как filter="data": цель должна
        // быть внутри каталога распаковки
        if entry.header().entry_type().is_symlink() {
            if let Ok(Some(target)) = entry.header().link_name() {
                if !safe_rel(&target) {
                    return Err(format!("небезопасный путь в архиве: {}", target.display()));
                }
            }
        }
        entry
            .unpack_in(tmp)
            .map_err(|e| format!("не удалось распаковать {}: {e}", path.display()))?;
    }
    Ok(())
}

/// zip-распаковка: сначала проверка всех имён (как Python: namelist до
/// extractall), затем запись файлов.
fn extract_zip(src: &Path, tmp: &Path) -> Result<(), String> {
    let file =
        fs::File::open(src).map_err(|e| format!("не удалось открыть архив {}: {e}", src.display()))?;
    let mut zf =
        zip::ZipArchive::new(file).map_err(|e| format!("архив не открывается как zip: {e}"))?;
    let mut names: Vec<String> = Vec::with_capacity(zf.len());
    for i in 0..zf.len() {
        let name = zf.name_for_index(i).map(|s| s.to_string()).unwrap_or_default();
        let p = Path::new(&name);
        if !safe_rel(&p) {
            return Err(format!("небезопасный путь в архиве: {name}"));
        }
        names.push(name);
    }
    for i in 0..zf.len() {
        let mut entry = zf
            .by_index(i)
            .map_err(|e| format!("повреждённый архив: {e}"))?;
        let name = names[i].clone();
        let p = Path::new(&name);
        let dst = tmp.join(p);
        if name.ends_with('/') {
            let _ = fs::create_dir_all(&dst);
            continue;
        }
        if let Some(parent) = dst.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let mut out = fs::File::create(&dst).map_err(|e| format!("{e}"))?;
        std::io::copy(&mut entry, &mut out).map_err(|e| format!("{e}"))?;
    }
    Ok(())
}

// -------------------------------------------------------------  подмена нагрузки

/// Python: `_swap_payload` — подменяет «полезную нагрузку» версии движка из
/// распакованного дерева. Каждый элемент верхнего уровня архива (bin/, serve/,
/// docs/, uv.lock …) замещает одноимённый элемент в папке движка. Всё
/// остальное в папке движка (models/, basalt_config.json, .venv, .python,
/// .tools, .uv-cache, run.sh, run.bat, .home) не трогается.
///
/// Замена безопасная: старый элемент сначала откладывается рядом
/// (.swap-old), и только после успешного переноса нового удаляется. При
/// сбое старый элемент возвращается на место — дерево не остаётся
/// «наполовину».
pub(crate) fn swap_payload(root: &Path, engine: &Path) -> Result<(), String> {
    let kids = fs::read_dir(root).map_err(|e| format!("{e}"))?;
    let mut names: Vec<String> = Vec::new();
    for e in kids {
        let Ok(e) = e else { continue };
        names.push(e.file_name().to_string_lossy().to_string());
    }
    names.sort(); // Python: sorted(root.iterdir())
    for name in names {
        let src = root.join(&name);
        let target = engine.join(&name);
        let old = engine.join(format!("{name}.swap-old"));
        // предыдущий .swap-old (если остался от сбоя) убираем
        let meta = fs::symlink_metadata(&old).ok();
        if let Some(m) = &meta {
            if m.is_dir() && !m.file_type().is_symlink() {
                let _ = fs::remove_dir_all(&old);
            } else {
                let _ = fs::remove_file(&old);
            }
        }
        let had = fs::symlink_metadata(&target).is_ok();
        if had {
            fs::rename(&target, &old).map_err(|e| format!("{e}"))?;
        }
        if let Err(e) = move_path(&src, &target) {
            if had {
                let _ = fs::rename(&old, &target); // сбой — возвращаем старый элемент
            }
            return Err(format!("{e}"));
        }
        if had {
            let m = fs::symlink_metadata(&old).ok();
            match m {
                Some(m) if m.is_dir() && !m.file_type().is_symlink() => {
                    let _ = fs::remove_dir_all(&old);
                }
                Some(_) => {
                    let _ = fs::remove_file(&old);
                }
                None => {}
            }
        }
    }
    Ok(())
}

// -------------------------------------------------------------  окружение uv

/// Python: `_env_lock` — «замок» зависимостей дерева: (имя файла, хэш) или
/// None. У форков Ada и Blackwell это uv.lock, у форка Ampere — requirements.txt.
pub(crate) fn env_lock(engine: &Path) -> Option<(String, Option<String>)> {
    for name in ["uv.lock", "requirements.txt"] {
        let p = engine.join(name);
        if p.is_file() {
            let sha = fs::read(&p)
                .ok()
                .map(|data| crate::sha::hex(&crate::sha::sha256(&data)));
            return Some((name.to_string(), sha));
        }
    }
    None
}

/// Python: `_managed_python` — путь к управляющему Python 3.12 внутри
/// engine/.python/ (сортировка имён, как у Python: glob sorted).
pub(crate) fn managed_python(engine: &Path) -> Option<PathBuf> {
    let dir = engine.join(".python");
    let rd = fs::read_dir(&dir).ok()?;
    let mut cands: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && p.file_name()
                    .map(|n| n.to_string_lossy().starts_with("cpython-3.12"))
                    .unwrap_or(false)
        })
        .collect();
    cands.sort();
    for d in cands {
        // Python: python.exe внутри cpython-3.12* на Windows, bin/python3.12 на unix
        #[cfg(windows)]
        let py = d.join("python.exe");
        #[cfg(unix)]
        let py = d.join("bin").join("python3.12");
        if py.is_file() {
            return Some(py);
        }
    }
    None
}

/// Хвост вывода команды как у Python: `(stderr or stdout or '').strip()[-300:]`.
fn tail300(stderr: &str, stdout: &str) -> String {
    let s = if stderr.is_empty() { stdout } else { stderr };
    let t = s.trim();
    let chars: Vec<char> = t.chars().collect();
    let start = chars.len().saturating_sub(300);
    chars[start..].iter().collect()
}

/// Результат запуска команды с захватом вывода и таймаутом (Python:
/// subprocess.run(capture_output=True, text=True, timeout=N)).
struct CmdOut {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    timed_out: bool,
}

/// Запуск с таймаутом: опрос try_wait, по истечении — kill. Таймаут — редкий
/// путь (uv подвисает на час+); сообщение приближено к TimeoutExpired Python.
fn run_capture(
    program: &str,
    args: &[String],
    cwd: &Path,
    envs: &[(&str, String)],
    timeout: Duration,
) -> Result<CmdOut, String> {
    // crate::proc::cmd — CREATE_NO_WINDOW на Windows (Python: _no_console): uv
    // не должен мелькать окном терминала на всё время установки движка
    let mut cmd = crate::proc::cmd(program);
    cmd.args(args)
        .current_dir(cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().map_err(|e| format!("{e}"))?;
    // Трубки вычитываются в отдельных потоках: ребёнок с выводом больше
    // pipe-буфера (~64 КБ: uv sync/pip, cuBLAS) блокируется на записи, а
    // чтение «после wait» превращало это в deadlock до самого таймаута.
    let th_so = child.stdout.take().map(|mut h| {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = std::io::Read::read_to_end(&mut h, &mut b);
            b
        })
    });
    let th_se = child.stderr.take().map(|mut h| {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = std::io::Read::read_to_end(&mut h, &mut b);
            b
        })
    });
    let start = Instant::now();
    let st = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    // потоки-читатели завершатся сами: kill закрывает трубки
                    let so = th_so.and_then(|t| t.join().ok()).unwrap_or_default();
                    let se = th_se.and_then(|t| t.join().ok()).unwrap_or_default();
                    return Ok(CmdOut {
                        code: None,
                        stdout: String::from_utf8_lossy(&so).to_string(),
                        stderr: String::from_utf8_lossy(&se).to_string(),
                        timed_out: true,
                    });
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(format!("{e}")),
        }
    };
    let so = th_so.and_then(|t| t.join().ok()).unwrap_or_default();
    let se = th_se.and_then(|t| t.join().ok()).unwrap_or_default();
    Ok(CmdOut {
        code: st.code(),
        stdout: String::from_utf8_lossy(&so).to_string(),
        stderr: String::from_utf8_lossy(&se).to_string(),
        timed_out: false,
    })
}

/// repr списка команд как у Python: "['a', 'b']" (кавычки одинарные, как
/// repr() у str; экранирование вложенных кавычек опускаем — пути их не содержат).
fn python_list_repr(program: &str, args: &[String]) -> String {
    let mut parts = vec![format!("'{program}'")];
    parts.extend(args.iter().map(|a| format!("'{a}'")));
    format!("[{}]", parts.join(", "))
}

/// Python: `ensure_uv` — кладёт uv в .tools/ движка (всё локально, в систему
/// ничего не ставится). Если uv уже есть — ничего не делает.
pub(crate) fn ensure_uv(engine: &Path, update_dir: &Path) -> (bool, String) {
    #[cfg(windows)]
    let uv = engine.join(".tools").join("uv.exe");
    #[cfg(unix)]
    let uv = engine.join(".tools").join("uv");
    if uv.is_file() {
        return (true, "uv уже есть".to_string());
    }
    let url = {
        // Python: на Windows всегда msvc-zip (архитектура одна — x86_64)
        #[cfg(windows)]
        let name = "uv-x86_64-pc-windows-msvc.zip";
        #[cfg(unix)]
        let name = if read_machine() == "aarch64" {
            "uv-aarch64-unknown-linux-gnu.tar.gz"
        } else {
            "uv-x86_64-unknown-linux-gnu.tar.gz"
        };
        format!("https://github.com/astral-sh/uv/releases/download/{UV_VERSION}/{name}")
    };
    let _ = fs::create_dir_all(update_dir);
    #[cfg(windows)]
    let dest = update_dir.join("uv.zip");
    #[cfg(unix)]
    let dest = update_dir.join("uv.tar.gz");
    let res = (|| -> Result<(), String> {
        http_download(&url, &dest, &|_| {})?;
        let tools = engine.join(".tools");
        fs::create_dir_all(&tools).map_err(|e| format!("{e}"))?;
        #[cfg(windows)]
        {
            // Python: zipfile — uv.exe/uvx.exe из архива (без chmod: PE и так
            // исполняемый); каталоги (имя с «/») пропускаются
            let file = fs::File::open(&dest).map_err(|e| format!("{e}"))?;
            let mut zf = zip::ZipArchive::new(file).map_err(|e| format!("{e}"))?;
            for i in 0..zf.len() {
                let mut item = zf.by_index(i).map_err(|e| format!("{e}"))?;
                let name = item.name().to_string();
                if name.ends_with('/') {
                    continue;
                }
                let base = name.rsplit('/').next().unwrap_or("");
                if base != "uv.exe" && base != "uvx.exe" {
                    continue;
                }
                let mut data = Vec::new();
                item.read_to_end(&mut data).map_err(|e| format!("{e}"))?;
                fs::write(tools.join(base), &data).map_err(|e| format!("{e}"))?;
            }
        }
        #[cfg(unix)]
        {
            let file = fs::File::open(&dest).map_err(|e| format!("{e}"))?;
            let reader = open_maybe_gz(file).map_err(|e| format!("{e}"))?;
            let mut archive = tar::Archive::new(reader);
            let entries = archive.entries().map_err(|e| format!("{e}"))?;
            for entry in entries {
                let mut entry = entry.map_err(|e| format!("{e}"))?;
                let path = entry.path().map_err(|e| format!("{e}"))?.to_path_buf();
                let Some(base) = path.file_name().map(|s| s.to_string_lossy().to_string()) else {
                    continue;
                };
                if (base == "uv" || base == "uvx") && entry.header().entry_type().is_file() {
                    let mut data = Vec::new();
                    entry.read_to_end(&mut data).map_err(|e| format!("{e}"))?;
                    let p = tools.join(&base);
                    fs::write(&p, &data).map_err(|e| format!("{e}"))?;
                    use std::os::unix::fs::PermissionsExt;
                    let _ = fs::set_permissions(&p, fs::Permissions::from_mode(0o755));
                }
            }
        }
        Ok(())
    })();
    let _ = fs::remove_file(&dest);
    if let Err(e) = res {
        return (false, format!("не удалось скачать/распаковать uv: {e}"));
    }
    if !uv.is_file() {
        return (false, "uv не нашёлся в архиве".to_string());
    }
    (true, format!("uv {UV_VERSION} установлен в .tools/"))
}

/// Архитектура хоста (Python: platform.machine().lower()): бинарник
/// компилируется под ту же машину, поэтому cfg!(target_arch) достаточен.
/// Общий с manager.rs (имена файлов релизов панели).
pub(crate) fn read_machine() -> String {
    if cfg!(target_arch = "aarch64") {
        "aarch64".to_string()
    } else {
        "x86_64".to_string()
    }
}

/// Python: `sync_env` — локальное окружение: .venv + управляющий Python 3.12
/// в .python/ + cuBLAS/NVRTC. За пределы папки движка ничего не уходит:
/// UV_PYTHON_INSTALL_DIR=.python, UV_CACHE_DIR=.uv-cache, системный Python
/// не используется.
pub(crate) fn sync_env(engine: &Path) -> (bool, String) {
    #[cfg(windows)]
    let uv = engine.join(".tools").join("uv.exe");
    #[cfg(unix)]
    let uv = engine.join(".tools").join("uv");
    if !uv.is_file() {
        return (false, "нет .tools/uv — сначала установите uv".to_string());
    }
    let Some((lock_name, _lock_sha)) = env_lock(engine) else {
        return (
            false,
            "в дереве движка нет ни uv.lock, ни requirements.txt — не из чего собирать окружение"
                .to_string(),
        );
    };
    let envs = vec![
        ("UV_PYTHON_INSTALL_DIR", engine.join(".python").display().to_string()),
        ("UV_CACHE_DIR", engine.join(".uv-cache").display().to_string()),
    ];
    let uv_s = uv.display().to_string();
    let mut py = managed_python(engine);
    if py.is_none() {
        let args = vec!["python".to_string(), "install".into(), "3.12".into()];
        let r = run_capture(&uv_s, &args, engine, &envs, Duration::from_secs(1800));
        match r {
            Err(e) => return (false, format!("uv python install 3.12: {e}")),
            Ok(out) if out.timed_out => return (false, timeout_msg(&uv_s, &args, 1800)),
            Ok(out) if out.code != Some(0) => {
                return (false, format!("uv python install 3.12: {}", tail300(&out.stderr, &out.stdout)))
            }
            Ok(_) => {}
        }
        py = managed_python(engine);
        if py.is_none() {
            return (false, "управляющий Python 3.12 не найден в .python/".to_string());
        }
    }
    let py_s = py.as_ref().unwrap().display().to_string();
    // Python: .venv\Scripts\python.exe на Windows, .venv/bin/python на unix
    #[cfg(windows)]
    let venv_py = engine.join(".venv").join("Scripts").join("python.exe");
    #[cfg(unix)]
    let venv_py = engine.join(".venv").join("bin").join("python");
    let (cmd, what): (Vec<String>, String) = if lock_name == "uv.lock" {
        (vec!["sync".into(), "--python".into(), py_s.clone()], "uv sync".to_string())
    } else {
        // requirements.txt: uv sync не годится (нет проекта), ставим список
        // в свой .venv — если его ещё нет, создаём из управляющего Python
        let args_venv = vec!["venv".to_string(), "--python".into(), py_s.clone(), ".venv".into()];
        if !venv_py.is_file() {
            let r = run_capture(&uv_s, &args_venv, engine, &envs, Duration::from_secs(600));
            match r {
                Err(e) => return (false, format!("uv venv: {e}")),
                Ok(out) if out.timed_out => return (false, timeout_msg(&uv_s, &args_venv, 600)),
                Ok(out) if out.code != Some(0) => {
                    return (false, format!("uv venv: {}", tail300(&out.stderr, &out.stdout)))
                }
                Ok(_) => {}
            }
        }
        (
            vec!["pip".into(), "install".into(), "--python".into(), venv_py.display().to_string(),
                 "-r".into(), "requirements.txt".into()],
            "uv pip install -r requirements.txt".to_string(),
        )
    };
    let r = run_capture(&uv_s, &cmd, engine, &envs, Duration::from_secs(3600));
    match r {
        Err(e) => return (false, format!("{what}: {e}")),
        Ok(out) if out.timed_out => return (false, timeout_msg(&uv_s, &cmd, 3600)),
        Ok(out) if out.code != Some(0) => {
            return (false, format!("{what}: {}", tail300(&out.stderr, &out.stdout)))
        }
        Ok(_) => {}
    }
    // cuBLAS и NVRTC нет ни в uv.lock, ни в requirements.txt, но движок
    // загружает их во время работы
    let args_cublas = vec!["pip".to_string(), "install".into(), "--python".into(),
                           venv_py.display().to_string(), "nvidia-cublas".into(),
                           "nvidia-cuda-nvrtc".into()];
    let r = run_capture(&uv_s, &args_cublas, engine, &envs, Duration::from_secs(3600));
    match r {
        Err(e) => return (false, format!("uv pip install nvidia-cublas: {e}")),
        Ok(out) if out.timed_out => {
            return (false, timeout_msg(&uv_s, &args_cublas, 3600))
        }
        Ok(out) if out.code != Some(0) => {
            return (
                false,
                format!("uv pip install nvidia-cublas: {}", tail300(&out.stderr, &out.stdout)),
            )
        }
        Ok(_) => {}
    }
    (true, "окружение готово (.venv, .python, cuBLAS)".to_string())
}

/// Готово ли локальное окружение движка НА САМОМ ДЕЛЕ: .venv с Python и
/// cuBLAS/NVRTC на местах. Одного «замка» (uv.lock) мало: при переустановке
/// движка с неизменным lock шаг sync_env пропускался, и сервер падал с
/// «cuBLAS 13 did not load». Используется как дополнительный триггер sync.
pub(crate) fn env_ready(engine: &Path) -> bool {
    #[cfg(windows)]
    let venv_py = engine.join(".venv").join("Scripts").join("python.exe");
    #[cfg(not(windows))]
    let venv_py = engine.join(".venv").join("bin").join("python");
    if !venv_py.is_file() {
        return false;
    }
    #[cfg(windows)]
    {
        // тот же путь, который run.bat добавляет в PATH
        engine
            .join(".venv")
            .join("Lib")
            .join("site-packages")
            .join("nvidia")
            .join("cu13")
            .join("bin")
            .join("x86_64")
            .join("cublasLt64_13.dll")
            .is_file()
    }
    #[cfg(not(windows))]
    crate::server::cublas_ld_path(engine).is_some()
}

/// Сообщение таймаута как у Python-ного TimeoutExpired (приближение).
fn timeout_msg(program: &str, args: &[String], secs: u64) -> String {
    format!(
        "Command '{}' timed out after {secs} seconds",
        python_list_repr(program, args)
    )
}

/// Python: `write_run_scripts` — генерирует скрипты запуска (в архивах
/// релиза их нет).
pub(crate) fn write_run_scripts(engine: &Path) -> std::io::Result<()> {
    // Python пишет оба скрипта на всех платформах в текстовом режиме: на
    // Windows каждый «\n» становится «\r\n» (run.bat без CRLF cmd не
    // принимает); chmod — только unix
    #[cfg(windows)]
    {
        fs::write(engine.join("run.sh"), RUN_SH_TEMPLATE.replace('\n', "\r\n"))?;
        fs::write(engine.join("run.bat"), RUN_BAT_TEMPLATE.replace('\n', "\r\n"))
    }
    #[cfg(unix)]
    {
        let sh = engine.join("run.sh");
        fs::write(&sh, RUN_SH_TEMPLATE)?;
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&sh, fs::Permissions::from_mode(0o755))?;
        fs::write(engine.join("run.bat"), RUN_BAT_TEMPLATE)
    }
}

// -------------------------------------------------------------  сверка с картой

/// Python: `_tree_matches_gpu` — последний барьер перед подменой нагрузки:
/// действительно ли бинарник из распакованного дерева собран под карту этого
/// ПК (nvcc пишет «-arch sm_XX» в секцию .comment). Тег и имя архива могут
/// и не соответствовать содержимому — архитектура бинарника не врёт никогда.
/// None — всё в порядке, строка — причина отказаться от установки. Если
/// архитектуру прочитать не удалось (бинарник без .comment), не блокируем:
/// ложный отказ был бы хуже.
pub(crate) fn tree_matches_gpu(gf: &Value, root: &Path) -> Option<String> {
    let want = gf.get("fork").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    let Some(want) = want else {
        let msg = gf.get("message").and_then(|v| v.as_str()).unwrap_or("");
        return Some(if msg.is_empty() {
            "Видеокарта не определена".to_string()
        } else {
            msg.to_string()
        });
    };
    for name in ["basalt", "basalt.exe"] {
        let p = root.join("bin").join(name);
        if !p.is_file() {
            continue;
        }
        let cc = fork::binary_arch(&p).and_then(|a| fork::cc_norm(&a));
        let Some(cc) = cc else {
            return None; // архитектуру не прочитали — не блокируем
        };
        let card_cc = gf.get("cc").and_then(|v| v.as_str()).unwrap_or("");
        if cc != card_cc {
            let gpu = gf.get("gpu").and_then(|v| v.as_str()).unwrap_or("");
            return Some(format!(
                "в архиве сборка sm_{} ({}), а видеокарте {gpu} нужна сборка sm_{} ({})",
                cc.replace('.', ""),
                fork::fork_name(fork::fork_by_cc(Some(&cc))),
                card_cc.replace('.', ""),
                fork::fork_name(Some(want)),
            ));
        }
        return None;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn шаблоны_запуска_не_пустые() {
        assert!(RUN_SH_TEMPLATE.starts_with("#!/usr/bin/env bash\n"));
        assert!(RUN_SH_TEMPLATE.ends_with("exec \"$HERE/bin/basalt\" serve --config \"$HERE/basalt_config.json\" \"$@\"\n"));
        assert!(RUN_BAT_TEMPLATE.starts_with("@echo off\n"));
        assert!(RUN_BAT_TEMPLATE.contains("bin\\basalt.exe serve --config \"%CD%\\basalt_config.json\" %*\n"));
    }

    #[test]
    fn перенос_и_обмен_нагрузки() {
        let dir = std::env::temp_dir().join("basalt-payload-test-swap");
        let _ = fs::remove_dir_all(&dir);
        let root = dir.join("new");
        let engine = dir.join("engine");
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::create_dir_all(engine.join("bin")).unwrap();
        fs::write(root.join("bin/basalt"), b"new binary").unwrap();
        fs::write(engine.join("bin/basalt"), b"old binary").unwrap();
        fs::write(engine.join("models.txt"), b"models").unwrap(); // не трогаем
        swap_payload(&root, &engine).unwrap();
        assert_eq!(fs::read(engine.join("bin/basalt")).unwrap(), b"new binary");
        assert_eq!(fs::read(engine.join("models.txt")).unwrap(), b"models");
        assert!(!engine.join("bin.swap-old").exists(), "старая ветка удалена после успеха");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn замок_зависимостей() {
        let dir = std::env::temp_dir().join("basalt-payload-test-lock");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(env_lock(&dir), None, "пустое дерево — замка нет");
        fs::write(dir.join("requirements.txt"), b"pkg\n").unwrap();
        let (name, sha) = env_lock(&dir).unwrap();
        assert_eq!(name, "requirements.txt");
        assert!(sha.is_some());
        // uv.lock приоритетнее
        fs::write(dir.join("uv.lock"), b"[package]\n").unwrap();
        assert_eq!(env_lock(&dir).unwrap().0, "uv.lock");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn временная_папка_движка() {
        let engine = Path::new("/home/u/Basalt");
        assert_eq!(new_tree_dir(engine), PathBuf::from("/home/u/Basalt.new-tmp"));
    }

    #[test]
    fn окружение_готово_только_с_cublas() {
        let dir = std::env::temp_dir().join("basalt-payload-test-envready");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        assert!(!env_ready(&dir), "пустое дерево не готово");
        #[cfg(windows)]
        let py = dir.join(".venv").join("Scripts");
        #[cfg(not(windows))]
        let py = dir.join(".venv").join("bin");
        fs::create_dir_all(&py).unwrap();
        fs::write(py.join("python"), b"x").unwrap();
        fs::write(py.join("python.exe"), b"x").unwrap();
        assert!(!env_ready(&dir), "venv без cuBLAS — не готово (баг переустановки 25.12)");
        #[cfg(windows)]
        let lib = dir
            .join(".venv")
            .join("Lib")
            .join("site-packages")
            .join("nvidia")
            .join("cu13")
            .join("bin")
            .join("x86_64");
        #[cfg(not(windows))]
        let lib = dir.join(".venv").join("lib").join("nvidia").join("cu13").join("lib");
        fs::create_dir_all(&lib).unwrap();
        #[cfg(windows)]
        fs::write(lib.join("cublasLt64_13.dll"), b"x").unwrap();
        #[cfg(not(windows))]
        fs::write(lib.join("libcublasLt.so.13"), b"x").unwrap();
        assert!(env_ready(&dir), "venv + cuBLAS — готово");
        let _ = fs::remove_dir_all(&dir);
    }

    /// Синтетический tar.gz: файлы и каталоги, как их кладёт packer релиза.
    fn synth_targz(path: &Path, files: &[(&str, &[u8])]) {
        let file = fs::File::create(path).unwrap();
        let mut enc = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        {
            let mut ar = tar::Builder::new(&mut enc);
            for (name, data) in files {
                let mut header = tar::Header::new_gnu();
                header.set_path(name).unwrap();
                header.set_size(data.len() as u64);
                header.set_mode(0o644);
                header.set_cksum();
                ar.append(&header, *data).unwrap();
            }
            ar.finish().unwrap();
        }
        enc.finish().unwrap();
    }

    #[test]
    fn распаковка_tar_gz() {
        let dir = std::env::temp_dir().join("basalt-payload-test-extract");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("rel.tar.gz");
        synth_targz(&src, &[("bin/basalt", b"binary"), ("serve/engine.py", b"code")]);
        let tmp = dir.join("out");
        fs::create_dir_all(&tmp).unwrap();
        extract_safe(&src, &tmp).unwrap();
        assert_eq!(fs::read(tmp.join("bin/basalt")).unwrap(), b"binary");
        assert_eq!(fs::read(tmp.join("serve/engine.py")).unwrap(), b"code");

        // небезопасные пути — отказ, как у Python. tar crate не даёт собрать
        // заголовок ни с «..», ни с абсолютным именем, поэтому оба случая —
        // ручные заголовки
        let bad = dir.join("abs.tar.gz");
        synth_bad_targz(&bad, "/evil.txt");
        let err = extract_safe(&bad, &tmp).unwrap_err();
        assert!(err.contains("небезопасный путь в архиве"), "{err}");

        let bad2 = dir.join("dotdot.tar.gz");
        synth_bad_targz(&bad2, "../escape.txt");
        let err = extract_safe(&bad2, &tmp).unwrap_err();
        assert!(err.contains("небезопасный путь в архиве"), "{err}");

        let _ = fs::remove_dir_all(&dir);
    }

    /// Ручной tar.gz с одной «плохой» записью (имя с «..» или абсолютное):
    /// заголовок ustar 512 байт, размер в восьмеричном, контрольная сумма —
    /// сумма всех байт с пробелами в поле суммы.
    fn synth_bad_targz(path: &Path, name: &str) {
        fn header(name: &str, size: usize, typeflag: u8) -> [u8; 512] {
            let mut h = [0u8; 512];
            h[..name.len()].copy_from_slice(name.as_bytes());
            h[100..108].copy_from_slice(b"0000644\0"); // mode
            h[108..116].copy_from_slice(b"0000000\0"); // uid
            h[116..124].copy_from_slice(b"0000000\0"); // gid
            h[124..136].copy_from_slice(format!("{:011o}\0", size).as_bytes());
            h[136..148].copy_from_slice(format!("{:011o}\0", 1700000000u64).as_bytes());
            for b in h[148..156].iter_mut() {
                *b = b' '; // поле суммы — пробелами при подсчёте
            }
            h[156] = typeflag; // '0' — обычный файл
            h[257..263].copy_from_slice(b"ustar\0");
            h[263..265].copy_from_slice(b"00");
            let sum: u32 = h.iter().map(|&b| b as u32).sum();
            h[148..156].copy_from_slice(format!("{:06o}\0 ", sum).as_bytes());
            h
        }
        let mut data = Vec::new();
        data.extend_from_slice(&header(name, 1, b'0'));
        data.extend_from_slice(b"x");
        data.extend_from_slice(&[0u8; 511]); // выравнивание до 512
        data.extend_from_slice(&[0u8; 1024]); // конец архива: два пустых блока
        let file = fs::File::create(path).unwrap();
        let mut enc = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        enc.write_all(&data).unwrap();
        enc.finish().unwrap();
    }

    #[test]
    fn таймаут_и_успех_команды() {
        #[cfg(unix)]
        {
            // быстрая команда с кодом 0 и выводом
            let out = run_capture("/bin/echo", &["привет".into()], Path::new("/"),
                                 &[], Duration::from_secs(5)).unwrap();
            assert_eq!(out.code, Some(0));
            assert_eq!(out.stdout.trim(), "привет");
            assert!(!out.timed_out);
            // команда с кодом 1 и stderr
            let out = run_capture("/bin/sh", &["-c".into(), "echo оплошай >&2; exit 1".into()],
                                  Path::new("/"), &[], Duration::from_secs(5)).unwrap();
            assert_eq!(out.code, Some(1));
            assert_eq!(tail300(&out.stderr, &out.stdout), "оплошай");
            // таймаут: sleep 5 при таймауте 1 с — kill и timed_out
            let start = Instant::now();
            let out = run_capture("/bin/sleep", &["5".into()], Path::new("/"),
                                  &[], Duration::from_secs(1)).unwrap();
            assert!(out.timed_out);
            assert!(start.elapsed() < Duration::from_secs(4), "kill сработал вовремя");
        }
        #[cfg(windows)]
        {
            // cmd.exe: успешный код, stderr и таймаут через ping
            let out = run_capture("cmd.exe", &["/C".into(), "echo hello".into()], Path::new("."),
                                  &[], Duration::from_secs(5)).unwrap();
            assert_eq!(out.code, Some(0));
            assert_eq!(out.stdout.trim(), "hello");
            assert!(!out.timed_out);
            let out = run_capture("cmd.exe", &["/C".into(), "echo oops 1>&2 & exit 1".into()],
                                  Path::new("."), &[], Duration::from_secs(5)).unwrap();
            assert_eq!(out.code, Some(1));
            assert_eq!(tail300(&out.stderr, &out.stdout), "oops");
            let start = Instant::now();
            let out = run_capture("ping.exe", &["-n".into(), "6".into(), "127.0.0.1".into()],
                                  Path::new("."), &[], Duration::from_secs(1)).unwrap();
            assert!(out.timed_out);
            assert!(start.elapsed() < Duration::from_secs(4), "kill сработал вовремя");
        }
    }
}