//! Basalt Manager — локальная панель сервера Basalt (Rust-ядро).
//!
//! Партия 1: HTTP-ядро (страницы, `/api/state`, `/api/key`, короткие маршруты).
//! Партия 3: жизненный цикл движка. Партия 4: загрузчик моделей и проверка
//! актуальности паков. Партия 5: обновления движка и панели. Партия 6:
//! конфиги клиентов и ярлык. Партия 7: установка/удаление копии. Партия 8:
//! значок в трее (SNI через zbus). Все маршруты API перенесены. Партия W9:
//! нативное окно (Linux: GTK3+WebKit2GTK через dlopen, Windows: WebView2) —
//! see window.rs.
//!
//! Порядок действий `main` повторяет Python-версию: язык → режимы
//! установки/удаления → маркер второго экземпляра → привязка путей и создание
//! каталога состояния → привязка порта → маркер → браузер → цикл соединений.

// GUI-подсистема (Python: PyInstaller `--noconsole`): панель — оконное
// приложение, своего консоли не имеет, и при запуске НЕ открывается окно
// терминала. Консольные дочерние процессы (nvidia-smi, typeperf, powershell,
// taskkill, cmd, uv) без CREATE_NO_WINDOW Windows открывает в новом видимом
// окне — см. `proc::cmd` (Python: `_no_console`).
#![cfg_attr(windows, windows_subsystem = "windows")]

mod assets;
mod clients;
mod community;
mod config;
mod dl;
mod fmt;
mod fork;
mod http;
mod hw;
mod install;
mod manager;
mod models;
mod paths;
mod payload;
mod proc;
mod server;
mod settings;
mod sha;
mod shortcut;
mod state;
mod tray;
mod update;
mod versions;
mod window;
// Win32 FFI (реестр/память/процессы/диск) — только Windows-цель (партия W2)
#[cfg(windows)]
mod win;

use serde_json::json;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const VERSION: &str = state::MANAGER_VERSION;

fn main() -> ! {
    std::process::exit(run());
}

struct Args {
    port: u16,
    no_browser: bool,
    no_tray: bool,
    lang: Option<String>,
    /// Режимы установки/удаления (партия 7: install.rs).
    install_mode: bool,
    uninstall_mode: bool,
    launch: bool,
    autostart: bool,
    /// --purge / --models: None — флага нет (Python: default=None у store_true)
    purge: Option<bool>,
    models: Option<bool>,
    bad: Option<String>,
}

fn usage() -> String {
    "\
usage: basalt-manager [-h] [--port PORT] [--no-browser] [--no-tray] [--install]
                 [--uninstall] [--launch] [--purge] [--models] [--autostart]
                 [--lang {ru,en,es,it,ko,tr,zh}]

Basalt Manager — локальная панель сервера Basalt (Linux и Windows,
работает из одного файла.)

опции:
  -h, --help            этот текст
  --port PORT           порт веб-панели менеджера (по умолчанию 8090)
  --no-browser          не открывать браузер автоматически
  --no-tray             не показывать значок в системном трее
  --lang {ru,en,es,it,ko,tr,zh}
                        язык интерфейса панели
  --install             установить user-локальную копию менеджера в ~/.local (без root)
  --uninstall           удалить установленную копию (движок и модели сохраняются)
  --launch              с --install: сразу запустить панель после установки
  --purge               с --uninstall: удалить также настройки и логи
                        (без флага Windows спросит диалогом)
  --models              с --uninstall: удалить папку с моделями
  --autostart           с --install: добавить запуск при входе (трей, без браузера)"
        .to_string()
}

/// Ошибка аргументов как у argparse: сообщение и справка, код возврата 2
/// (Python: ap.error).
fn arg_error(msg: &str) -> i32 {
    eprintln!("{}: ошибка: {msg}\n", "basalt-manager");
    eprintln!("{}", usage());
    2
}

fn parse_args() -> Args {
    let mut a = Args {
        port: 8090,
        no_browser: false,
        no_tray: false,
        lang: None,
        install_mode: false,
        uninstall_mode: false,
        launch: false,
        autostart: false,
        purge: None,
        models: None,
        bad: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = || match it.next() {
            Some(v) => Some(v),
            None => {
                a.bad = a.bad.take().or(Some(format!("{arg} требует значение")));
                None
            }
        };
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{}", usage());
                std::process::exit(0);
            }
            "--port" => match value() {
                Some(v) => {
                    a.port = match v.trim().parse::<u16>() {
                        Ok(p) => p,
                        Err(_) => {
                            eprintln!("аргумент --port: нужно целое число, получено {v:?}");
                            std::process::exit(2);
                        }
                    }
                }
                None => break,
            },
            "--lang" => match value() {
                Some(v) => {
                    if !settings::is_lang(&v) {
                        eprintln!("аргумент --lang: неизвестный язык {v:?}");
                        std::process::exit(2);
                    }
                    a.lang = Some(v)
                }
                None => break,
            },
            "--no-browser" => a.no_browser = true,
            "--no-tray" => a.no_tray = true,
            "--install" => a.install_mode = true,
            "--uninstall" => a.uninstall_mode = true,
            "--launch" => a.launch = true,
            "--autostart" => a.autostart = true,
            "--purge" => a.purge = Some(true),
            "--models" => a.models = Some(true),
            other => {
                a.bad = a.bad.take().or(Some(format!("неизвестный аргумент: {other}")));
            }
        }
    }
    a
}

fn run() -> i32 {
    // DPI-aware до создания любых окон (трей/окно): иначе Windows растягивает
    // bitmap на масштабируемых экранах — интерфейс мыльный
    #[cfg(windows)]
    unsafe {
        SetProcessDPIAware();
    }
    let args = parse_args();
    if let Some(err) = &args.bad {
        return arg_error(err);
    }

    let root = paths::state_dir();
    let settings_file = root.join("settings.json");

    // язык из установщика: фиксируем на этот запуск и сохраняем — следующие
    // запуски без --lang откроются на нём же
    if let Some(lang) = &args.lang {
        settings::save(&settings_file, &[("ui_lang", json!(lang))]);
    }
    let lang_override = args.lang.clone();

    // Установка/удаление — режимы, несовместимые с запуском панели
    // (Python: ap.error — тот же код возврата 2).
    if args.launch && !args.install_mode {
        return arg_error("--launch работает только с --install");
    }
    if args.purge.is_some() && !args.uninstall_mode {
        return arg_error("--purge работает только с --uninstall");
    }
    if args.models.is_some() && !args.uninstall_mode {
        return arg_error("--models работает только с --uninstall");
    }
    if args.install_mode || args.uninstall_mode {
        if args.install_mode && args.uninstall_mode {
            return arg_error("--install и --uninstall вместе несовместимы");
        }
        if args.install_mode {
            // Python при OSError печатает traceback; мы — одну строку и код 1.
            // Отчёт печатается внутри install_manager (emit=true), как print
            // в Python — в том числе до замены процесса при --launch
            return match install::install_manager(
                args.launch,
                args.autostart,
                args.no_browser,
                args.port,
                true,
            ) {
                Err(e) => {
                    eprintln!("Не удалось установить: {e}");
                    1
                }
                Ok((rc, _report)) => rc,
            };
        }
        let (rc, report) =
            install::uninstall_manager(args.purge, args.models, args.lang.as_deref());
        print!("{report}");
        return rc;
    }

    // Защита от двух экземпляров. Windows: именованный мьютекс ядра ловит
    // повторный запуск ещё до маркера и медленных HTTP-проверок — второй
    // процесс сразу просит работающий экземпляр показать окно и выходит.
    // Дополнительно маркер manager.json: живость проверяется по порту (сначала
    // быстрый /api/ping, затем /api/state — запасной путь для старых версий
    // без ping), а не по pid: маркер может устареть, а порт — всё ещё слушать
    // живой экземпляр.
    #[cfg(windows)]
    if !crate::win::acquire_single_instance(&root) {
        return activate_existing(&args, 0, None);
    }
    let marker = paths::read_json(&root.join("manager.json"));
    let legacy = marker.get("api").is_none(); // экземпляр без /api/ping
    if marker.get("app").and_then(|v| v.as_str()) == Some("basalt-manager2") {
        let old_port = marker.get("port").and_then(|v| v.as_i64()).unwrap_or(0) as u16;
        if old_port != 0 && manager_alive(old_port, legacy) {
            return activate_existing(&args, old_port, Some(&marker));
        }
    }

    // пути движка и моделей по settings.json + каталог состояния
    let p = paths::Paths::new(&settings::load(&settings_file));
    p.ensure();

    let addr = SocketAddr::new(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), args.port);
    let listener = match http::bind(addr) {
        Ok(l) => l,
        Err(_) => {
            // Порт занят. Если на нём менеджер (устаревший маркер, осиротевший
            // экземпляр) — открываем панель вместо краха; иначе он занят другой
            // программой.
            if manager_alive(args.port, true) {
                return activate_existing(&args, args.port, Some(&marker));
            }
            eprintln!("Не удаётся занять порт {} — он уже используется другой программой.", args.port);
            return 1;
        }
    };

    // Маркер пишется только после успешной привязки порта: неудачный запуск не
    // должен перезаписывать маркер живого экземпляра. api=2 — у экземпляра есть
    // быстрый /api/ping (см. manager_alive).
    let _ = std::fs::write(
        &p.manager_state,
        format!(
            "{}\n",
            json!({"app": "basalt-manager2", "api": 2, "port": args.port,
                   "pid": std::process::id()})
        ),
    );

    let app = Arc::new(state::App::new(lang_override));
    // фоновый поток снимков /api/state: кэш свежий с первой секунды, поэтому
    // опросы интерфейса отвечают мгновенно, а первый рендер после открытия
    // панели не ждёт nvidia-smi и проверок здоровья движка
    state::spawn_state_worker(Arc::clone(&app));
    let url = format!("http://127.0.0.1:{}", args.port);
    println!(
        "Basalt Manager {VERSION}: {url}   \
         (выход — Ctrl+C или закрытие окна; запущенный сервер остановится)"
    );

    // Автопроверка обновления движка при запуске — только если галочка
    // включена (settings.json, ключ auto_update_check); идёт в фоне и панель
    // не блокирует (кэш 6 часов: свежий кэш без сети).
    {
        let st = settings::load(&settings_file);
        let on = st
            .get("auto_update_check")
            .cloned()
            .unwrap_or(json!(true))
            .as_bool()
            .unwrap_or(true);
        if on {
            let app2 = Arc::clone(&app);
            let _ = thread::Builder::new()
                .name("upd-check".into())
                .spawn(move || update::startup_check(&app2));
        }
    }
    // То же для самой панели (раздел 9b2): своя галочка, свой кэш, свой поток —
    // обновление движка и обновление менеджера не должны ждать друг друга.
    {
        let st = settings::load(&settings_file);
        let on = st
            .get("manager_update_check")
            .cloned()
            .unwrap_or(json!(true))
            .as_bool()
            .unwrap_or(true);
        if on {
            let app2 = Arc::clone(&app);
            let _ = thread::Builder::new()
                .name("mupd-check".into())
                .spawn(move || manager::startup_check(&app2));
        }
    }
    // Прогрев кэша версий движка (6 часов, тот же приём, что две проверки
    // выше): первый клик по карточке «скачать любую версию» не ждёт GitHub.
    // Если кэш свежий — сетевого запроса нет вовсе.
    let _ = thread::Builder::new()
        .name("ver-warm".into())
        .spawn(versions::startup_warm);

    // Панель может открыться в собственном окне (Windows: WebView2, Linux:
    // GTK3 + WebKit2) — браузер не нужен. Окно обязано жить в главном потоке
    // (требование платформы), поэтому в нативном режиме HTTP-сервер уезжает
    // в фоновый поток, а main() блокируется в window::open до закрытия окна.
    // Если окно недоступно (нет библиотек/дисплея или --no-browser) —
    // прежнее поведение: браузер и цикл приёмов соединений в главном потоке.
    let native = window::enabled(args.no_browser);

    if !args.no_tray {
        if !native {
            // нативного окна не будет — трю можно стартовать сразу (Python:
            // _LINUX_WINDOW_READY.set()). В нативном режиме Linux-трей сам
            // ждёт загрузки окна максимум 10 с (ready_wait в tray::start).
            window::mark_ready();
        }
        // Значок в трее (SNI-протокол через zbus): best-effort — отказ
        // (нет сессионной шины) не фатален, панель работает в браузере
        // (Python: tray_start(url)).
        tray::start(url.clone(), p.clone());
    }

    let stop = &STOP;
    #[cfg(windows)]
    {
        // console-обработчику (уборка синхронная) нужны приложение и маркер
        let _ = CTRL_APP.set(Arc::clone(&app));
        let _ = CTRL_MARKER.set(p.manager_state.clone());
    }
    install_signals();

    // Нативное окно отработало свой цикл — выход штатный (код 0), даже если
    // сигнал пришёлся именно в окно (Python: обработчик лишь пишет «q» в
    // трубу, Gtk.main возвращается, main() возвращает 0 — в отличие от
    // браузера, где первый сигнал завершает процесс кодом 128+номер).
    let mut native_window = false;
    if native {
        // HTTP-сервер в фоновом потоке (Python: serve_forever в thread)
        let app2 = Arc::clone(&app);
        let _ = thread::Builder::new()
            .name("http".into())
            .spawn(move || http::serve(&listener, app2, stop));
        // «Выход» из трея нажали, пока окно ещё создавалось, — не открываем
        // (Python: проверка _TRAY_EXIT.is_set в _win_open)
        if !window::tray_exit_pressed() {
            if window::open(args.port, &p) {
                native_window = true;
            } else {
                // окна нет (дисплей пропал, старт упал) — браузер и как раньше
                window::mark_ready(); // окна не будет — трю можно сразу
                println!("Не удалось открыть нативное окно — панель в браузере");
                open_browser(&url);
                wait_native_fallback();
            }
        }
    } else {
        if !args.no_browser {
            let url = url.clone();
            let _ = thread::Builder::new().name("browser".into()).spawn(move || {
                thread::sleep(Duration::from_millis(600));
                open_browser(&url);
            });
        }
        http::serve(&listener, Arc::clone(&app), stop);
    }

    // штатный путь выхода и путь по сигналу — одна уборка (Python:
    // _exit_stop_server + _cleanup_marker в finally и в сигнальном обработчике):
    // останавливается ТОЛЬКО сервер, запущенный этим экземпляром, маркер
    // снимается, только если он всё ещё наш. По сигналу выходим по соглашению
    // 128+номер сигнала (как Python: os._exit(128 + signum)).
    let sig = STOP_SIG.load(Ordering::Relaxed);
    if native_window {
        server::exit_stop_server(&app);
        cleanup_marker(&p);
        return 0;
    }
    if sig != 0 {
        println!("\nBasalt Manager: выход (сигнал {sig}) — останавливаю сервер…");
    }
    server::exit_stop_server(&app);
    cleanup_marker(&p);
    if sig != 0 {
        return 128 + sig;
    }
    0
}

/// Нативное окно не открылось — панель живёт в браузере. Главный поток ждёт
/// «Выхода» из трея (Windows: Python-овский _WIN_FALLBACK_STOP) или сигнала
/// (Ctrl+C/kill — путь выхода как в браузерном режиме).
fn wait_native_fallback() {
    loop {
        if STOP.load(Ordering::Relaxed) {
            return;
        }
        #[cfg(windows)]
        if window::tray_exit_pressed() {
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// Убирает маркер `.manager/manager.json`, только если он всё ещё наш
/// (другой экземпляр мог перезаписать его за это время; Python: `_cleanup_marker`).
fn cleanup_marker(p: &paths::Paths) {
    let data = paths::read_json(&p.manager_state);
    let ours = data.get("app").and_then(|v| v.as_str()) == Some("basalt-manager2")
        && data.get("pid").and_then(|v| v.as_i64()).unwrap_or(0) == std::process::id() as i64;
    if ours {
        let _ = std::fs::remove_file(&p.manager_state);
    }
}

// ------------------------------------------------------------------  мелочи

/// Быстрый /api/ping нового менеджера: есть ли на порту живой экземпляр
/// (Python: `_ping_manager`). Старая версия (без /api/ping) отвечает 404 —
/// false.
fn ping_manager(port: u16) -> bool {
    proc::http_get(
        &format!("http://127.0.0.1:{port}/api/ping"),
        Duration::from_secs(1),
        None,
    )
    .and_then(|body| serde_json::from_str::<serde_json::Value>(&body).ok())
    .map(|v| v.get("app").and_then(|v| v.as_str()) == Some("basalt-manager2"))
    .unwrap_or(false)
}

/// Живёт ли на этом порту другой экземпляр менеджера (Python: `_manager_alive`).
///
/// Сначала — мгновенный /api/ping. Для старой версии (без ping, маркер без
/// поля api) — запасной /api/state: он собирает телеметрию и отвечает 2–5 с,
/// поэтому таймаут увеличен (иначе второй запуск решал, что менеджера нет).
fn manager_alive(port: u16, legacy: bool) -> bool {
    if ping_manager(port) {
        return true;
    }
    if !legacy {
        return false;
    }
    match proc::http_get(
        &format!("http://127.0.0.1:{port}/api/state"),
        Duration::from_secs(8),
        None,
    ) {
        // Python: статус 200, читается до 1 МиБ; в ответе есть поле "error" —
        // экземпляр не жив; разбор не удался — считаем живым
        Some(body) => match serde_json::from_str::<serde_json::Value>(&body) {
            Ok(v) => v.get("error").is_none(),
            Err(_) => true,
        },
        None => false,
    }
}

/// Порт и маркер уже работающего экземпляра. Ждёт появления маркера: при
/// одновременном старте двух запусков первый успевает записать его только
/// после привязки порта, а мьютекс второй получает уже сразу
/// (Python: `_wait_running_manager`).
fn wait_running_manager(wait_s: f64) -> Option<(u16, serde_json::Value)> {
    let deadline = std::time::Instant::now() + Duration::from_secs_f64(wait_s);
    loop {
        let data = paths::read_json(&paths::state_dir().join("manager.json"));
        if data.get("app").and_then(|v| v.as_str()) == Some("basalt-manager2") {
            let port = data.get("port").and_then(|v| v.as_i64()).unwrap_or(0) as u16;
            if port != 0 && manager_alive(port, data.get("api").is_none()) {
                return Some((port, data));
            }
        }
        if std::time::Instant::now() >= deadline {
            return None;
        }
        thread::sleep(Duration::from_millis(150));
    }
}

/// Повторный запуск: не поднимать второй экземпляр, а попросить уже
/// работающий показать свою панель (в нативном окне, иначе в браузере).
/// port=0 — дождаться маркера работающего экземпляра (Python:
/// `_activate_existing`).
fn activate_existing(args: &Args, port: u16, data: Option<&serde_json::Value>) -> i32 {
    let (port, data) = if port == 0 {
        match wait_running_manager(12.0) {
            Some((p, d)) => (p, Some(d)),
            None => (0, None),
        }
    } else {
        (port, data.cloned())
    };
    if port == 0 {
        println!("Basalt Manager уже запущен в другом экземпляре");
        return 0;
    }
    let url = format!("http://127.0.0.1:{port}");
    if port != args.port {
        println!("Basalt Manager уже запущен на порту {port}: откройте {url}");
        return 1;
    }
    // Экземпляр уже работает на запрошенном порту (типично: юзер нажал ярлык
    // повторно). Второй экземпляр не поднимаем — просим работающий показать
    // панель: в нативном окне, а если он этого не умеет (старая версия) —
    // открываем браузер.
    println!("Basalt Manager уже запущен: {url}");
    if !args.no_browser {
        #[cfg(windows)]
        {
            let pid = data
                .as_ref()
                .and_then(|d| d.get("pid"))
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            crate::win::allow_set_foreground(pid);
        }
        #[cfg(unix)]
        let _ = data;
        if !show_running_window(port) {
            open_browser(&url);
        }
    }
    0
}

/// Просит уже запущенный экземпляр показать панель в своём окне.
fn show_running_window(port: u16) -> bool {
    proc::http_post_json(
        &format!("http://127.0.0.1:{port}/api/show-window"),
        "{}",
        Duration::from_millis(3000),
    )
    .and_then(|body| serde_json::from_str::<serde_json::Value>(&body).ok())
    .and_then(|v| v.get("ok").and_then(|v| v.as_bool()))
    .unwrap_or(false)
}

/// Аналог `webbrowser.open`: отказ не считается ошибкой запуска. Возвращает,
/// удалось ли найти инструмент (для ответа `/api/open-interface`).
#[cfg(unix)]
pub fn open_browser(url: &str) -> bool {
    for tool in ["xdg-open", "gio"] {
        let args: &[&str] = if tool == "gio" { &["open", url] } else { &[url] };
        if std::process::Command::new(tool)
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .is_ok()
        {
            return true;
        }
    }
    eprintln!("Не удалось открыть браузер автоматически — откройте {url} вручную");
    false
}

/// Windows: `webbrowser.open` — системный запуск URL (браузер по умолчанию),
/// это ShellExecuteW с действием «open» (FFI — в win::shell_execute).
#[cfg(windows)]
pub fn open_browser(url: &str) -> bool {
    // SW_SHOWNORMAL = 1; код возврата > 32 — успех (как у Python: результат
    // ShellExecute игнорируется, но отказ браузера здесь не ошибка запуска)
    if crate::win::shell_execute("open", url, "", None, 1) > 32 {
        true
    } else {
        eprintln!("Не удалось открыть браузер автоматически — откройте {url} вручную");
        false
    }
}

static STOP: AtomicBool = AtomicBool::new(false);
/// Номер сигнала, которым остановили панель (0 — штатный путь): код выхода
/// 128+номер, как у Python.
static STOP_SIG: AtomicI32 = AtomicI32::new(0);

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
fn install_signals() {
    unsafe {
        signal(SIGNAL_INT, Some(on_signal));
        signal(SIGNAL_TERM, Some(on_signal));
        signal(SIGNAL_HUP, Some(on_signal));
    }
}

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

// ------------------------------------------------------------------  Windows

/// Консольные события: Python вешает SetConsoleCtrlHandler (`_win_console_handler`)
/// и обработчики сигналов SIGINT/SIGBREAK; уборка в обоих случаях одна —
/// `_exit_stop_server` + `_cleanup_marker`.
#[cfg(windows)]
static CTRL_APP: std::sync::OnceLock<Arc<state::App>> = std::sync::OnceLock::new();
#[cfg(windows)]
static CTRL_MARKER: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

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
fn install_signals() {
    // TRUE — обрабатываем сами (цепочка обработчиков не передаётся дальше)
    unsafe {
        SetConsoleCtrlHandler(Some(on_console_ctrl), 1);
    }
}

#[cfg(windows)]
unsafe extern "system" {
    // SetConsoleCtrlHandler — kernel32 (линкуется std); ShellExecuteW
    // переехал в win.rs (единое место Win32 FFI)
    fn SetConsoleCtrlHandler(handler: Option<extern "system" fn(u32) -> i32>, add: i32) -> i32;
    // user32 (Vista+): DPI-aware процесса. Без него на масштабируемых
    // экранах Windows растягивает bitmap окна — интерфейс «мыльный».
    fn SetProcessDPIAware() -> i32;
}

/// «Выход» из трея.
///
/// Linux: тот же путь выхода, что и SIGTERM (Python: `os.kill(os.getpid(),
/// signal.SIGTERM)` → обработчик сигнала → штатная уборка, код 128+15).
/// Windows (браузерный режим): Python — PostQuitMessage → shutdown HTTP →
/// штатный finally с кодом 0 (не 143!): гасим цикл приёмов флагом.
#[cfg(unix)]
pub fn tray_quit() {
    unsafe {
        raise(SIGNAL_TERM);
    }
}

#[cfg(windows)]
pub fn tray_quit() {
    STOP.store(true, Ordering::Relaxed);
}
