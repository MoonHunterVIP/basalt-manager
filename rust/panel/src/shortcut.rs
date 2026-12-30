//! Ярлык в меню приложений (Linux) (Python: `_install_linux_shortcut` и
//! хелперы раздела 8).
//!
//! Иконка ставится ПО ИМЕНИ, совпадающему с id .desktop-файла
//! (basalt-manager.desktop → Icon=basalt-manager): дока/GNOME ищут иконку в
//! темах по имени, а не по абсолютному пути. Кэш меню обновляется
//! best-effort (Plasma иначе покажет запись лишь после входа).
//!
//! Отличие от Python: Exec — сам бинарь панели (Rust не требует python),
//! иконка берётся из встроенных ассетов (байт в байт как MARK_SVG Python).

use crate::paths;
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::Command;
#[cfg(unix)]
use std::time::{Duration, Instant};

/// Python: `_desktop_file` — путь .desktop-файла ярлыка в меню приложений.
/// Файлы меню приложений — забота Linux: на Windows ярлык живёт в «Пуске»
/// (см. `windows_lnk`), поэтому и пути здесь только unix-ные.
#[cfg(unix)]
pub(crate) fn desktop_file() -> PathBuf {
    paths::home()
        .join(".local")
        .join("share")
        .join("applications")
        .join("basalt-manager.desktop")
}

/// До 2.0 установщик писал ярлык с подчёркиванием в имени
/// (basalt_manager.desktop). Пользователю не важно, какая версия поставила
/// ярлык, — поэтому любой из двух файлов считается ярлыком: проверка видит
/// оба, «Создать ярлык» ставит новый и убирает старый, удаление снимает оба.
#[cfg(unix)]
pub(crate) fn desktop_file_legacy() -> PathBuf {
    paths::home()
        .join(".local")
        .join("share")
        .join("applications")
        .join("basalt_manager.desktop")
}

/// Существующий файл ярлыка (новый или оставшийся от старых установок).
#[cfg(unix)]
pub(crate) fn desktop_file_any() -> Option<PathBuf> {
    [desktop_file(), desktop_file_legacy()]
        .into_iter()
        .find(|p| p.is_file())
}

/// Python: `_windows_lnk` — путь .lnk ярлыка в меню «Пуск» Windows.
#[cfg(windows)]
pub(crate) fn windows_lnk() -> PathBuf {
    let appdata = std::env::var("APPDATA")
        .unwrap_or_else(|_| format!("{}\\AppData\\Roaming", paths::home().display()));
    PathBuf::from(appdata)
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
        .join("Basalt Manager.lnk")
}

/// Python: `_user_icons` — корень пользовательских иконок (XDG): где живёт
/// тема hicolor.
#[cfg(unix)]
fn user_icons() -> PathBuf {
    paths::home()
        .join(".local")
        .join("share")
        .join("icons")
        .join("hicolor")
}

/// Python: `_heal_broken_icon_theme_index` — уборка сломанного index.theme,
/// оставленного старыми установщиками: минимальный файл без поля Size ломает
/// в GTK поиск иконок по имени на ВСЕЙ системе. Чистим только старый сломанный
/// (по маркеру); штатные каталоги GTK сканирует и без index.theme.
#[cfg(unix)]
fn heal_broken_icon_theme_index() {
    let idx = user_icons().join("index.theme");
    let Ok(text) = fs::read_to_string(&idx) else {
        return;
    };
    if text.contains("Generic fall-back icon theme") {
        let _ = fs::remove_file(&idx);
    }
}

/// Есть ли программа в PATH (аналог shutil.which).
pub(crate) fn which(name: &str) -> bool {
    let path = std::env::var("PATH").unwrap_or_default();
    path.split(':')
        .filter(|d| !d.is_empty())
        .map(|d| std::path::Path::new(d).join(name))
        .any(|p| p.is_file())
}

/// Команда с таймаутом: stdout/stderr в никуда, по таймауту — kill
/// (Python: subprocess.run(..., timeout=15)).
#[cfg(unix)]
fn run_with_timeout(program: &str, args: &[String], timeout: Duration) {
    let Ok(mut child) = Command::new(program)
        .args(args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return;
    };
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => return,
        }
    }
}

/// Python: `_refresh_desktop_cache` — best-effort обновление кэша меню
/// приложений после установки/удаления .desktop. Сам файл по XDG-спеке
/// одинаково читается и GNOME, и KDE, но Plasma кэширует меню в sycoca.
#[cfg(unix)]
fn refresh_desktop_cache() {
    let dir = desktop_file()
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let jobs: [(&str, Vec<String>); 3] = [
        ("update-desktop-database", vec![dir.clone()]),
        ("kbuildsycoca6", vec!["--noincremental".to_string()]),
        ("kbuildsycoca5", vec!["--noincremental".to_string()]),
    ];
    for (program, args) in jobs {
        if !which(program) {
            continue;
        }
        run_with_timeout(program, &args, Duration::from_secs(15));
    }
}

/// Обновление кэша меню — best-effort и не должно держать кнопку «Ярлык»:
/// утилиты (update-desktop-database, kbuildsycoca*) способны идти секунды,
/// а сам .desktop-файл и иконка уже записаны синхронно. Поток detached:
/// доживает за процессом панели, результат кнопке не нужен.
#[cfg(unix)]
fn refresh_async() {
    std::thread::spawn(refresh_desktop_cache);
}

/// Python: `install_desktop(remove, script)` — поставить/убрать ярлык
/// менеджера в меню приложений. script — путь, для которого ставим ярлык
/// (по умолчанию — сам бинарь; --install передаёт путь установленной копии).
pub(crate) fn install_desktop(remove: bool, script: Option<&Path>) -> (bool, String) {
    #[cfg(windows)]
    {
        let _ = script; // Windows: ярлык указывает на сам exe
        return install_windows_shortcut(remove);
    }
    #[cfg(unix)]
    {
        install_linux_shortcut(remove, script)
    }
}

/// Python: `_install_linux_shortcut` — .desktop-файл в меню приложений.
#[cfg(unix)]
fn install_linux_shortcut(remove: bool, script: Option<&Path>) -> (bool, String) {
    let target = desktop_file();
    let icons_app = user_icons().join("scalable").join("apps");
    if remove {
        let had = desktop_file_any().is_some();
        for f in [desktop_file(), desktop_file_legacy()] {
            if f.exists() {
                let _ = fs::remove_file(&f);
            }
        }
        let _ = fs::remove_file(icons_app.join("basalt-manager.svg"));
        let _ = fs::remove_file(icons_app.join("basalt.svg")); // старые установки
        if had {
            refresh_async();
            return (true, "Ярлык убран из меню приложений".to_string());
        }
        return (false, "Ярлыка нет".to_string());
    }
    let _ = fs::create_dir_all(target.parent().unwrap_or(Path::new(".")));
    let script = match script {
        Some(s) => s.to_path_buf(),
        None => std::env::current_exe()
            .unwrap_or_else(|_| PathBuf::from("basalt-manager")),
    };
    // Иконка ставится ПО ИМЕНИ, совпадающему с id .desktop-файла
    heal_broken_icon_theme_index();
    let _ = fs::create_dir_all(&icons_app);
    let icon_dst = icons_app.join("basalt-manager.svg");
    let mut icon_path = script.display().to_string();
    // встроенная mark.svg — байт в байт как MARK_SVG Python
    if fs::write(&icon_dst, crate::assets::icon()).is_ok() {
        icon_path = "basalt-manager".to_string();
    } else if icon_dst.exists() {
        icon_path = icon_dst.display().to_string();
    }
    // Exec: у установленной копии (.installed-маркер хранит путь лончера) —
    // лончер; иначе сам бинарь (Rust не требует python, в отличие от Python).
    let mut exec_cmd = if script.to_string_lossy().contains(' ') {
        format!("\"{}\"", script.display())
    } else {
        script.display().to_string()
    };
    if let Some(parent) = script.parent() {
        if let Ok(launcher) = fs::read_to_string(parent.join(".installed")) {
            let launcher = launcher.trim();
            if !launcher.is_empty() && Path::new(launcher).exists() {
                exec_cmd = launcher.to_string();
            }
        }
    }
    // StartupWMClass совпадает с WM_CLASS окна: GNOME и KDE покажут в таскбаре
    // имя из меню («Basalt Manager») и сгруппируют окно с записью меню.
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Basalt Manager\nComment=Локальный сервер Basalt и конфиги клиентских приложений\nExec={exec_cmd}\nPath={}\nIcon={icon_path}\nTerminal=false\nStartupNotify=false\nStartupWMClass=basalt-manager\nCategories=Development;\n",
        script
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default()
    );
    let _ = fs::write(&target, entry.as_bytes());
    // старый ярлык от до-2.0 установщика убираем, чтобы в меню не появилось
    // два одинаковых пункта
    let legacy = desktop_file_legacy();
    if legacy.is_file() {
        let _ = fs::remove_file(&legacy);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&target, fs::Permissions::from_mode(0o755));
    }
    refresh_async(); // KDE (Plasma) иначе покажет запись лишь после входа
    let target_s = target.display().to_string();
    (true, format!("Ярлык добавлен: {target_s}"))
}

/// Python: `_install_windows_shortcut` — .lnk в меню «Пуск» через COM
/// (WScript.Shell) из PowerShell — без сторонних библиотек. Rust-бинарь
/// всегда «frozen» (ветки скрипта Python нет): ярлык указывает на сам exe,
/// рабочая папка — каталог exe, иконка — сам exe (встроенная).
#[cfg(windows)]
fn install_windows_shortcut(remove: bool) -> (bool, String) {
    let lnk = windows_lnk();
    if remove {
        if lnk.exists() {
            let _ = fs::remove_file(&lnk);
            return (true, "Ярлык удалён из меню «Пуск»".to_string());
        }
        return (false, "Ярлыка нет".to_string());
    }
    // current_exe не падает вживую (процесс исполняется из файла); фолбэк —
    // пустой путь, тогда PowerShell сам сообщит об ошибке ниже
    let target = std::env::current_exe().unwrap_or_default();
    let target_s = target.display().to_string();
    let workdir = target
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let ico = format!("{target_s},0"); // иконка — сам exe
    if let Some(parent) = lnk.parent() {
        let _ = fs::create_dir_all(parent);
    }

    // Python: q(s) — одинарные кавычки с удвоением внутрь
    let q = |s: &str| format!("'{}'", s.replace('\'', "''"));
    let ps = paths::state_dir().join("shortcut.ps1");
    // Python пишет utf-8-sig (BOM) и в текстовом режиме: на Windows «\n»
    // становится «\r\n» — пишем BOM и CRLF вручную
    let body = format!(
        "$ErrorActionPreference = 'Stop'\r\n\
         $sh = New-Object -ComObject WScript.Shell\r\n\
         $sc = $sh.CreateShortcut({})\r\n\
         $sc.TargetPath = {}\r\n\
         $sc.Arguments = ''\r\n\
         $sc.WorkingDirectory = {}\r\n\
         $sc.IconLocation = {}\r\n\
         $sc.Description = 'Basalt Manager — локальный пульт Basalt'\r\n\
         $sc.Save()\r\n",
        q(&lnk.display().to_string()),
        q(&target_s),
        q(&workdir),
        q(&ico),
    );
    let mut bytes = vec![0xEF, 0xBB, 0xBF]; // BOM UTF-8 (utf-8-sig)
    bytes.extend_from_slice(body.as_bytes());
    if fs::create_dir_all(paths::state_dir()).is_err() || fs::write(&ps, &bytes).is_err() {
        return (false, "Не удалось записать скрипт ярлыка".to_string());
    }

    // crate::proc::cmd — CREATE_NO_WINDOW (Python: _no_console): powershell
    // создания ярлыка не должен мелькать окном терминала
    let out = crate::proc::cmd("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&ps)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output();
    let _ = fs::remove_file(&ps); // Python: ps.unlink(missing_ok=True)
    let out = match out {
        Ok(o) => o,
        // PowerShell может отсутствовать ( Wine, урезанные сборки): код
        // деградирует штатно — Python здесь получил бы FileNotFoundError
        Err(e) => return (false, format!("PowerShell не создал ярлык: {e}")),
    };
    if !out.status.success() {
        // Python: (r.stderr or r.stdout or '').strip()[:200] — пустая строка
        // ложна, поэтому берём первый непустой поток
        let stderr_s = String::from_utf8_lossy(&out.stderr);
        let stdout_s = String::from_utf8_lossy(&out.stdout);
        let raw: &str = if !stderr_s.is_empty() {
            &stderr_s
        } else if !stdout_s.is_empty() {
            &stdout_s
        } else {
            ""
        };
        let msg: String = raw.trim().chars().take(200).collect();
        return (false, format!("PowerShell не создал ярлык: {msg}"));
    }
    (true, format!("Ярлык создан: {}", lnk.display()))
}
