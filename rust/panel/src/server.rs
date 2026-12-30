//! Жизненный цикл сервера Basalt (партия 3; Python: секция 6).
//!
//! Запуск/остановка/рестарт и уборка при выходе менеджера. Ключевые гарантии —
//! те же, что у Python (корень инцидента `os.kill(-1)` устранён там отдельно):
//!
//!   * сервер, запущенный менеджером, останавливается при выходе менеджера;
//!     усыновлённый внешний сервер (терминал/run.sh) не трогаем — он переживёт
//!     закрытие панели;
//!   * `killpg` разрешён только если группа всё ещё наша: PID и лидер группы
//!     перепроверяются, иначе сигнал ушёл бы чужому процессу (вплоть до
//!     `systemd --user`, то есть всей пользовательской сессии);
//!   * сигнал никогда не уходит pid < 1, себе и init;
//!   * ключ передаётся файлом (`--api-key-file`), а не значением в аргументах.

use crate::{fork, models, paths, payload, proc, settings, state};
use serde_json::json;
use std::fs;
use std::io::Write;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

/// Порог усечении server.log и размер хвоста после усечении
/// (Python: LOG_MAX_BYTES / LOG_KEEP_BYTES).
const LOG_MAX_BYTES: u64 = 4 << 20;
const LOG_KEEP_BYTES: u64 = 1 << 20;

#[cfg(unix)]
const SIG_TERM: i32 = 15;
#[cfg(unix)]
const SIG_KILL: i32 = 9;

#[cfg(unix)]
extern "C" {
    fn getpgid(pid: i32) -> i32;
    fn killpg(pgrp: i32, sig: i32) -> i32;
}

// -------------------------------------------------------------  лончер

/// Команда запуска сервера под текущую платформу (Python: `launcher`).
/// Ключ передаётся файлом (`--api-key-file`), а не значением в аргументах;
/// run.sh/run.bat форвардят "$@"/%*.
/// Публично: `basalt serve` запускает ту же команду в foreground.
#[cfg(unix)]
pub fn launcher(p: &paths::Paths, net: &settings::Net) -> Option<Vec<String>> {
    let key_args: Vec<String> = if !net.key.is_empty() && p.key.exists() {
        vec!["--api-key-file".to_string(), p.key.to_string_lossy().into_owned()]
    } else {
        Vec::new()
    };
    if p.run.exists() {
        let mut cmd = vec![p.run.to_string_lossy().into_owned()];
        cmd.extend(key_args);
        return Some(cmd);
    }
    let exe = p.bin.join("basalt");
    if exe.exists() {
        let mut cmd = vec![
            exe.to_string_lossy().into_owned(),
            "serve".to_string(),
            "--config".to_string(),
            p.config.to_string_lossy().into_owned(),
        ];
        cmd.extend(key_args);
        return Some(cmd);
    }
    None
}

#[cfg(windows)]
pub fn launcher(p: &paths::Paths, net: &settings::Net) -> Option<Vec<String>> {
    let key_args: Vec<String> = if !net.key.is_empty() && p.key.exists() {
        vec!["--api-key-file".to_string(), p.key.to_string_lossy().into_owned()]
    } else {
        Vec::new()
    };
    // Python: run.bat / run.cmd → «cmd /c script %*»; иначе bin\basalt.exe
    for name in ["run.bat", "run.cmd"] {
        let script = p.engine.join(name);
        if script.exists() {
            let mut cmd =
                vec!["cmd".to_string(), "/c".to_string(), script.to_string_lossy().into_owned()];
            cmd.extend(key_args);
            return Some(cmd);
        }
    }
    let exe = p.bin.join("basalt.exe");
    if exe.exists() {
        let mut cmd = vec![
            exe.to_string_lossy().into_owned(),
            "serve".to_string(),
            "--config".to_string(),
            p.config.to_string_lossy().into_owned(),
        ];
        cmd.extend(key_args);
        return Some(cmd);
    }
    None
}

/// Усечкает server.log: если вырос больше LOG_MAX_BYTES — оставляем хвост
/// (Python: `_rotate_log`).
fn rotate_log(log: &Path) {
    let Ok(md) = fs::metadata(log) else {
        return;
    };
    if md.len() <= LOG_MAX_BYTES {
        return;
    }
    if let Ok(data) = fs::read(log) {
        let start = data.len().saturating_sub(LOG_KEEP_BYTES as usize);
        let _ = fs::write(log, &data[start..]);
    }
}

// -------------------------------------------------------------  время и cuBLAS

#[cfg(unix)]
#[repr(C)]
struct Tm {
    tm_sec: i32,
    tm_min: i32,
    tm_hour: i32,
    tm_mday: i32,
    tm_mon: i32,
    tm_year: i32,
    tm_wday: i32,
    tm_yday: i32,
    tm_isdst: i32,
    tm_gmtoff: i64,
    tm_zone: *const i8,
}

#[cfg(unix)]
extern "C" {
    fn localtime_r(timep: *const i64, result: *mut Tm) -> *mut Tm;
}

/// SYSTEMTIME для GetLocalTime (Windows-ветка местной даты).
#[cfg(windows)]
#[repr(C)]
struct SystemTimeW {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    millis: u16,
}

/// FILETIME для перевода Unix-секунд в местное время на Windows.
#[cfg(windows)]
#[repr(C)]
struct FileTimeW {
    low: u32,
    high: u32,
}

#[cfg(windows)]
unsafe extern "system" {
    fn FileTimeToSystemTime(lp_file_time: *const FileTimeW, lp_system_time: *mut SystemTimeW) -> i32;
    fn SystemTimeToTzSpecificLocalTime(
        lp_time_zone: *const core::ffi::c_void,
        lp_universal_time: *const SystemTimeW,
        lp_local_time: *mut SystemTimeW,
    ) -> i32;
}

/// Местная дата «YYYY-MM-DD HH:MM:SS» — как `time.strftime` в Python.
/// Unix: localtime_r; Windows: FILETIME → UTC SYSTEMTIME → местное время
/// через системную зону (с учётом летнего времени).
fn local_time_str(secs: i64) -> String {
    #[cfg(unix)]
    {
        unsafe {
            let mut tm = std::mem::zeroed::<Tm>();
            if localtime_r(&secs, &mut tm).is_null() {
                return String::new();
            }
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                tm.tm_year + 1900,
                tm.tm_mon + 1,
                tm.tm_mday,
                tm.tm_hour,
                tm.tm_min,
                tm.tm_sec
            )
        }
    }
    #[cfg(windows)]
    {
        // 100-нс интервалы с 1601-01-01; отрицательные (до 1601) не встречаются
        let ticks = ((secs as i128 + 11_644_473_600i128) * 10_000_000i128).max(0) as u64;
        let ft = FileTimeW {
            low: ticks as u32,
            high: (ticks >> 32) as u32,
        };
        let mut utc: SystemTimeW = unsafe { std::mem::zeroed() };
        let mut local: SystemTimeW = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            FileTimeToSystemTime(&ft, &mut utc) != 0
                && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) != 0
        };
        if !ok {
            return String::new();
        }
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            local.year, local.month, local.day, local.hour, local.minute, local.second
        )
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Аналог run.sh: каталог libcublasLt.so.13 внутри .venv движка
/// (Python: `_cublas_ld_path`). Обход ограничен сверху: .venv мал, но
/// патологическое дерево не должно останавливать запуск.
/// Только Unix: на Windows каталог cuBLAS DLL добавляет run.bat.
/// Публично: `basalt serve` строит то же окружение для прямого запуска.
#[cfg(unix)]
pub fn cublas_ld_path(engine: &Path) -> Option<PathBuf> {
    let venv = engine.join(".venv");
    if !venv.exists() {
        return None;
    }
    fn walk(dir: &Path, budget: &mut u32) -> Option<PathBuf> {
        *budget = budget.saturating_sub(1);
        if *budget == 0 {
            return None;
        }
        let rd = fs::read_dir(dir).ok()?;
        for e in rd.flatten() {
            let path = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if let Some(found) = walk(&path, budget) {
                    return Some(found);
                }
            } else if e.file_name() == "libcublasLt.so.13" {
                return Some(path.parent()?.to_path_buf());
            }
        }
        None
    }
    let mut budget = 50_000u32;
    walk(&venv, &mut budget)
}

// -------------------------------------------------------------  запуск

/// Python: `start_server` — проверяет лаунчер, модели в конфиге, ключ для LAN,
/// запускает процесс в отдельной сессии и фиксирует его в реестре.
pub fn start_server(app: &state::App, p: &paths::Paths) -> (bool, String) {
    if proc::pidfile_pid(&p.pidfile).is_some() {
        return (false, "Сервер уже запущен".into());
    }
    let _ = fs::remove_file(&p.pidfile);
    // конфиг мог остаться с дублем алиасов от старой версии менеджера —
    // движок откажется стартовать; чиним до чтения конфига
    crate::config::ensure_unique_aliases(p);
    let externals = proc::adopted_server_pids(p);
    if !externals.is_empty() {
        return (
            false,
            "Сервер уже работает (запущен извне — терминал или run.sh). \
             Остановите его и запустите заново — менеджер возьмёт управление"
                .into(),
        );
    }
    if proc::health_ok(&basalt_url(p), Duration::from_secs(1), "") {
        return (
            false,
            format!(
                "По адресу {} отвечает другое приложение: порт занят, процесс Basalt не найден. \
                 Остановите это приложение или смените порт в разделе «Раздача»",
                basalt_url(p)
            )
            .into(),
        );
    }
    let st = settings::load(&p.settings);
    let (gate_ok, gate_msg) = fork::fork_gate(p, &st, "start", "запуск");
    if !gate_ok {
        // карта и форк движка не совпали
        return (false, gate_msg.unwrap_or_default());
    }
    let Some(cmd) = launcher(p, &settings::net_settings(&st, &p.key)) else {
        #[cfg(windows)]
        return (false, "Нет bin\\basalt.exe — движок не установлен".into());
        #[cfg(unix)]
        return (
            false,
            format!(
                "Нет {} и bin/basalt — движок не установлен",
                p.run.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()
            ),
        );
    };

    // зависимости окружения движка (cuBLAS в .venv) могли не встать после
    // установки/обновления движка: тогда первый «Запустить» роняет сервер на
    // «cuBLAS 13 did not load», а второй — уже работает, потому что за это
    // время панель успела пересинхронизировать окружение (инцидент 25.12).
    // «Запустить» — значит подготовить окружение синхронно, до старта
    if !payload::env_ready(&p.engine) {
        let (ok, note) = payload::sync_env(&p.engine);
        if !ok {
            return (false, format!("Не удалось подготовить окружение движка: {note}"));
        }
    }

    let config = paths::read_json(&p.config);
    let models = config.get("models").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    if models.is_empty() {
        return (
            false,
            "В конфиге сервера нет моделей — сначала скачайте модель в каталоге".into(),
        );
    }
    for m in &models {
        let mref = m.get("model").and_then(|v| v.as_str()).unwrap_or("");
        // Python: Path(mref).is_absolute() — на Windows это и «C:\…», и UNC
        let model = if Path::new(mref).is_absolute() {
            PathBuf::from(mref)
        } else {
            p.engine.join(mref)
        };
        let name = model
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default();
        if !model.exists() {
            return (
                false,
                format!("Файл модели не найден: {name} — скачайте модель заново или удалите её из списка"),
            );
        }
        // готовность — та же проверка, что везде (_model_file_ok): сначала
        // заголовок BASALTMF, размер из каталога — только запасной путь;
        // устаревшая цифра каталога не должна мешать запуску целого файла
        if model.parent() == Some(p.models.as_path()) && !crate::config::model_file_ok(app, &p.models, &name) {
            let integ = crate::config::model_integrity(app, &p.models, &name);
            return (
                false,
                format!(
                    "Модель {name} не готова: {}",
                    integ.reason.as_deref().unwrap_or("файл повреждён или докачан не полностью")
                ),
            );
        }
    }

    let net = settings::net_settings(&st, &p.key);
    if net.mode == "lan" && net.key.is_empty() {
        return (
            false,
            "Режим «Домашняя сеть» требует API-ключ — включите ключ \
             в карточке API (переключатель «API-ключ»)"
                .into(),
        );
    }

    #[cfg(windows)]
    {
        // Python: bin\basalt.exe импортирует MSVCP140.dll — на чистой Windows
        // без redistributable процесс не запустится; сообщаем понятно заранее
        let sys32 = PathBuf::from(
            std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string()),
        )
        .join("System32");
        if !sys32.join("msvcp140.dll").is_file() {
            return (
                false,
                "Не найден MSVCP140.dll — нужен пакет Microsoft Visual C++ 2015-2022 \
                 Redistributable (ставится один раз на систему): \
                 https://aka.ms/vs/17/release/vc_redist.x64.exe"
                    .into(),
            );
        }
    }

    p.ensure();
    rotate_log(&p.log);
    let desc = state::launcher_desc(p);
    let header = format!("\n=== запуск {} ({desc}) ===\n", local_time_str(now_secs()));
    let Ok(mut log) = fs::OpenOptions::new().create(true).append(true).open(&p.log) else {
        return (false, "Не удаётся открыть журнал сервера".into());
    };
    if log.write_all(header.as_bytes()).is_err() {
        return (false, "Не удаётся записать журнал сервера".into());
    }
    let stdout = log.try_clone().ok();
    let stderr = log.try_clone().ok();

    // кэш движка (~/.cache/basalt) держим внутри папки движка — система не засоряется
    let home = p.engine.join(".home");
    let _ = fs::create_dir_all(&home);

    let mut command = Command::new(&cmd[0]);
    command
        .args(&cmd[1..])
        .current_dir(&p.engine)
        .stdin(Stdio::null())
        .stdout(match stdout {
            Some(f) => Stdio::from(f),
            None => Stdio::null(),
        })
        .stderr(match stderr {
            Some(f) => Stdio::from(f),
            None => Stdio::null(),
        })
        .env("HOME", &home)
        .env("PYTHONUNBUFFERED", "1"); // строки сразу попадают в журнал, без буферизации
    // Python: на Windows USERPROFILE — тоже в папку движка (кэш движка не засоряет систему)
    #[cfg(windows)]
    command.env("USERPROFILE", &home);
    // прямой запуск бинарника (не через run.sh): каталог cuBLAS в LD_LIBRARY_PATH
    // (Python: not IS_WIN — на Windows cuBLAS-каталог добавляет run.bat)
    #[cfg(unix)]
    {
        let basalt_bin = p.bin.join("basalt").to_string_lossy().into_owned();
        if cmd[0] == basalt_bin {
            if let Some(d) = cublas_ld_path(&p.engine) {
                let existing = std::env::var("LD_LIBRARY_PATH").unwrap_or_default();
                let value = if existing.is_empty() {
                    d.to_string_lossy().into_owned()
                } else {
                    format!("{}:{existing}", d.to_string_lossy())
                };
                command.env("LD_LIBRARY_PATH", value);
            }
        }
    }
    // отдельная сессия: закрытие терминала панели не трогает сервер.
    // Unix: process_group(0); Windows: CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP
    // (Python: kwargs["creationflags"]) — процесс живёт до закрытия панели,
    // но консоли не наследует и группу процессов не делит.
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(windows)]
    {
        // кэш движка (~/.cache) на Windows держим в USERPROFILE той же папки
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW, а не DETACHED_PROCESS: лончер — «cmd /c run.bat»,
        // консольный процесс. DETACHED_PROCESS лишь запрещает НАСЛЕДОВАНИЕ
        // консоли родителя, а cmd.exe при этом заводит свою собственную —
        // видимое окно консоли висело всё время работы сервера. CREATE_NO_WINDOW
        // даёт cmd консоль без окна; потомок (basalt.exe) наследует скрытую
        // консоль и своего окна не рисует. Группа — отдельная, как раньше.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }

    let child = match command.spawn() {
        Ok(c) => c,
        Err(e) => return (false, format!("Не удаётся запустить сервер: {e}")),
    };
    let pid = child.id() as i32;
    let _ = fs::write(&p.pidfile, pid.to_string());
    {
        // при выходе менеджера этот сервер останавливается
        let mut reg = app.server.lock().unwrap_or_else(|e| e.into_inner());
        reg.pid = Some(pid);
        // группу фиксируем только на Unix (Python: _SERVER["pgid"] = None на Windows)
        #[cfg(unix)]
        {
            let g = unsafe { getpgid(pid) };
            reg.pgid = if g > 0 { Some(g) } else { None };
        }
        #[cfg(windows)]
        {
            let _ = pid;
            reg.pgid = None;
        }
    }
    // снимок сетевых настроек на момент запуска: по нему карточка API показывает,
    // нужен ли перезапуск сервера после смены режима/порта/ключа
    let _ = paths::write_json(
        &p.net_at_start,
        &json!({"mode": net.mode, "port": net.port, "key_sha": crate::sha::key_sha(&net.key)}),
    );
    #[cfg(windows)]
    let msg = {
        // Python: run.bat сам добавляет каталог cuBLAS в PATH — предупреждаем
        // только при прямом запуске basalt.exe без run.bat
        let mut m = format!("Запущен (pid {pid}, {desc})");
        if cmd[0] != "cmd" && !dll_in_path("cublas64_13.dll") {
            m += " — cuBLAS DLL не найдена в PATH, сервер может не запуститься";
        }
        m
    };
    #[cfg(unix)]
    let msg = format!("Запущен (pid {pid}, {desc})");
    (true, msg)
}

/// Есть ли файл в каталогах PATH (Python: `shutil.which` для имени с
/// расширением — каталоги PATH, регистронезависимо как на NTFS).
#[cfg(windows)]
fn dll_in_path(name: &str) -> bool {
    let path = std::env::var("PATH").unwrap_or_default();
    for dir in path.split(';') {
        if dir.is_empty() {
            continue;
        }
        if PathBuf::from(dir).join(name).is_file() {
            return true;
        }
    }
    false
}

/// URL сервера для проверок здоровья — всегда loopback (даже когда сервер
/// слушает 0.0.0.0); порт динамический (Python: `basalt_url`).
pub fn basalt_url(p: &paths::Paths) -> String {
    let config = paths::read_json(&p.config);
    format!("http://{}:{}", state::NET_HOST_LOCAL, settings::server_port(&config))
}

// -------------------------------------------------------------  остановка

/// Одиночный посыл сигнала с обязательными проверками (Python: `_safe_kill`).
/// НИКОГДА не шлём сигнал процессу с pid < 1: в Linux `kill(-1, sig)` —
/// рассылка ВСЕМ процессам пользователя. Не трогаем также сами себя и init.
/// На Windows сигналов нет — остановка через taskkill (см. `stop_server`).
#[cfg(unix)]
fn safe_kill(pid: i32, sig: i32) -> bool {
    if pid < 1 || pid == std::process::id() as i32 || pid == 1 {
        return false;
    }
    proc::send_signal(pid, sig)
}

/// Командная строка процесса из /proc (Python: `_proc_cmdline`).
#[cfg(unix)]
fn proc_cmdline(pid: i32) -> String {
    match fs::read(format!("/proc/{pid}/cmdline")) {
        Ok(b) => String::from_utf8_lossy(&b).replace('\0', " "),
        Err(_) => String::new(),
    }
}

/// Похожа ли командная строка на сервер Basalt (лончер, обёртка, движок)?
/// Для сверки «тот ли это процесс» перед посылком сигнала точечному PID
/// (Python: `_looks_like_server`).
#[cfg(unix)]
fn looks_like_server(cmd: &str, p: &paths::Paths) -> bool {
    if cmd.is_empty() {
        return false;
    }
    cmd.contains("serve.server")
        || cmd.contains(&p.run.to_string_lossy().to_string())
        || cmd.contains(&p.bin.join("basalt").to_string_lossy().to_string())
        || cmd.contains("run.bat")
}

/// PPID процесса из /proc/<pid>/stat (Python: `_ppid`).
#[cfg(unix)]
fn ppid(pid: i32) -> Option<i32> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let after = stat.rsplit_once(") ")?.1;
    after.split_whitespace().nth(1)?.parse().ok()
}

/// root и все его потомки (по PPID в /proc) — для внешних процессов
/// (Python: `_proc_tree`). На Windows детей берёт taskkill /T.
#[cfg(unix)]
fn proc_tree(root: i32) -> Vec<i32> {
    let mut tree = vec![root];
    let mut frontier = vec![root];
    while !frontier.is_empty() {
        let mut kids: Vec<i32> = Vec::new();
        if let Ok(rd) = fs::read_dir("/proc") {
            for e in rd.flatten() {
                let Ok(pid) = e.file_name().to_string_lossy().parse::<i32>() else {
                    continue;
                };
                if tree.contains(&pid) {
                    continue;
                }
                if let Some(pp) = ppid(pid) {
                    if frontier.contains(&pp) {
                        kids.push(pid);
                    }
                }
            }
        }
        tree.extend_from_slice(&kids);
        frontier = kids;
    }
    tree
}

/// Кого гасить для сервера, запущенного менеджером, и можно ли группой
/// (Python: `_managed_group_targets`). killpg разрешён только если группа —
/// наша: текущий pgid процесса совпадает с зафиксированным при старте И
/// командная строка лидера группы всё ещё похожа на сервер. Если PID успели
/// переиспользовать под чужой процесс, killpg чужой группы послал бы сигнал
/// сторонним — вплоть до systemd --user.
/// На Windows групп нет: Python возвращает {pid}, False — там taskkill /T.
#[cfg(unix)]
fn managed_group_targets(pid: i32, app: &state::App, p: &paths::Paths) -> (Vec<i32>, bool) {
    let pgid = unsafe { getpgid(pid) };
    if pgid <= 0 {
        return (vec![pid], false);
    }
    let want = {
        let reg = app.server.lock().unwrap_or_else(|e| e.into_inner());
        reg.pgid
    };
    if let Some(w) = want {
        if pgid != w {
            return (vec![pid], false); // группа сменилась — группу не трогаем
        }
    }
    if looks_like_server(&proc_cmdline(pgid), p) {
        return (vec![pgid], true); // лидер группы — наш сервер: гасим всю группу
    }
    (vec![pid], false) // лидер не наш — только точный PID, с перепроверкой
}

/// Алиас модели из конфига по имени её файла (имя из карточки «Запуск» /
/// /metrics). Пусто — если записи нет.
fn alias_of_file(p: &paths::Paths, file: &str) -> Option<String> {
    let cfg = paths::read_json(&p.config);
    let list = cfg.get("models").and_then(|v| v.as_array())?.clone();
    list.iter().find_map(|e| {
        let same = Path::new(e.get("model").and_then(|v| v.as_str()).unwrap_or(""))
            .file_name()
            .map(|s| s.to_string_lossy().to_string() == file)
            .unwrap_or(false);
        if same {
            e.get("alias").and_then(|a| a.as_str()).map(String::from)
        } else {
            None
        }
    })
}

/// Горячее управление загруженной моделью — документированный API движка
/// (docs/api.md): `POST /v1/load {"model": алиас}` меняет модель без
/// перезапуска сервера, `POST /v1/unload` выгружает её из VRAM/RAM, оставляя
/// сервер живым (кнопка «Выгрузить»). При пустом теле движок берёт текущую.
pub fn control_model(p: &paths::Paths, file: Option<&str>, unload: bool) -> (bool, String) {
    if proc::server_pid(p).is_none() && !proc::health_ok(&basalt_url(p), Duration::from_secs(1), "") {
        return (false, "Сервер не запущен".into());
    }
    let st = settings::load(&p.settings);
    let net = settings::net_settings(&st, &p.key);
    let alias: Option<String> = if unload {
        models::running_model_file(p).and_then(|f| alias_of_file(p, &f))
    } else {
        file.filter(|f| !f.is_empty()).and_then(|f| alias_of_file(p, f))
    };
    let body = match &alias {
        Some(a) => json!({"model": a}).to_string(),
        None => "{}".to_string(),
    };
    let path = if unload { "/v1/unload" } else { "/v1/load" };
    let bearer = if net.key.is_empty() { None } else { Some(net.key.as_str()) };
    // /v1/load держит ответ до конца свопа (модель может грузиться минуты),
    // поэтому для загрузки таймаут длинный, а его наступение — не ошибка:
    // если сервер жив, запрос принят и прогресс виден в карточке.
    // 150 c: пак в 45+ ГиБ грузится и по две минуты; 6 c на health-проверку:
    // пока движок катает веса, его тред health отвечает с задержкой, и короткий
    // таймаут превращал успешно идущую загрузку в «движок не ответил».
    let timeout = if unload { Duration::from_secs(10) } else { Duration::from_secs(150) };
    let resp = proc::http_post_json_auth(
        &format!("{}{}", basalt_url(p), path),
        &body,
        bearer,
        timeout,
    );
    match resp {
        Some(_) if unload => (true, "Модель выгружается из памяти, сервер остаётся запущен".into()),
        Some(_) => (
            true,
            match &alias {
                Some(a) => format!("Загружаем модель {a}…"),
                None => "Загружаем выбранную модель…".into(),
            },
        ),
        None if !unload && proc::health_ok(&basalt_url(p), Duration::from_secs(6), &net.key) => (
            true,
            "Модель загружается — прогресс показывает карточка запуска".into(),
        ),
        None => (false, "Движок не ответил на запрос управления моделью".into()),
    }
}

/// Просим движок самому выгрузить загруженную модель (`{}` — текущую).
/// Best-effort: сервер не отвечает или модели нет — просто пропускаем.
fn ask_unload(p: &paths::Paths) {
    let st = settings::load(&p.settings);
    let net = settings::net_settings(&st, &p.key);
    let bearer = if net.key.is_empty() { None } else { Some(net.key.as_str()) };
    let _ = proc::http_post_json_auth(
        &format!("{}/v1/unload", basalt_url(p)),
        "{}",
        bearer,
        Duration::from_millis(2500),
    );
}

/// Python: `stop_server`. Свой процесс — по группе, внешний — по дереву
/// процессов. `term_wait`/`kill_wait` — сколько секунд ждём мягкую/жёсткую
/// смерть; при выходе менеджера передаём значения, покрывающие выгрузку модели
/// из памяти движком по QUIT (serve.server даёт ей 20 секунд).
pub fn stop_server(app: &state::App, p: &paths::Paths, term_wait: u64, kill_wait: u64) -> (bool, String) {
    let managed = proc::pidfile_pid(&p.pidfile);
    let pid = match managed {
        Some(pid) => Some(pid),
        None => proc::adopted_server_pids(p).first().copied(),
    };
    let Some(pid) = pid else {
        if proc::health_ok(&basalt_url(p), Duration::from_secs(1), "") {
            return (
                false,
                "На адресе сервера отвечает другое приложение — процесс Basalt не найден, \
                 останавливать нечего. Освободите порт или смените его в разделе «Раздача»"
                    .into(),
            );
        }
        return (false, "Сервер не запущен".into());
    };
    let note = if managed.is_some() { "" } else { " (внешний процесс)" };

    // Сначала — честная выгрузка модели самим движком (POST /v1/unload):
    // на Windows процесс гасится taskkill /F, и без этого шага память модели
    // освобождается «киллом» (правило пользователя 25.12; docs/api.md).
    if proc::health_ok(&basalt_url(p), Duration::from_millis(800), "") {
        ask_unload(p);
    }

    #[cfg(windows)]
    {
        // Python: на Windows — taskkill /F /T /PID (детей берёт сам) и до 10
        // секунд на ожидание; мягкого QUIT здесь нет
        let _ = (app, term_wait, kill_wait);
        if pid < 1 || pid == std::process::id() as i32 {
            return (false, "Не удалось остановить: некорректный PID сервера".into());
        }
        // proc::cmd — CREATE_NO_WINDOW (Python: _no_console), окно не мигает
        let _ = proc::cmd("taskkill")
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        for _ in 0..100 {
            if !proc::pid_alive(pid) {
                let _ = fs::remove_file(&p.pidfile);
                return (true, format!("Остановлен{note}"));
            }
            thread::sleep(Duration::from_millis(100));
        }
    }

    #[cfg(unix)]
    {
        let (targets, group) = if managed.is_some() {
            managed_group_targets(pid, app, p)
        } else {
            // внешний запуск: гасим процесс и его детей по отдельности, группу
            // не трогаем (она может принадлежать терминалу пользователя)
            (proc_tree(pid), false)
        };

        for (sig, wait) in [(SIG_TERM, term_wait), (SIG_KILL, kill_wait)] {
            for &t in &targets {
                if group {
                    unsafe {
                        killpg(t, sig); // чужих процессов здесь нет: группу проверили
                    }
                } else if managed.is_some() && !looks_like_server(&proc_cmdline(t), p) {
                    continue; // точный PID уже не наш сервер — чужому сигнал не шлём
                } else {
                    safe_kill(t, sig);
                }
            }
            for _ in 0..wait.saturating_mul(10) {
                if managed.is_some() {
                    proc::reap(pid); // иначе зомби собственного ребёнка считается «живым»
                }
                let gone = if managed.is_some() {
                    !proc::pid_alive(pid)
                } else {
                    !targets.iter().any(|t| proc::pid_alive(*t))
                };
                if gone {
                    let _ = fs::remove_file(&p.pidfile);
                    return (true, format!("Остановлен{note}"));
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
    let _ = fs::remove_file(&p.pidfile);
    (true, format!("Остановлен принудительно{note}"))
}

// -------------------------------------------------------------  выход менеджера

/// Python: `_exit_stop_server` — останавливает сервер при выходе менеджера —
/// ТОЛЬКО тот, что запустил этот экземпляр (реестр + pidfile совпадают).
/// Усыновлённый внешний сервер не трогаем: он принадлежит терминалу
/// пользователя и переживёт закрытие панели.
pub fn exit_stop_server(app: &state::App) {
    let pid = {
        let mut reg = app.server.lock().unwrap_or_else(|e| e.into_inner());
        reg.pid.take()
    };
    let Some(pid) = pid else {
        return;
    };
    let p = {
        let root = paths::state_dir();
        let st = settings::load(&root.join("settings.json"));
        paths::Paths::new(&st)
    };
    if proc::pidfile_pid(&p.pidfile) != Some(pid) {
        return; // уже остановлен вручную или pidfile стёрт — чужое не трогаем
    }
    // на выход ждём выгрузку модели из памяти по QUIT: serve.server даёт движку
    // 20 с, ранний SIGKILL осиротил бы движок с моделью в памяти
    let _ = stop_server(app, &p, 25, 5);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn безопасный_pid() {
        // guard'ы _safe_kill: pid < 1, себя и init не трогаем
        assert!(!safe_kill(0, SIG_TERM));
        assert!(!safe_kill(-1, SIG_TERM), "kill(-1) — рассылка всем процессам");
        assert!(!safe_kill(1, SIG_TERM));
        assert!(!safe_kill(std::process::id() as i32, SIG_TERM));
    }

    #[test]
    fn время_локальное() {
        // формат «YYYY-MM-DD HH:MM:SS» в местной зоне (TZ машины может быть любым)
        let s = local_time_str(0);
        assert_eq!(s.len(), 19, "YYYY-MM-DD HH:MM:SS, получено {s:?}");
        let parts: Vec<&str> = s.split(' ').collect();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].matches('-').count(), 2, "дата: {s}");
        assert_eq!(parts[1].matches(':').count(), 2, "время: {s}");
        assert!(parts[0].starts_with("1970-01-01") || parts[0].starts_with("1969-12-31")
            || parts[0].starts_with("1970-01-02"), "зона не смещена на год: {s}");
    }

    #[cfg(unix)]
    #[test]
    fn дерево_пустого_процесса() {
        // для заведомо мёртвого pid дерево — только он сам
        let t = proc_tree(2_000_000_00);
        assert_eq!(t, vec![2_000_000_00]);
    }
}