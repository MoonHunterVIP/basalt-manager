//! Basalt Manager — ядро панели локального сервера Basalt (Rust).
//!
//! Библиотека объединяет все подсистемы панели: пути и настройки, конфиг
//! сервера и запуск, каталог моделей и закачки, жизненный цикл сервера,
//! детект форка под видеокарту, железо и метрики движка, конфиги клиентов,
//! обновления движка и панели. Ей пользуются два интерфейса с одним и тем же
//! поведением:
//!
//!   * панель `basalt-manager` (bin: main.rs) — HTTP-ядро, нативное окно и трей;
//!   * терминал `basalt` (rust/basalt-cli) — командная строка и TUI-монитор.
//!
//! История партий (портирование с Python-версии) — в doc-комментариях
//! отдельных модулей.
//!
//! Партия 1: HTTP-ядро (страницы, `/api/state`, `/api/key`, короткие маршруты).
//! Партия 3: жизненный цикл движка. Партия 4: загрузчик моделей и проверка
//! актуальности паков. Партия 5: обновления движка и панели. Партия 6:
//! конфиги клиентов и ярлык. Партия 7: установка/удаление копии. Партия 8:
//! значок в трее (SNI через zbus). Партия W9: нативное окно (Linux: GTK3 +
//! WebKit2GTK через dlopen, Windows: WebView2) — see window.rs.

pub mod assets;
pub mod clients;
pub mod community;
pub mod config;
pub mod dl;
pub mod fmt;
pub mod fork;
pub mod http;
pub mod hw;
pub mod install;
pub mod manager;
pub mod models;
pub mod msg;
pub mod paths;
pub mod payload;
pub mod proc;
pub mod server;
pub mod settings;
pub mod signals;
pub mod sha;
pub mod shortcut;
pub mod spec;
pub mod state;
pub mod tray;
pub mod update;
mod util; // общие мелкие помощники (now_f и т.п.) — не публичный API
pub mod versions;
pub mod window;
// Win32 FFI (реестр/память/процессы/диск) — только Windows-цель (партия W2)
#[cfg(windows)]
pub mod win;