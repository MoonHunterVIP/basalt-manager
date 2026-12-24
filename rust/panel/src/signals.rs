//! Сигналы и выход (Unix: `signal()`; Windows: `SetConsoleCtrlHandler`).
//!
//! Флаги и обработчики живут в библиотеке, а не в main.rs, потому что их
//! делят два модуля: main.rs (цикл приёмов соединений и уборка при выходе)
//! и tray.rs («Выход» из трея — `tray_quit`).

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
// CTRL_APP и уборка консольного обработчика — только Windows-цель
#[cfg(windows)]
use std::sync::Arc;
#[cfg(windows)]
use crate::{paths, server, state};

/// Штатный останов: цикл приёмов соединений и уборка при выходе.
pub static STOP: AtomicBool = AtomicBool::new(false);
/// Номер сигнала, которым остановили панель (0 — штатный путь): код выхода
/// 128+номер, как у Python.
pub static STOP_SIG: AtomicI32 = AtomicI32::new(0);

// -------------------------------------------------------------------  Unix

#[cfg(unix)]
const SIGNAL_INT: i32 = 2;
#[cfg(unix)]
const SIGNAL_TERM: i32 = 15;
#[cfg(unix)]
const SIGNAL_HUP: i32 = 1;

#[cfg(unix)]
extern "C" {
    fn signal(sig: i32, handler: Option<extern "C" fn(i32)>) -> usize;
    fn raise(sig: i32) -> i32;
}

#[cfg(unix)]
extern "C" fn on_signal(sig: i32) {
    STOP_SIG.store(sig, Ordering::Relaxed);
    STOP.store(true, Ordering::Relaxed);
}

/// Ctrl+C, `kill` и закрытие терминала (SIGHUP) должны приводить к той же
/// уборке, что и в Python (`_install_exit_hooks`): обработчик только выставляет
/// флаги (в обработчике сигнала можно делать только атомарные операции), его
/// видит цикл приём соединений, а главный поток доделывает выход.
#[cfg(unix)]
pub fn install_signals() {
    unsafe {
        signal(SIGNAL_INT, Some(on_signal));
        signal(SIGNAL_TERM, Some(on_signal));
        signal(SIGNAL_HUP, Some(on_signal));
    }
}

/// «Выход» из трея.
///
/// Linux: тот же путь выхода, что и SIGTERM (Python: `os.kill(os.getpid(),
/// signal.SIGTERM)` → обработчик сигнала → штатная уборка, код 128+15).
#[cfg(unix)]
pub(crate) fn tray_quit() {
    unsafe {
        raise(SIGNAL_TERM);
    }
}

// -----------------------------------------------------------------  Windows

/// Консольные события: Python вешает SetConsoleCtrlHandler (`_win_console_handler`)
/// и обработчики сигналов SIGINT/SIGBREAK; уборка в обоих случаях одна —
/// `_exit_stop_server` + `_cleanup_marker`. Приложение и маркер ставит main.rs.
#[cfg(windows)]
pub static CTRL_APP: std::sync::OnceLock<Arc<state::App>> = std::sync::OnceLock::new();
#[cfg(windows)]
pub static CTRL_MARKER: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

#[cfg(windows)]
unsafe extern "system" {
    // SetConsoleCtrlHandler — kernel32 (линкуется std)
    fn SetConsoleCtrlHandler(handler: Option<extern "system" fn(u32) -> i32>, add: i32) -> i32;
}

/// Коды выхода как у Python: Ctrl+C (SIGINT=2) → 130, Ctrl+Break (SIGBREAK=21)
/// → 149, закрытие окна/выход из системы/выключение ПК → 0 (`os._exit(0)`).
/// Уборка синхронная: CTRL_CLOSE даёт процессу около пяти секунд, доживать
/// потом не дадут.
#[cfg(windows)]
extern "system" fn on_console_ctrl(ctrl_type: u32) -> i32 {
    let code: i32 = match ctrl_type {
        0 => 130, // CTRL_C_EVENT
        1 => 149, // CTRL_BREAK_EVENT
        _ => 0,   // 2 — закрытие окна, 5 — выход из системы, 6 — выключение
    };
    if let Some(app) = CTRL_APP.get() {
        server::exit_stop_server(app);
        // маркер снимаем, только если он всё ещё наш (Python: _cleanup_marker)
        if let Some(marker) = CTRL_MARKER.get() {
            let data = paths::read_json(marker);
            let ours = data.get("app").and_then(|v| v.as_str()) == Some("basalt-manager2")
                && data.get("pid").and_then(|v| v.as_i64()).unwrap_or(0)
                    == std::process::id() as i64;
            if ours {
                let _ = std::fs::remove_file(marker);
            }
        }
    }
    std::process::exit(code);
}

#[cfg(windows)]
pub fn install_signals() {
    // TRUE — обрабатываем сами (цепочка обработчиков не передаётся дальше)
    unsafe {
        SetConsoleCtrlHandler(Some(on_console_ctrl), 1);
    }
}

/// «Выход» из трея.
///
/// Windows (браузерный режим): Python — PostQuitMessage → shutdown HTTP →
/// штатный finally с кодом 0 (не 143!): гасим цикл приёмов флагом.
#[cfg(windows)]
pub(crate) fn tray_quit() {
    STOP.store(true, Ordering::Relaxed);
}