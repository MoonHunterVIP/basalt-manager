//! Установка/удаление user-локальной копии панели (Python: раздел 10a2 —
//! `install_manager`, `install_manager_api`, `uninstall_manager`).
//!
//! Ставится всё в home, система остаётся чистой (неизменяемые дистрибутивы
//! вроде Bazzite):
//!   ~/.local/lib/basalt-manager/    — бинарь панели, маркер .installed;
//!   ~/.local/bin/basalt-manager     — лончер (запускает бинарь, аргументы
//!                                     пробрасывает как есть);
//!   ~/.local/share/applications/…   — ярлык в меню приложений;
//!   ~/.config/autostart/…           — запуск при входе (только с --autostart).
//!
//! Состояние (настройки, логи) живёт в ~/.local/share/basalt-manager (XDG) и
//! общее с версией AppImage. Движок и модели установщиком НЕ ставятся: панель
//! при первом запуске предложит установить движок в ~/Basalt.
//!
//! Отличие от Python: вместо скрипта ставится сам бинарь, лончер не проверяет
//! версию Python (бинарю она не нужна).

use crate::{paths, settings, shortcut};
#[cfg(windows)]
use crate::{proc, server, state};
use std::fs;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Python: `_installed_copy_paths` — пути установленной копии: каталог кода,
/// лончер, запись autostart.
pub(crate) fn installed_copy_paths() -> (PathBuf, PathBuf, PathBuf) {
    let home = paths::home();
    let lib = home.join(".local").join("lib").join("basalt-manager");
    let launcher = home.join(".local").join("bin").join("basalt-manager");
    let autostart = home.join(".config").join("autostart").join("basalt-manager.desktop");
    (lib, launcher, autostart)
}

/// Лончер установленной копии: запускает панель, аргументы пробрасывает как
/// есть. Python-версия (`_LAUNCHER_SH`) дополнительно ищет Python 3.10+ —
/// бинарю Rust это не нужно.
const LAUNCHER_SH: &str = r#"#!/bin/sh
# Basalt Manager — лончер установленной копии (~/.local/lib/basalt-manager).
# Запускает панель, аргументы пробрасывает как есть.
set -eu
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
SCRIPT=$HERE/../lib/basalt-manager/basalt-manager-panel
if [ ! -f "$SCRIPT" ]; then
  echo "Менеджер не найден: $SCRIPT" >&2
  echo "Переустановите: запустите basalt-install.sh из архива дистрибутива" >&2
  exit 1
fi
exec "$SCRIPT" "$@"
"#;

/// Имя бинаря в установленной копии.
const BIN_NAME: &str = "basalt-manager-panel";

/// Python: `install_manager` — устанавливает user-локальную копию менеджера
/// в ~/.local (без root). Возвращает (код возврата, отчёт). emit=true —
/// CLI-режим: отчёт печатается на stdout (как print в Python, в том числе
/// до замены процесса при launch); emit=false — API-режим: отчёт только
/// строкой (Python перехватывает stdout через redirect_stdout).
/// Ошибка файловой системы — Err.
#[cfg_attr(windows, allow(unreachable_code))] // Windows-ветка выше — единственный путь
pub fn install_manager(
    launch: bool,
    autostart: bool,
    no_browser: bool,
    port: u16,
    emit: bool,
) -> Result<(i32, String), String> {
    #[cfg(windows)]
    {
        // Python: на Windows менеджер ставится установщиком
        // (BasaltManager-Setup.exe), копия скрипта не нужна: print + return 2
        let _ = (launch, autostart, no_browser, port);
        let report = "Windows: менеджер ставится установщиком (BasaltManager-Setup.exe) — копия скрипта не нужна.\n";
        if emit {
            print!("{report}");
            use std::io::Write;
            let _ = std::io::stdout().flush();
        }
        return Ok((2, report.to_string()));
    }
    let src = std::env::current_exe().map_err(|e| format!("{e}"))?;
    let (lib, launcher, autostart_file) = installed_copy_paths();

    fs::create_dir_all(&lib).map_err(|e| format!("{e}"))?;
    let installed_bin = lib.join(BIN_NAME);
    fs::copy(&src, &installed_bin).map_err(|e| format!("{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&installed_bin, fs::Permissions::from_mode(0o755));
    }
    // Иконка рядом с копией (Python копирует basalt-mark.svg из ROOT): у Rust
    // она встроенная — пишем её байт в байт, как MARK_SVG Python-версии
    let _ = fs::write(lib.join("basalt-manager.svg"), crate::assets::icon());
    // Маркер: состояние установленной копии живёт в XDG; содержимое — путь
    // лончера (его .desktop-ярлык использует для Exec)
    fs::write(lib.join(".installed"), format!("{}\n", launcher.display())).map_err(|e| format!("{e}"))?;

    fs::create_dir_all(launcher.parent().unwrap_or(Path::new("."))).map_err(|e| format!("{e}"))?;
    fs::write(&launcher, LAUNCHER_SH).map_err(|e| format!("{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).map_err(|e| format!("{e}"))?;
    }

    let (ok, msg) = shortcut::install_desktop(false, Some(&installed_bin));
    let desktop_msg = if ok { msg } else { format!("ярлык не создан: {msg}") };

    if autostart {
        fs::create_dir_all(autostart_file.parent().unwrap_or(Path::new(".")))
            .map_err(|e| format!("{e}"))?;
        fs::write(
            &autostart_file,
            format!(
                "[Desktop Entry]\nType=Application\nName=Basalt Manager\nComment=Панель сервера Basalt (трей)\nExec={} --no-browser\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
                launcher.display()
            ),
        )
        .map_err(|e| format!("{e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&autostart_file, fs::Permissions::from_mode(0o644));
        }
    }

    let mut report = String::new();
    report.push_str("Basalt Manager установлен (user-local, без root):\n");
    report.push_str(&format!("  копия:     {}\n", lib.display()));
    let hint = if shortcut::which("basalt-manager") {
        ""
    } else {
        "  (если ~/.local/bin не в PATH — перезайдите в сессию или добавьте вручную)\n"
    };
    let launcher_s = launcher.display().to_string();
    report.push_str(&format!("  лончер:    {launcher_s}{hint}"));
    report.push_str(&format!("  {desktop_msg}\n"));
    if autostart {
        report.push_str(&format!(
            "  автозапуск: {} (значок в трее, без браузера)\n",
            autostart_file.display()
        ));
    }
    report.push_str(&format!(
        "  состояние: {} (настройки и логи; общее с AppImage)\n",
        paths::xdg_state_dir().display()
    ));
    report.push_str("Движок и модели установщиком не ставятся: панель при первом запуске\n");
    report.push_str("предложит установить движок в ~/Basalt.\n");

    if emit {
        // Python печатает отчёт построчно print() — один print всего отчёта
        // даёт те же байты на stdout
        print!("{report}");
        use std::io::Write;
        let _ = std::io::stdout().flush();
    }

    #[cfg(unix)]
    if launch {
        // только аргументы: argv[0] — сам лончер (Python: os.execv(launcher, argv),
        // где argv[0] — имя программы)
        let mut argv: Vec<String> = Vec::new();
        if no_browser {
            argv.push("--no-browser".to_string());
        }
        if port != 8090 {
            argv.push("--port".to_string());
            argv.push(port.to_string());
        }
        // заменяем процесс запущенной панелью; exec() возвращается только
        // при ошибке запуска
        use std::os::unix::process::CommandExt;
        let err = std::process::Command::new(&launcher).args(&argv).exec();
        // Python печатает эти строки print() — они попадают в перехваченный отчёт
        let tail = format!("Не удалось запустить панель: {err}\nЗапустите вручную: {launcher_s}\n");
        if emit {
            print!("{tail}");
        }
        report.push_str(&tail);
        return Ok((1, report));
    }
    Ok((0, report))
}

/// Python: `install_manager_api` — установка user-локальной копии из UI
/// (мастер первого запуска при запуске из AppImage). Отчёт install_manager
/// перехватываем в строку — процесс не перезапускаем (launch=False): текущая
/// панель продолжает работать, установленную копию можно запустить позже
/// лончером или из меню.
pub(crate) fn install_manager_api(autostart: bool) -> (bool, String) {
    match install_manager(false, autostart, true, 8090, false) {
        Err(e) => (false, format!("Не удалось установить: {e}")),
        Ok((rc, report)) => {
            if rc != 0 {
                let trimmed = report.trim();
                return (false, if trimmed.is_empty() { "Установка не выполнена".to_string() } else { trimmed.to_string() });
            }
            let (lib, _, _) = installed_copy_paths();
            let lib_s = lib.display().to_string();
            let extra = if autostart { ", автозапуск при входе включён" } else { "" };
            (
                true,
                format!(
                    "Копия установлена: {lib_s}{extra}. Запуск — лончером basalt-manager или из меню приложений; состояние общее с AppImage."
                ),
            )
        }
    }
}

/// Python: `_ask_uninstall_yes` — интерактивный вопрос из stdin (Linux):
/// да/нет. None — нет tty (неинтерактивный запуск) — тогда считаем «нет».
fn ask_uninstall_yes(prompt: &str, lang: &str) -> Option<bool> {
    if !std::io::stdin().is_terminal() {
        return None;
    }
    let base: [&str; 3] = ["y", "yes", "1"];
    let tokens: Vec<&str> = match lang {
        "ru" => vec!["д", "да"],
        "en" => vec!["y", "yes"],
        "es" => vec!["si", "s"],
        "it" => vec!["si", "s"],
        "ko" => vec!["예", "y"],
        "tr" => vec!["evet", "e"],
        "zh" => vec!["是", "y"],
        _ => vec![],
    };
    println!("{prompt}");
    let mut answer = String::new();
    if std::io::stdin().read_line(&mut answer).is_err() {
        return None;
    }
    let ans = answer.trim().to_lowercase();
    Some(base.contains(&ans.as_str()) || tokens.contains(&ans.as_str()))
}

/// Живёт ли на этом порту другой экземпляр менеджера (отвечает /api/state).
fn manager_alive(port: u16) -> bool {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_millis(1500))
        .timeout_read(Duration::from_millis(1500))
        .build();
    matches!(
        agent.get(&format!("http://127.0.0.1:{port}/api/state")).call(),
        Ok(r) if r.status() == 200
    )
}

/// Удаляет установленную копию точно: код, лончер, ярлык, autostart. Настройки
/// по умолчанию сохраняются (они общие с версией AppImage); с purge удаляются;
/// логи чистятся всегда, без вопроса. models — отдельный флаг: удалить папку с
/// моделями. engine — отдельный флаг: удалить папку движка со всем содержимым
/// (на Linux модели лежат внутри папки движка и удалятся вместе с ней); вместе
/// с ней чистится кэш vision в %TEMP% (Windows) / $TMPDIR (Linux). Конфиги
/// клиентских приложений не трогаются никогда.
///
/// None в флагах — спросить из stdin (нет tty — «нет»). lang_override —
/// фиксация --lang на этот запуск (Python: _LANG_OVERRIDE в current_lang()).
#[cfg_attr(windows, allow(unreachable_code))] // Windows-ветка выше — единственный путь
pub fn uninstall_manager(
    purge: Option<bool>,
    models: Option<bool>,
    engine: Option<bool>,
    lang_override: Option<&str>,
) -> (i32, String) {
    #[cfg(windows)]
    {
        // Python: IS_WIN → _win_uninstall — вместо stdin-вопросов диалоги
        // MessageBoxW, другой порядок шагов (реестр, ярлыки, UAC)
        return win_uninstall(purge, models, engine, lang_override);
    }
    let (lib, launcher, autostart_file) = installed_copy_paths();
    let xdg_state = paths::xdg_state_dir();
    let st = settings::load(&paths::state_dir().join("settings.json"));
    let p = paths::Paths::new(&st);
    let models_dir = p.models.clone();
    let engine_dir = p.engine.clone();

    // язык нужен только для stdin-вопросов (Python: current_lang внутри
    // _tr_uninst при None-флагах)
    let purge = match purge {
        Some(v) => v,
        None => {
            let lang = uninstall_lang(lang_override);
            ask_uninstall_yes(
                &tr_uninst("Удалить также настройки программы (состояние)? [y/N]: ", &lang),
                &lang,
            )
            .unwrap_or(false)
        }
    };
    // О моделях и движке спрашиваем только если соответствующая папка
    // существует — паритет с Windows win_uninstall_ask (иначе вопрос висел
    // в воздухе для того, чего нет)
    let models = match models {
        Some(v) => v,
        None => {
            if models_dir.is_dir() {
                let lang = uninstall_lang(lang_override);
                ask_uninstall_yes(
                    &tr_uninst("Удалить папку с моделями (установленные .basalt)? [y/N]: ", &lang),
                    &lang,
                )
                .unwrap_or(false)
            } else {
                false
            }
        }
    };
    let engine = match engine {
        Some(v) => v,
        None => {
            if engine_dir.is_dir() {
                let lang = uninstall_lang(lang_override);
                ask_uninstall_yes(
                    &tr_uninst("Удалить движок Basalt (папку с движком)? [y/N]: ", &lang),
                    &lang,
                )
                .unwrap_or(false)
            } else {
                false
            }
        }
    };

    let mut report = String::new();
    // Если менеджер из установленной копии запущен — предупреждаем: файлы
    // удалятся, процесс завершится сам (останавливать его принудительно не
    // будем)
    let mdata = paths::read_json(&xdg_state.join("manager.json"));
    if mdata.get("app").and_then(|v| v.as_str()) == Some("basalt-manager2") {
        let old_port = mdata.get("port").and_then(|v| v.as_i64()).unwrap_or(0);
        if old_port > 0 && manager_alive(old_port as u16) {
            report.push_str(&format!(
                "Внимание: Basalt Manager запущен на порту {old_port} — файлы удалятся, процесс завершится сам (или остановите его через «Выход» в трее).\n"
            ));
        }
    }

    let mut removed: Vec<String> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    if lib.exists() {
        match fs::remove_dir_all(&lib) {
            Ok(()) => removed.push(lib.display().to_string()),
            Err(e) => failed.push(format!("{}: {e}", lib.display())),
        }
    }
    if launcher.exists() {
        match fs::remove_file(&launcher) {
            Ok(()) => removed.push(launcher.display().to_string()),
            Err(e) => failed.push(format!("{}: {e}", launcher.display())),
        }
    }
    let (ok, _) = shortcut::install_desktop(true, None);
    if ok {
        removed.push(shortcut::desktop_file().display().to_string());
    }
    if autostart_file.exists() {
        match fs::remove_file(&autostart_file) {
            Ok(()) => removed.push(autostart_file.display().to_string()),
            Err(e) => failed.push(format!("{}: {e}", autostart_file.display())),
        }
    }
    // Логи чистим всегда и без вопроса (чисто служебные файлы); настройки —
    // по ответу (purge). state_dir() здесь — каталог установленной копии (XDG).
    remove_state_logs(&paths::state_dir());
    if purge && xdg_state.exists() {
        match fs::remove_dir_all(&xdg_state) {
            Ok(()) => removed.push(format!("{} (настройки)", xdg_state.display())),
            Err(e) => failed.push(format!("{}: {e}", xdg_state.display())),
        }
    }
    if models && models_dir.is_dir() {
        match fs::remove_dir_all(&models_dir) {
            Ok(()) => removed.push(format!("{} (модели)", models_dir.display())),
            Err(e) => failed.push(format!("{}: {e}", models_dir.display())),
        }
    }
    if engine {
        if engine_dir.is_dir() {
            match fs::remove_dir_all(&engine_dir) {
                Ok(()) => removed.push(format!("{} (движок)", engine_dir.display())),
                Err(e) => failed.push(format!("{}: {e}", engine_dir.display())),
            }
        }
        removed.extend(remove_vision_temp_dirs());
    }

    report.push_str("Basalt Manager удалён:\n");
    for p in &removed {
        report.push_str(&format!("  удалено: {p}\n"));
    }
    if removed.is_empty() {
        report.push_str("  (нечего удалять — установленной копии нет)\n");
    }
    for p in &failed {
        report.push_str(&format!("  НЕ удалено: {p}\n"));
    }
    if !purge && xdg_state.exists() {
        report.push_str(&format!(
            "  сохранено: {} (настройки)\n",
            xdg_state.display()
        ));
        report.push_str(&format!(
            "            удалить: --purge или вручную rm -rf {}\n",
            xdg_state.display()
        ));
    }
    if !models && models_dir.is_dir() {
        report.push_str(&format!("  модели сохранены: {}\n", models_dir.display()));
    }
    if !engine && engine_dir.is_dir() {
        report.push_str(&format!(
            "  движок сохранён: {} (удалить: --engine или --full)\n",
            engine_dir.display()
        ));
    }
    // Финальная строка — только про конфиги клиентов: движок уже покрыт
    // списком «удалено» / строкой «движок сохранён» выше, дублировать его
    // здесь нечего (убирали прежнюю избыточность «движок сохранён» +
    // «Движок не тронут»).
    report.push_str("Конфиги клиентов не тронуты.\n");
    (if failed.is_empty() { 0 } else { 1 }, report)
}

/// Каталоги vision-кэша движка во временном каталоге (%TEMP% на Windows,
/// $TMPDIR/$TEMP на Linux) — имена начинаются с «basalt-vision-». Удаляются
/// вместе с движком (полное удаление): это его рабочие данные, после удаления
/// движка они осиротели. Ошибки молча пропускаются (каталог мог исчезнуть сам,
/// или быть занят запущенным процессом — тогда он останется, это не критично).
fn remove_vision_temp_dirs() -> Vec<String> {
    remove_vision_temp_dirs_in(&std::env::temp_dir())
}

/// Та же очистка, но в заданном каталоге — отделено от std::env::temp_dir(),
/// чтобы тест гонял её в песочнице и не трогал реальный TEMP (там может
/// работать живой движок).
fn remove_vision_temp_dirs_in(tmp: &Path) -> Vec<String> {
    let mut removed = Vec::new();
    let Ok(entries) = fs::read_dir(tmp) else {
        return removed;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        if !name.starts_with("basalt-vision-") {
            continue;
        }
        let path = e.path();
        if path.is_dir() {
            if fs::remove_dir_all(&path).is_ok() {
                removed.push(format!("{} (кэш vision)", path.display()));
            }
        } else if fs::remove_file(&path).is_ok() {
            removed.push(format!("{} (кэш vision)", path.display()));
        }
    }
    removed
}

/// Логи при удалении чистятся всегда и без вопроса — это чисто служебные
/// файлы (server.log): их не жалко, а настройка «сохранить состояние» про
/// настройки, а не про логи. Возвращает число удалённых файлов. Ошибки не
/// фатальны: файл мог быть занят запущенным процессом или уже исчезнуть.
fn remove_state_logs(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut n = 0;
    for e in entries.flatten() {
        let path = e.path();
        let is_log = path.is_file()
            && path
                .extension()
                .map(|x| x.eq_ignore_ascii_case("log"))
                .unwrap_or(false);
        if is_log && fs::remove_file(&path).is_ok() {
            n += 1;
        }
    }
    n
}

/// Python: `_tr_uninst` — переводит вопрос удаления на текущий язык
/// интерфейса. Два CLI-вопроса (stdin, Linux) и три текста диалогов
/// MessageBoxW (Windows, партия W4): заголовок и два вопроса удаления.
fn tr_uninst(text: &str, lang: &str) -> String {
    if lang == "ru" {
        return text.to_string();
    }
    let t = match (text, lang) {
        // --- заголовок и вопросы диалогов Windows (Python: _UNINST_TR) ---
        ("Удаление Basalt Manager", "en") => "Uninstalling Basalt Manager",
        ("Удаление Basalt Manager", "es") => "Desinstalación de Basalt Manager",
        ("Удаление Basalt Manager", "it") => "Disinstallazione di Basalt Manager",
        ("Удаление Basalt Manager", "ko") => "Basalt Manager 제거",
        ("Удаление Basalt Manager", "tr") => "Basalt Manager kaldırılıyor",
        ("Удаление Basalt Manager", "zh") => "正在卸载 Basalt Manager",
        (
            "Удалить также настройки программы?\n\nДа — удалить настройки.\nНет — сохранить настройки (при переустановке они будут восстановлены).",
            "en",
        ) => {
            "Also delete the program's settings?\n\nYes — delete the settings.\nNo — keep the settings (they will be restored on reinstall)."
        }
        (
            "Удалить также настройки программы?\n\nДа — удалить настройки.\nНет — сохранить настройки (при переустановке они будут восстановлены).",
            "es",
        ) => {
            "¿Eliminar también la configuración del programa?\n\nSí — eliminar la configuración.\nNo — conservar la configuración (se restaurará al reinstalar)."
        }
        (
            "Удалить также настройки программы?\n\nДа — удалить настройки.\nНет — сохранить настройки (при переустановке они будут восстановлены).",
            "it",
        ) => {
            "Eliminare anche le impostazioni del programma?\n\nSì — eliminare le impostazioni.\nNo — conservare le impostazioni (saranno ripristinate alla reinstallazione)."
        }
        (
            "Удалить также настройки программы?\n\nДа — удалить настройки.\nНет — сохранить настройки (при переустановке они будут восстановлены).",
            "ko",
        ) => {
            "프로그램의 설정도 삭제할까요?\n\n예 — 설정 삭제.\n아니요 — 설정 보존 (재설치 시 복원됩니다)."
        }
        (
            "Удалить также настройки программы?\n\nДа — удалить настройки.\nНет — сохранить настройки (при переустановке они будут восстановлены).",
            "tr",
        ) => {
            "Programın ayarları da silinsin mi?\n\nEvet — ayarları sil.\nHayır — ayarları sakla (yeniden kurulumda geri gelir)."
        }
        (
            "Удалить также настройки программы?\n\nДа — удалить настройки.\nНет — сохранить настройки (при переустановке они будут восстановлены).",
            "zh",
        ) => {
            "是否同时删除程序的设置？\n\n是 — 删除设置。\n否 — 保留设置（重新安装时会恢复）。"
        }
        (
            "Удалить папку с моделями (установленные .basalt)?\n\nДа — удалить модели.\nНет — сохранить модели.",
            "en",
        ) => {
            "Delete the models folder (installed .basalt files)?\n\nYes — delete the models.\nNo — keep the models."
        }
        (
            "Удалить папку с моделями (установленные .basalt)?\n\nДа — удалить модели.\nНет — сохранить модели.",
            "es",
        ) => {
            "¿Eliminar la carpeta de modelos (.basalt instalados)?\n\nSí — eliminar los modelos.\nNo — conservar los modelos."
        }
        (
            "Удалить папку с моделями (установленные .basalt)?\n\nДа — удалить модели.\nНет — сохранить модели.",
            "it",
        ) => {
            "Eliminare la cartella dei modelli (.basalt installati)?\n\nSì — eliminare i modelli.\nNo — conservare i modelli."
        }
        (
            "Удалить папку с моделями (установленные .basalt)?\n\nДа — удалить модели.\nНет — сохранить модели.",
            "ko",
        ) => {
            "모델 폴더(설치된 .basalt)를 삭제할까요?\n\n예 — 모델 삭제.\n아니요 — 모델 보존."
        }
        (
            "Удалить папку с моделями (установленные .basalt)?\n\nДа — удалить модели.\nНет — сохранить модели.",
            "tr",
        ) => {
            "Modeller klasörü (kurulu .basalt) silinsin mi?\n\nEvet — modelleri sil.\nHayır — modelleri sakla."
        }
        (
            "Удалить папку с моделями (установленные .basalt)?\n\nДа — удалить модели.\nНет — сохранить модели.",
            "zh",
        ) => {
            "是否删除模型文件夹（已安装的 .basalt）？\n\n是 — 删除模型。\n否 — 保留模型。"
        }
        // --- вопрос про движок (диалоги Windows) ---
        (
            "Удалить движок Basalt (папку с движком)?\n\nДа — удалить движок со всем содержимым.\nНет — сохранить движок.",
            "en",
        ) => {
            "Delete the Basalt engine (its folder)?\n\nYes — delete the engine with all its contents.\nNo — keep the engine."
        }
        (
            "Удалить движок Basalt (папку с движком)?\n\nДа — удалить движок со всем содержимым.\nНет — сохранить движок.",
            "es",
        ) => {
            "¿Eliminar el motor Basalt (su carpeta)?\n\nSí — eliminar el motor con todo su contenido.\nNo — conservar el motor."
        }
        (
            "Удалить движок Basalt (папку с движком)?\n\nДа — удалить движок со всем содержимым.\nНет — сохранить движок.",
            "it",
        ) => {
            "Eliminare il motore Basalt (la sua cartella)?\n\nSì — eliminare il motore con tutto il suo contenuto.\nNo — conservare il motore."
        }
        (
            "Удалить движок Basalt (папку с движком)?\n\nДа — удалить движок со всем содержимым.\nНет — сохранить движок.",
            "ko",
        ) => {
            "Basalt 엔진(폴더)을 삭제할까요?\n\n예 — 엔진과 모든 내용을 삭제.\n아니요 — 엔진 보존."
        }
        (
            "Удалить движок Basalt (папку с движком)?\n\nДа — удалить движок со всем содержимым.\nНет — сохранить движок.",
            "tr",
        ) => {
            "Basalt motorunu (klasörünü) silinsin mi?\n\nEvet — motoru tüm içeriğiyle sil.\nHayır — motoru sakla."
        }
        (
            "Удалить движок Basalt (папку с движком)?\n\nДа — удалить движок со всем содержимым.\nНет — сохранить движок.",
            "zh",
        ) => {
            "是否删除 Basalt 引擎（其文件夹）？\n\n是 — 删除引擎及其全部内容。\n否 — 保留引擎。"
        }
        // --- вопросы stdin (Linux) ---
        ("Удалить также настройки программы (состояние)? [y/N]: ", "en") => {
            "Also delete the program's settings (state)? [y/N]: "
        }
        ("Удалить также настройки программы (состояние)? [y/N]: ", "es") => {
            "¿Eliminar también la configuración (estado)? [y/N]: "
        }
        ("Удалить также настройки программы (состояние)? [y/N]: ", "it") => {
            "Eliminare anche le impostazioni (stato)? [y/N]: "
        }
        ("Удалить также настройки программы (состояние)? [y/N]: ", "ko") => {
            "설정(상태)도 삭제할까요? [y/N]: "
        }
        ("Удалить также настройки программы (состояние)? [y/N]: ", "tr") => {
            "Ayarlar (durum) da silinsin mi? [y/N]: "
        }
        ("Удалить также настройки программы (состояние)? [y/N]: ", "zh") => {
            "是否同时删除设置（状态）？[y/N]: "
        }
        ("Удалить папку с моделями (установленные .basalt)? [y/N]: ", "en") => {
            "Delete the models folder (installed .basalt)? [y/N]: "
        }
        ("Удалить папку с моделями (установленные .basalt)? [y/N]: ", "es") => {
            "¿Eliminar la carpeta de modelos (.basalt instalados)? [y/N]: "
        }
        ("Удалить папку с моделями (установленные .basalt)? [y/N]: ", "it") => {
            "Eliminare la cartella dei modelli (.basalt installati)? [y/N]: "
        }
        ("Удалить папку с моделями (установленные .basalt)? [y/N]: ", "ko") => {
            "모델 폴더(설치된 .basalt)를 삭제할까요? [y/N]: "
        }
        ("Удалить папку с моделями (установленные .basalt)? [y/N]: ", "tr") => {
            "Modeller klasörü (kurulu .basalt) silinsin mi? [y/N]: "
        }
        ("Удалить папку с моделями (установленные .basalt)? [y/N]: ", "zh") => {
            "是否删除模型文件夹（已安装的 .basalt）？[y/N]: "
        }
        // --- вопрос про движок (stdin, Linux) ---
        ("Удалить движок Basalt (папку с движком)? [y/N]: ", "en") => {
            "Delete the Basalt engine (its folder)? [y/N]: "
        }
        ("Удалить движок Basalt (папку с движком)? [y/N]: ", "es") => {
            "¿Eliminar el motor Basalt (su carpeta)? [y/N]: "
        }
        ("Удалить движок Basalt (папку с движком)? [y/N]: ", "it") => {
            "Eliminare il motore Basalt (la sua cartella)? [y/N]: "
        }
        ("Удалить движок Basalt (папку с движком)? [y/N]: ", "ko") => {
            "Basalt 엔진(폴더)을 삭제할까요? [y/N]: "
        }
        ("Удалить движок Basalt (папку с движком)? [y/N]: ", "tr") => {
            "Basalt motorunu (klasörü) silinsin mi? [y/N]: "
        }
        ("Удалить движок Basalt (папку с движком)? [y/N]: ", "zh") => {
            "是否删除 Basalt 引擎（其文件夹）？[y/N]: "
        }
        _ => text,
    };
    t.to_string()
}

/// Язык для вопросов удаления — override → настройка ui_lang → ru
/// (Python: current_lang()).
fn uninstall_lang(override_lang: Option<&str>) -> String {
    let st = settings::load(&paths::state_dir().join("settings.json"));
    settings::current_lang(&st, override_lang)
}

// ============================================== Windows: удаление (партия W4)
// Порт Python-овских `_win_uninstall` и хелперов: удаление установленной
// копии (Параметры → Приложения → Basalt Manager → Удалить, или
// BasaltManager.exe --uninstall). Отчёт печатается ВНУТРИ до итогового окна
// (Python: print → messagebox.showinfo), поэтому возвращается пустая строка —
// main печатать нечего.

/// Python: `_WIN_UNINSTALL_SUBKEY` — запись реестра установленной копии
/// (Параметры → Приложения).
#[cfg(windows)]
const WIN_UNINSTALL_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Basalt Manager";
#[cfg(windows)]
const WIN_UNINSTALL_SUBKEY_WOW: &str =
    r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\Basalt Manager";
/// Запись Uninstall установщика Inno Setup (решение 14.3 #3): ключ
/// «{AppId}_is1». BasaltManager.exe --uninstall снимает и её — оба пути
/// удаления (штатный деинсталлятор Inno и командная строка) оставляют
/// систему чистой. GUID зафиксирован в installer/BasaltManager-Setup.iss
/// (MyAppId) — менять только вместе с ним; юнит-тест сверяет ключ с .iss.
/// На системах без Inno-установки ключа нет — снятие молча пропускается.
#[cfg_attr(not(windows), allow(dead_code))] // на unix константа нужна только тесту сверки
const WIN_INNO_UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{E4A33C4C-4696-4901-AFE9-F00594EF4A55}_is1";

/// Python: `_win_uninstall_key_where` — где лежит запись Uninstall: "hkcu"
/// (установка для текущего пользователя) или "hklm" (для всех пользователей
/// — удаление требует администратора); None — записи нет (копия уже удалена).
#[cfg(windows)]
fn win_uninstall_key_where() -> Option<&'static str> {
    let variants = [
        (crate::win::HKEY_CURRENT_USER, WIN_UNINSTALL_SUBKEY, "hkcu"),
        (crate::win::HKEY_LOCAL_MACHINE, WIN_UNINSTALL_SUBKEY, "hklm"),
        (crate::win::HKEY_LOCAL_MACHINE, WIN_UNINSTALL_SUBKEY_WOW, "hklm"),
    ];
    for (root, sub, name) in variants {
        if crate::win::reg_key_exists(root, sub) {
            return Some(name);
        }
    }
    None
}

/// Python: `_win_app_dir` — каталог программы: откуда запущен сам exe
/// (Rust-бинарь всегда «frozen»); фолбэк — стандартное место внутри единой
/// папки Basalt: %LOCALAPPDATA%\Basalt\manager.
#[cfg(windows)]
fn win_app_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            return parent.to_path_buf();
        }
    }
    let local = std::env::var("LOCALAPPDATA")
        .unwrap_or_else(|_| format!("{}\\AppData\\Local", paths::home().display()));
    PathBuf::from(local).join("Basalt").join("manager")
}

/// Python: `_win_shortcut_dirs` — каталоги, где могут лежать ярлыки: меню
/// Пуск (пользователь и все пользователи) и рабочие столы (пользовательский
/// и общий).
#[cfg(windows)]
fn win_shortcut_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(appdata) = std::env::var("APPDATA") {
        dirs.push(
            PathBuf::from(appdata)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }
    if let Ok(programdata) = std::env::var("PROGRAMDATA") {
        dirs.push(
            PathBuf::from(programdata)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }
    dirs.push(paths::home().join("Desktop"));
    if let Ok(public) = std::env::var("PUBLIC") {
        dirs.push(PathBuf::from(public).join("Desktop"));
    }
    dirs
}

/// Рекурсивно собирает файлы с данным расширением (Python: Path.rglob).
/// Нечитаемый каталог пропускается (Python: OSError → continue).
#[cfg(windows)]
fn collect_files(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        if path.is_dir() {
            collect_files(&path, ext, out);
        } else if path.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext)) {
            out.push(path);
        }
    }
}

/// Рекурсивно собирает каталоги (Python: rglob("*") + фильтр is_dir).
#[cfg(windows)]
fn collect_dirs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        if path.is_dir() {
            out.push(path.clone());
            collect_dirs(&path, out);
        }
    }
}

/// Каталог пуст (Python: `not any(sub.iterdir())`); при ошибке — не пуст.
#[cfg(windows)]
fn dir_is_empty(dir: &Path) -> bool {
    match fs::read_dir(dir) {
        Ok(mut it) => it.next().is_none(),
        Err(_) => false,
    }
}

/// Python: `_win_remove_shortcuts` — убирает ярлыки Basalt Manager (.lnk)
/// и опустевшие одноимённые папки.
#[cfg(windows)]
fn win_remove_shortcuts() -> Vec<String> {
    let mut removed = Vec::new();
    for d in win_shortcut_dirs() {
        if !d.exists() {
            continue;
        }
        let mut lnks = Vec::new();
        collect_files(&d, "lnk", &mut lnks);
        for lnk in lnks {
            let name = lnk
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            // убираем только НАШИ ярлыки (shortcut.rs создаёт «Basalt Manager.lnk»;
            // «basalt.lnk» — имя старых версий). Подстрока «basalt» сносила и
            // чужие ярлыки («Basalt Toolkit») — находка аудита 1.2
            if name != "basalt manager.lnk" && name != "basalt.lnk" {
                continue;
            }
            if fs::remove_file(&lnk).is_ok() {
                removed.push(lnk.display().to_string());
            }
        }
        // Опустевшие папки с «basalt» в имени — убираем с самых глубоких
        // (Python: sort по len(parts) reverse — дети раньше родителей)
        let mut dirs = Vec::new();
        collect_dirs(&d, &mut dirs);
        dirs.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
        for sub in dirs {
            let name = sub
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if name.contains("basalt") && dir_is_empty(&sub) {
                let _ = fs::remove_dir(&sub);
            }
        }
    }
    removed
}

/// Python: `_win_remove_autostart` — убирает запись автозапуска при входе
/// (HKCU Run «Basalt Manager»), если она есть.
#[cfg(windows)]
fn win_remove_autostart() -> bool {
    crate::win::reg_delete_value(
        crate::win::HKEY_CURRENT_USER,
        r"Software\Microsoft\Windows\CurrentVersion\Run",
        "Basalt Manager",
    )
}

/// Python: `_win_relaunch_elevated` — перезапускает себя с правами
/// администратора (запрос UAC): удаление копии, установленной для всех
/// пользователей, пишет в HKLM и Program Files. True — перезапуск запущен.
#[cfg(windows)]
fn win_relaunch_elevated(extra: &[&str]) -> bool {
    // Rust-бинарь всегда «frozen»: exe — сам он, params — аргументы как есть
    let Ok(exe) = std::env::current_exe() else {
        return false; // Python: исключение → False
    };
    crate::win::shell_execute_runas(&exe.to_string_lossy(), &extra.join(" "))
}

/// Python: `_win_schedule_delete` — планирует удаление каталога после нашего
/// выхода: сам exe ещё занят (этот процесс работает из него), поэтому
/// удаление отдаётся отдельному cmd. Повторяет rmdir до ~80 с (40 попыток
/// по ~2 с): процесс удалятора выходит только после закрытия итогового
/// диалога, а пользователь может жать «ОК» дольше однократной задержки —
/// без повторов rmdir попадал в занятый образ exe и папка установки
/// оставалась. Скрипт — временный .bat в %TEMP% (одной строкой cmd-цикл
/// не выразить).
#[cfg(windows)]
fn win_schedule_delete(path: &Path) {
    if !path.exists() {
        return;
    }
    let dir = path.display().to_string();
    let bat = format!(
        "@echo off\r\nset /a n=0\r\n:loop\r\nrmdir /s /q \"{dir}\"\r\nif not exist \"{dir}\" goto done\r\nping 127.0.0.1 -n 3 >nul\r\nset /a n+=1\r\nif %n% lss 40 goto loop\r\n:done\r\ndel \"%~f0\"\r\n"
    );
    // Уникальное имя .bat на каждый вызов: win_schedule_delete вызывают
    // несколько раз за запуск (программа, состояние, модели, движок). При
    // общем имени (pid) следующий вызов перезаписывал бы .bat раньше, чем
    // предыдущий cmd успел бы его прочитать, и каталог остался бы undeleted.
    static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let bat_path = std::env::temp_dir()
        .join(format!("basalt-cleanup-{}-{seq}.bat", std::process::id()));
    if std::fs::write(&bat_path, bat.as_bytes()).is_err() {
        return;
    }
    use std::os::windows::process::CommandExt;
    // Python: Popen без ожидания; CREATE_NO_WINDOW — окно cmd не мигает
    let _ = std::process::Command::new("cmd")
        .arg("/c")
        .arg(&bat_path)
        .creation_flags(0x0800_0000)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Python: `_win_uninstall_ask` — спрашивает, что делать с настройками и
/// логами, с моделями и с движком. Аналог tkinter askyesnocancel на MessageBoxW:
/// IDYES — удалить, IDNO — сохранить, IDCANCEL — None.
#[cfg(windows)]
fn win_uninstall_ask(
    lang: &str,
    models_dir: &Path,
    engine_dir: &Path,
) -> (Option<bool>, Option<bool>, Option<bool>) {
    const MB_YESNOCANCEL: u32 = 0x3;
    const MB_ICONQUESTION: u32 = 0x20;
    const IDNO: i32 = 2;
    const IDYES: i32 = 6;
    let title = tr_uninst("Удаление Basalt Manager", lang);
    let ans = crate::win::message_box(
        MB_YESNOCANCEL | MB_ICONQUESTION,
        &title,
        &tr_uninst(
            "Удалить также настройки программы?\n\nДа — удалить настройки.\nНет — сохранить настройки (при переустановке они будут восстановлены).",
            lang,
        ),
    );
    let purge = match ans {
        IDYES => Some(true),
        IDNO => Some(false),
        _ => return (None, None, None), // отмена
    };
    let mut models = None;
    if models_dir.is_dir() {
        let ans2 = crate::win::message_box(
            MB_YESNOCANCEL | MB_ICONQUESTION,
            &title,
            &tr_uninst(
                "Удалить папку с моделями (установленные .basalt)?\n\nДа — удалить модели.\nНет — сохранить модели.",
                lang,
            ),
        );
        // Python: отмена и исключение (нет GUI) → False
        models = Some(ans2 == IDYES);
    }
    let mut engine = None;
    if engine_dir.is_dir() {
        let ans3 = crate::win::message_box(
            MB_YESNOCANCEL | MB_ICONQUESTION,
            &title,
            &tr_uninst(
                "Удалить движок Basalt (папку с движком)?\n\nДа — удалить движок со всем содержимым.\nНет — сохранить движок.",
                lang,
            ),
        );
        // отмена (нет GUI) → False: движок сохранить
        engine = Some(ans3 == IDYES);
    }
    (purge, models, engine)
}

/// Python: `_win_uninstall` — удаление установленной копии на Windows.
/// purge=None — спросить пользователя; True — удалить настройки сразу
/// (--purge); False — сохранить (логи чистятся всегда, без вопроса). models — отдельно (--models):
/// удалить папку с моделями. engine — отдельно (--engine): удалить папку
/// движка со всем содержимым (+ кэш vision в %TEMP%). Шаги: повышение прав
/// при необходимости (копия для всех пользователей), остановка движка и
/// менеджера, снятие записи Uninstall, ярлыков и автозапуска, отложенное
/// удаление папки программы (и состояния/движка — по флагам). По умолчанию
/// движок и модели сохраняются; --full удаляет всё начисто.
#[cfg(windows)]
fn win_uninstall(
    purge: Option<bool>,
    models: Option<bool>,
    engine: Option<bool>,
    lang_override: Option<&str>,
) -> (i32, String) {
    let st = settings::load(&paths::state_dir().join("settings.json"));
    let p = paths::Paths::new(&st);
    let models_dir = p.models.clone();
    let engine_dir = p.engine.clone();
    let state_dir = paths::state_dir();

    // Копия для всех пользователей — удаление требует администратора.
    // Проверяем ДО вопросов: при перезапуске с повышенными правами вопросы
    // задаст уже повышенный процесс, и ответы не потеряются. Раньше порядок
    // был обратным: здесь спрашивали, а при перезапуске передавали только
    // флаги «Да» — отвеченное «Нет» спрашивалось заново в повышенном процессе.
    if win_uninstall_key_where() == Some("hklm") && !crate::win::is_user_admin() {
        let mut extra: Vec<&str> = vec!["--uninstall"];
        if purge == Some(true) {
            extra.push("--purge");
        }
        if models == Some(true) {
            extra.push("--models");
        }
        if engine == Some(true) {
            extra.push("--engine");
        }
        if win_relaunch_elevated(&extra) {
            println!("Удаление перезапускается с правами администратора…");
            return (0, String::new());
        }
        println!("Для удаления копии, установленной для всех пользователей, нужны права администратора");
        return (1, String::new());
    }

    let (mut purge, mut models, mut engine) = (purge, models, engine);
    if purge.is_none() || models.is_none() || engine.is_none() {
        let (ask_purge, ask_models, ask_engine) =
            win_uninstall_ask(&uninstall_lang(lang_override), &models_dir, &engine_dir);
        // Python: `if mode is None` — недостижимая ветка (_win_uninstall_ask
        // всегда возвращает кортеж); отмена даёт (None, None, None), и удаление
        // продолжается без удаления настроек/моделей/движка (безопасный дефолт) —
        // переносим поведение как есть
        if purge.is_none() {
            purge = ask_purge;
        }
        if models.is_none() {
            models = ask_models;
        }
        if engine.is_none() {
            engine = ask_engine;
        }
    }

    let mut removed: Vec<String> = Vec::new();
    // failed — честно заполняется: менеджер не удалось остановить/проверить
    // (Python заполнял его исключениями stop_server/winreg)
    let mut failed: Vec<String> = Vec::new();

    // 1. Движок: мягко гасим тот, что запущен менеджером (pidfile из каталога
    // состояния) — модель выгружается из памяти, а не обрывается SIGKILL
    if let Some(pid) = proc::pidfile_pid(&p.pidfile) {
        if pid != std::process::id() as i32 && proc::pid_alive(pid) {
            // Python: stop_server(term_wait=25, kill_wait=5) — на Windows это
            // taskkill /F /T и до 10 секунд ожидания
            let app = state::App::new(lang_override.map(str::to_string));
            let _ = server::stop_server(&app, &p, 25, 5);
            removed.push("сервер Basalt остановлен".to_string());
        }
    }

    // 2. Менеджер: если запущен — его файлы заняты, гасим процесс
    let mdata = paths::read_json(&state_dir.join("manager.json"));
    if mdata.get("app").and_then(|v| v.as_str()) == Some("basalt-manager2") {
        let pid = mdata.get("pid").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
        if pid != 0 && pid != std::process::id() as i32 && proc::pid_alive(pid) {
            // Маркер мог устареть (процесс упал без уборки) и PID —
            // переиспользован чужим процессом: перед kill сверяем имя образа.
            // Не удалось прочитать — не трогаем (лучше оставить папку, чем
            // убить чужой процесс).
            let is_ours = crate::win::process_image(pid).map(|img| {
                Path::new(&img)
                    .file_name()
                    .map(|f| f.to_string_lossy().to_lowercase())
                    .map(|n| n == "basaltmanager.exe")
                    .unwrap_or(false)
            });
            match is_ours {
                Some(true) => {
                    // taskkill может отсутствовать (урезанные среды) —
                    // деградируем; proc::cmd — CREATE_NO_WINDOW (Python:
                    // _no_console), окно не мигает
                    let _ = proc::cmd("taskkill")
                        .args(["/F", "/PID", &pid.to_string()])
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status();
                    // ждём освобождения образа exe и проверяем, что процесс
                    // действительно мёртв — иначе отчитаемся честно
                    let mut dead = false;
                    for _ in 0..40 {
                        if !proc::pid_alive(pid) {
                            dead = true;
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(50));
                    }
                    if dead {
                        removed.push(format!("менеджер остановлен (PID {pid})"));
                    } else {
                        failed.push(format!(
                            "менеджер (PID {pid}) не остановился — закройте его вручную, иначе папка установки останется"
                        ));
                    }
                }
                Some(false) => {
                    // PID занят чужим процессом — маркер устарел, трогать нечего
                    removed.push(format!(
                        "менеджер не найден (PID {pid} занят другим процессом — маркер устарел)"
                    ));
                }
                None => {
                    failed.push(format!(
                        "не удалось проверить процесс менеджера (PID {pid}) — при необходимости закройте его вручную"
                    ));
                }
            }
        }
    }

    // 3. Реестр: запись Uninstall (везде, где могла создаться) и автозапуск
    for (root, sub) in [
        (crate::win::HKEY_CURRENT_USER, WIN_UNINSTALL_SUBKEY),
        (crate::win::HKEY_LOCAL_MACHINE, WIN_UNINSTALL_SUBKEY),
        (crate::win::HKEY_LOCAL_MACHINE, WIN_UNINSTALL_SUBKEY_WOW),
        // запись установщика Inno Setup (решение 14.3 #3)
        (crate::win::HKEY_CURRENT_USER, WIN_INNO_UNINSTALL_KEY),
        (crate::win::HKEY_LOCAL_MACHINE, WIN_INNO_UNINSTALL_KEY),
    ] {
        if crate::win::reg_delete_key(root, sub) {
            removed.push(format!("реестр: HKCU/HKLM {sub}"));
        }
        // записи нет — уже удалена (Python: OSError → pass)
    }
    if win_remove_autostart() {
        removed.push("автозапуск при входе в систему".to_string());
    }

    // 3b. PATH: каталог терминала — на случай, если его добавлял однострочник
    // install.ps1/install.sh (десктопный Setup.exe терминал и PATH больше не
    // трогает). Убираем только когда каталог действительно в списке; тип
    // значения реестра сохраняем (REG_EXPAND_SZ с %USERPROFILE%… не ломаем).
    if let Some((cur, kind)) = crate::win::env_path() {
        let bin = win_app_dir().join("bin");
        let (new, changed) = crate::win::remove_path_entry(&cur, &bin.to_string_lossy());
        if changed && crate::win::set_env_path(&new, kind) {
            crate::win::broadcast_env_change();
            removed.push("PATH пользователя: каталог терминала".to_string());
        }
    }

    // 4. Ярлыки (меню Пуск, рабочие столы)
    removed.extend(win_remove_shortcuts());

    // 4b. Логи — чистим всегда и без вопроса (чисто служебные файлы);
    // настройки — по ответу (purge) ниже. Движок и менеджер уже остановлены,
    // так что server.log свободен.
    remove_state_logs(&state_dir);

    // Итоговое окно (Python: tkinter showinfo; MessageBoxW не падает —
    // MB_ICONINFORMATION как у tkinter icon='info'). Показываем ДО планирования
    // удаления папок: процесс выйдет сразу после «ОК», и повторный rmdir уже
    // не встретит живой образ собственного exe удалятора (при старом порядке
    // rmdir попадал в занятый образ, а если пользователь тянул с «ОК» дольше
    // задержки — папка установки оставалась).
    // Модели, лежащие внутри папки движка, удаляются вместе с ней — учитываем
    // это, чтобы не сказать «модели не тронуты», когда движок их унёс.
    let models_gone_with_engine = engine == Some(true) && models_dir.starts_with(&engine_dir);
    let models_deleted = models == Some(true) || models_gone_with_engine;
    let tail = match (engine == Some(true), models_deleted) {
        (true, true) => "Движок и модели удалены.",
        (true, false) => "Движок удалён.",
        (false, true) => "Модели удалены.",
        (false, false) => "Движок и модели не тронуты.",
    };
    crate::win::message_box(0x40, "Basalt Manager", &format!("Удаление завершено.\n\n{tail}"));

    // 5. Папки: программа; при purge — состояние; при --models — модели;
    // при --engine — папка движка (+ кэш vision в %TEMP%). Конфиги клиентов
    // НЕ трогаем никогда.
    let app_dir = win_app_dir();
    if app_dir.exists() {
        win_schedule_delete(&app_dir);
        removed.push(format!("{} (удалится через пару секунд)", app_dir.display()));
    }
    if purge == Some(true) && state_dir.exists() {
        win_schedule_delete(&state_dir);
        removed.push(format!("{} (настройки)", state_dir.display()));
    }
    if models == Some(true) && models_dir.is_dir() {
        win_schedule_delete(&models_dir);
        removed.push(format!("{} (модели)", models_dir.display()));
    }
    if engine == Some(true) {
        if engine_dir.is_dir() {
            win_schedule_delete(&engine_dir);
            removed.push(format!("{} (движок)", engine_dir.display()));
        }
        removed.extend(remove_vision_temp_dirs());
    }
    // Корневая папка Basalt — единый контейнер (manager/state/engine/models).
    // Удаляется только когда вычистили всё под ней: программа — всегда, а
    // состояние/модели/движок — по ответам. Если отвечено «да» на все три,
    // внутри не остаётся ничего — убираем и корень, на диске не останется
    // следов.
    // Безопасный ограничитель: корень берём как родителя каталога программы
    // (…\Basalt\manager), и лишь если тот действительно называется manager —
    // иначе (переносная копия, переименованная папка) родитель мог бы быть
    // чужим, и трогать его нельзя.
    // Отсутствующие папки моделей/движка — удалять нечего, они не мешают
    // убрать и корень (иначе после «Да» на все заданные вопросы пустой Basalt
    // оставался бы на диске).
    let state_gone = purge == Some(true);
    let models_gone = models == Some(true) || !models_dir.is_dir();
    let engine_gone = engine == Some(true) || !engine_dir.is_dir();
    if state_gone && models_gone && engine_gone {
        let is_manager_dir = app_dir
            .file_name()
            .map(|n| n == "manager")
            .unwrap_or(false);
        if is_manager_dir {
            if let Some(root) = app_dir.parent() {
                if root.is_dir() {
                    win_schedule_delete(root);
                    removed.push(format!("{} (корневая папка Basalt)", root.display()));
                }
            }
        }
    }

    // Отчёт — печатаем после итогового окна (Python печатал до; в GUI-режиме
    // вывода всё равно не видно, а в CLI-режиме отчёт теперь следует за «ОК»)
    println!("Basalt Manager удалён:");
    for r in &removed {
        println!("  удалено: {r}");
    }
    for f in &failed {
        println!("  НЕ удалено: {f}");
    }
    if purge != Some(true) && state_dir.exists() {
        println!("  сохранено: {} (настройки)", state_dir.display());
    }
    if models != Some(true) && models_dir.is_dir() && !models_gone_with_engine {
        println!("  модели сохранены: {}", models_dir.display());
    }
    if engine == Some(true) {
        println!("Конфиги клиентов не тронуты.");
    } else if engine_dir.is_dir() {
        println!(
            "Движок ({}) и конфиги клиентов не тронуты (удалить: --engine или --full).",
            engine_dir.display()
        );
    } else {
        println!("Конфиги клиентов не тронуты.");
    }

    (if failed.is_empty() { 0 } else { 1 }, String::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn перевод_вопросов_удаления() {
        let purge_q = "Удалить также настройки программы (состояние)? [y/N]: ";
        let models_q = "Удалить папку с моделями (установленные .basalt)? [y/N]: ";
        let engine_q = "Удалить движок Basalt (папку с движком)? [y/N]: ";
        // русский — без изменений; неизвестный язык — тоже без изменений
        assert_eq!(tr_uninst(purge_q, "ru"), purge_q);
        assert_eq!(tr_uninst(purge_q, "de"), purge_q);
        // все шесть языков для всех трёх вопросов
        assert_eq!(tr_uninst(purge_q, "en"),
                   "Also delete the program's settings (state)? [y/N]: ");
        assert_eq!(tr_uninst(purge_q, "ko"), "설정(상태)도 삭제할까요? [y/N]: ");
        assert_eq!(tr_uninst(models_q, "zh"), "是否删除模型文件夹（已安装的 .basalt）？[y/N]: ");
        assert_eq!(tr_uninst(models_q, "tr"), "Modeller klasörü (kurulu .basalt) silinsin mi? [y/N]: ");
        assert_eq!(tr_uninst(engine_q, "en"), "Delete the Basalt engine (its folder)? [y/N]: ");
        assert_eq!(tr_uninst(engine_q, "ko"), "Basalt 엔진(폴더)을 삭제할까요? [y/N]: ");
        assert_eq!(tr_uninst(engine_q, "zh"), "是否删除 Basalt 引擎（其文件夹）？[y/N]: ");
        for lang in ["es", "it"] {
            assert_ne!(tr_uninst(purge_q, lang), purge_q);
            assert_ne!(tr_uninst(models_q, lang), models_q);
            assert_ne!(tr_uninst(engine_q, lang), engine_q);
        }
    }

    #[test]
    fn перевод_диалогов_удаления_windows() {
        // GUI-тексты MessageBoxW (Python: _UNINST_TR) — паритет дословный
        let title = "Удаление Basalt Manager";
        let q1 = "Удалить также настройки программы?\n\nДа — удалить настройки.\nНет — сохранить настройки (при переустановке они будут восстановлены).";
        let q2 = "Удалить папку с моделями (установленные .basalt)?\n\nДа — удалить модели.\nНет — сохранить модели.";
        let q3 = "Удалить движок Basalt (папку с движком)?\n\nДа — удалить движок со всем содержимым.\nНет — сохранить движок.";
        assert_eq!(tr_uninst(title, "ru"), title);
        assert_eq!(tr_uninst(title, "en"), "Uninstalling Basalt Manager");
        assert_eq!(tr_uninst(title, "zh"), "正在卸载 Basalt Manager");
        assert_eq!(
            tr_uninst(q1, "ko"),
            "프로그램의 설정도 삭제할까요?\n\n예 — 설정 삭제.\n아니요 — 설정 보존 (재설치 시 복원됩니다)."
        );
        assert_eq!(
            tr_uninst(q2, "es"),
            "¿Eliminar la carpeta de modelos (.basalt instalados)?\n\nSí — eliminar los modelos.\nNo — conservar los modelos."
        );
        assert_eq!(
            tr_uninst(q2, "tr"),
            "Modeller klasörü (kurulu .basalt) silinsin mi?\n\nEvet — modelleri sil.\nHayır — modelleri sakla."
        );
        assert_eq!(
            tr_uninst(q3, "en"),
            "Delete the Basalt engine (its folder)?\n\nYes — delete the engine with all its contents.\nNo — keep the engine."
        );
        assert_eq!(
            tr_uninst(q3, "zh"),
            "是否删除 Basalt 引擎（其文件夹）？\n\n是 — 删除引擎及其全部内容。\n否 — 保留引擎。"
        );
        // неизвестный язык — без изменений
        assert_eq!(tr_uninst(q1, "de"), q1);
        assert_eq!(tr_uninst(q3, "de"), q3);
    }

    #[test]
    fn vision_temp_chistitsya() {
        // Песочница в TEMP (уникальное имя) — реальный TEMP с живым движком
        // не трогаем: чистим только basalt-vision-* внутри песочницы.
        let sandbox = std::env::temp_dir().join(format!("basalt-uninstall-test-{}", std::process::id()));
        fs::create_dir_all(&sandbox).unwrap();
        let v1 = sandbox.join("basalt-vision-aaa");
        let v2 = sandbox.join("basalt-vision-bbb");
        let keep = sandbox.join("other-dir");
        fs::create_dir_all(v1.join("sub")).unwrap();
        fs::write(v1.join("sub").join("f.bin"), b"x").unwrap();
        fs::create_dir_all(&v2).unwrap();
        fs::create_dir_all(&keep).unwrap();
        let removed = remove_vision_temp_dirs_in(&sandbox);
        assert_eq!(removed.len(), 2, "должны быть удалены ровно два vision-каталога");
        assert!(!v1.exists(), "basalt-vision-aaa удалён");
        assert!(!v2.exists(), "basalt-vision-bbb удалён");
        assert!(keep.exists(), "чужой каталог не тронут");
        fs::remove_dir_all(&sandbox).ok();
    }

    #[test]
    fn guid_inno_sovpadaet_s_iss() {
        // WIN_INNO_UNINSTALL_KEY и installer/BasaltManager-Setup.iss (MyAppId) —
        // фиксированный GUID в двух местах; тест страхует от расхождения.
        // Формат .iss: «#define MyAppId "{{GUID}» — «{{» экранирует открывающую
        // скобку Inno, закрывающая — скобка самого GUID (ключ реестра: {GUID}_is1).
        let iss = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../installer/BasaltManager-Setup.iss");
        let text = std::fs::read_to_string(&iss).expect("installer/BasaltManager-Setup.iss");
        let line = text
            .lines()
            .find(|l| l.starts_with("#define MyAppId"))
            .expect("#define MyAppId");
        let start = line.find("{{").expect("{{") + 2;
        let end = line.rfind('}').expect("}");
        let guid = &line[start..end];
        assert!(
            guid.len() == 36 && guid.matches('-').count() == 4,
            "GUID в .iss выглядит подозрительно: {guid:?}"
        );
        assert!(
            WIN_INNO_UNINSTALL_KEY.contains(guid),
            "WIN_INNO_UNINSTALL_KEY не содержит GUID из .iss ({guid})"
        );
    }
}
