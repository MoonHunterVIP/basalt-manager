//! Нативное окно (W9): панель в собственном окне вместо браузера.
//!
//! Python имеет нативное окно на обеих ОС (секция 6c Linux: gi + GTK3 +
//! WebKit2GTK; секция 6d Windows: pywebview + WebView2). Rust-варианты:
//!
//! * Linux — GTK3 + WebKit2GTK через dlopen: devel-пакетов gtk-rs в системе
//!   нет (и sudo тоже — раздел 16 аудита), поэтому библиотеки грузятся во
//!   время выполнения по именам (libglib-2.0.so.0, libgobject-2.0.so.0,
//!   libgtk-3.so.0 и один из libwebkit2gtk-4.1/4.0, libwebkitgtk-6.0), а
//!   функции разрешаются dlsym. Нет стека или дисплея — честный фолбэк в
//!   браузер (Python: `_linux_open` возвращает False).
//! * Windows — WebView2 (крейт webview2-com, чистые Rust-биндинги, gnu-цель
//!   поддерживается) в своём окне Win32 (как трей): окно-хост + контроллер +
//!   цикл сообщений. На gnu-цели ссылки динамические — WebView2Loader.dll
//!   кладётся рядом с exe (сборочные скрипты; требование Microsoft:
//!   learn.microsoft.com/edge/webview2/concepts/distribution).
//!
//! Окно обязано жить в главном потоке (требование платформы), поэтому в
//! нативном режиме HTTP-сервер уезжает в фоновый поток, а main() блокируется
//! в `open` до закрытия окна. Команды из других потоков (трей: «Открыть
//! панель» / «Выход», `/api/show-window`) идут через трубу (Linux: GTK не
//! thread-safe, всё с виджетами — только в колбэках главного потока) или
//! PostMessage (Windows).
//!
//! Закрытие окна: режим «tray» (по умолчанию, ключ window_close в
//! settings.json) прячет окно — закрытие отменяется, программа продолжает
//! работать; режим «quit» закрывает (цикл завершится). «Выход» из трея и
//! сигналы закрывают окно напрямую, минуя delete-event.

use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(unix)]
use std::time::{Duration, Instant};

/// Окно загружено (или нативного окна не будет) — трю можно стартовать
/// (Python: `_LINUX_WINDOW_READY`; поток трея ждёт максимум 10 с).
static READY: AtomicBool = AtomicBool::new(false);
/// Панель работает в нативном окне (Python: `_LINUX_NATIVE`/`_WIN_NATIVE`).
static NATIVE: AtomicBool = AtomicBool::new(false);
/// «Выход» из трея нажат (Python: `_TRAY_EXIT` — Windows: окно не открывать).
static TRAY_EXIT: AtomicBool = AtomicBool::new(false);

/// Окно готово (страница загружена либо нативного окна нет).
pub fn mark_ready() {
    READY.store(true, Ordering::SeqCst);
}

/// Ждёт готовности окна максимум `max` (Python: `Event.wait(10)`); по
/// истечении таймаута возвращает false — трей стартует всё равно
/// (best-effort). Гейт нужен только Linux-трею (гонка gi/D-Bus с инициали-
/// зацией WebKit); Windows-трей стартует сразу.
#[cfg(unix)]
pub fn ready_wait(max: Duration) -> bool {
    let deadline = Instant::now() + max;
    loop {
        if READY.load(Ordering::SeqCst) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Панель работает в нативном окне (Python: `_WIN_NATIVE or _LINUX_NATIVE`).
pub fn native() -> bool {
    NATIVE.load(Ordering::SeqCst)
}

/// «Выход» из трея нажат (Python: `_TRAY_EXIT.set()` — флаг ставит только
/// Windows-трей; Linux-трей при выходе шлёт команду прямо в трубу).
#[cfg(windows)]
pub(crate) fn set_tray_exit() {
    TRAY_EXIT.store(true, Ordering::SeqCst);
}

pub fn tray_exit_pressed() -> bool {
    TRAY_EXIT.load(Ordering::SeqCst)
}

/// Платформа поддерживает нативное окно — снимок `state().window.win`
/// (Python: `"win": IS_WIN or bool(_linux_window_stack())`; на Windows
/// всегда true, на Linux — есть ли стек GTK3+WebKit).
pub fn available() -> bool {
    #[cfg(windows)]
    {
        true
    }
    #[cfg(unix)]
    {
        linux_stack().is_some()
    }
}

/// Можно ли открывать нативное окно этим запуском (браузерный режим
/// `--no-browser` выключает окно — Python: `native = ... and not
/// args.no_browser`).
pub fn enabled(no_browser: bool) -> bool {
    if no_browser {
        return false;
    }
    #[cfg(windows)]
    {
        webview2_ok()
    }
    #[cfg(unix)]
    {
        linux_stack().is_some()
    }
}

/// Режим закрытия окна из settings.json (Python: `_window_close_mode`).
/// При любой неудаче — «tray». Общий для GTK (unix) и нативного окна (windows).
fn close_mode_at(path: impl AsRef<std::path::Path>) -> &'static str {
    match std::fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(v) => crate::state::window_close_mode(&v),
            Err(_) => "tray",
        },
        Err(_) => "tray",
    }
}

// ------------------------------------------------------------------ Linux

#[cfg(unix)]
mod gtk {
    //! GTK3 + WebKit2GTK через dlopen/dlsym. Все колбэки — обычные
    //! `extern "C"` функции без захвата (состояние — в статиках модуля);
    //! GTK не thread-safe, колбэки выполняются только в потоке цикла.

    use std::ffi::{c_int, c_void};
    use std::net::{TcpStream, ToSocketAddrs};
    use std::path::Path;
    use std::sync::atomic::{AtomicI32, AtomicIsize, AtomicU32, Ordering};
    use std::sync::OnceLock;
    use std::time::Duration;

    const RTLD_LAZY: c_int = 0x1;
    const RTLD_GLOBAL: c_int = 0x100;
    /// O_NONBLOCK для pipe2 (Linux: 0x800 на всех архитектурах).
    const O_NONBLOCK: c_int = 0x800;
    /// G_IO_IN — канал читаем.
    const G_IO_IN: u32 = 1;
    /// WebKitLoadEvent.FINISHED (WebKit2 4.1: STARTED=0, REDIRECTED=1,
    /// COMMITTED=2, FINISHED=3 — проверено типебом системы).
    const WEBKIT_LOAD_FINISHED: c_int = 3;
    /// GTK_WINDOW_TOPLEVEL.
    const GTK_WINDOW_TOPLEVEL: u32 = 0;
    /// «Источника нет» (идентификаторы GLib — положительные).
    const NO_SRC: u32 = u32::MAX;
    /// «Файла нет».
    const NO_FD: c_int = -1;

    /// Библиотеки, которые нужно загрузить (порядок WebKit — как в Python:
    /// 4.1 → 4.0 → WebKit 6.0).
    const GLIB: &str = "libglib-2.0.so.0";
    const GOBJECT: &str = "libgobject-2.0.so.0";
    const GTK3: &str = "libgtk-3.so.0";
    const WEBKIT_SONAMES: [&str; 3] =
        ["libwebkit2gtk-4.1.so.0", "libwebkit2gtk-4.0.so.0", "libwebkitgtk-6.0.so.4"];

    // ------------------------------------------------------- extern-объявления

    extern "C" {
        fn dlopen(name: *const u8, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const u8) -> *mut c_void;
        fn pipe2(fds: *mut c_int, flags: c_int) -> c_int;
        fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
        fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
        fn close(fd: c_int) -> c_int;
        fn getuid() -> u32;
    }

    /// Сигнатуры колбэков GLib/GTK.
    type IoFn = unsafe extern "C" fn(*mut c_void, c_int, *mut c_void) -> c_int;
    type SigFn = unsafe extern "C" fn(*mut c_void) -> c_int;
    /// GCallback — указатель на функцию без типизированной сигнатуры
    /// (реальная сигнатура — у сигнала; передаём через transmute).
    type GCallback = extern "C" fn();

    /// Разрешённые функции (после успешного dlsym — все не null).
    pub struct Libs {
        // glib
        set_prgname: extern "C" fn(*const u8),
        set_application_name: extern "C" fn(*const u8),
        io_channel_unix_new: extern "C" fn(c_int) -> *mut c_void,
        io_add_watch: extern "C" fn(*mut c_void, u32, IoFn, *mut c_void) -> u32,
        source_remove: extern "C" fn(u32) -> c_int,
        unix_signal_add: extern "C" fn(c_int, SigFn, *mut c_void) -> u32,
        // gobject
        signal_connect_data:
            extern "C" fn(*mut c_void, *const u8, GCallback, *mut c_void, *mut c_void, u32) -> u32,
        // gtk
        gtk_init: extern "C" fn(*mut c_int, *mut *mut *mut u8),
        window_new: extern "C" fn(u32) -> *mut c_void,
        window_set_title: extern "C" fn(*mut c_void, *const u8),
        window_set_default_size: extern "C" fn(*mut c_void, c_int, c_int),
        container_add: extern "C" fn(*mut c_void, *mut c_void),
        widget_show_all: extern "C" fn(*mut c_void),
        widget_hide: extern "C" fn(*mut c_void),
        widget_destroy: extern "C" fn(*mut c_void),
        window_present: extern "C" fn(*mut c_void),
        main: extern "C" fn(),
        main_quit: extern "C" fn(),
        window_set_icon_from_file: extern "C" fn(*mut c_void, *const u8, *mut c_void) -> c_int,
        // webkit
        web_view_new: extern "C" fn() -> *mut c_void,
        web_view_load_uri: extern "C" fn(*mut c_void, *const u8),
        web_view_set_background_color: extern "C" fn(*mut c_void, *const [f64; 4]),
    }

    /// Якоря для колбэков (GTK не thread-safe — все обращения из потока
    /// цикла). Труба: обе стороны неблокирующие (как у Python). Указатели —
    /// в AtomicIsize (размер указателя, не int!).
    static WIN: AtomicIsize = AtomicIsize::new(0);
    static PIPE_RD: AtomicI32 = AtomicI32::new(NO_FD);
    static PIPE_WR: AtomicI32 = AtomicI32::new(NO_FD);
    /// Путь к settings.json (NUL-строка) для режима закрытия в delete-event.
    static SETTINGS: AtomicIsize = AtomicIsize::new(0);
    static LIBS: OnceLock<&'static Libs> = OnceLock::new();
    /// Идентификаторы источников цикла (снятие при выходе — как у Python).
    static PIPE_SRC: AtomicU32 = AtomicU32::new(NO_SRC);
    static SIG_SRCS: [AtomicU32; 3] = [
        AtomicU32::new(NO_SRC),
        AtomicU32::new(NO_SRC),
        AtomicU32::new(NO_SRC),
    ];

    fn cstr(s: &str) -> Vec<u8> {
        let mut v = s.as_bytes().to_vec();
        v.push(0);
        v
    }

    fn dlopen_ok(name: &str) -> bool {
        let n = cstr(name);
        let h = unsafe { dlopen(n.as_ptr() as *const u8, RTLD_LAZY | RTLD_GLOBAL) };
        !h.is_null()
    }

    /// Есть ли в системе стек для нативного окна: glib/gobject/gtk3 + один
    /// из WebKit. Проверка кэшируется (state() зовёт её на каждом опросе).
    /// Python проверяет типебы gi — мы проверяем .so (наш путь — dlsym,
    /// типебы не нужны): если .so нет, окна всё равно не будет.
    pub(crate) fn stack() -> Option<String> {
        static STACK: OnceLock<Option<String>> = OnceLock::new();
        STACK
            .get_or_init(|| {
                for lib in [GLIB, GOBJECT, GTK3] {
                    if !dlopen_ok(lib) {
                        return None;
                    }
                }
                WEBKIT_SONAMES
                    .iter()
                    .find(|s| dlopen_ok(s))
                    .map(|s| s.to_string())
            })
            .clone()
    }

    /// Разрешить все символы; None — чего-то нет (уходим в браузер).
    fn resolve(webkit_soname: &str) -> Option<Libs> {
        let mut handles: Vec<*mut c_void> = Vec::new();
        for name in [GLIB, GOBJECT, GTK3, webkit_soname] {
            let n = cstr(name);
            let h = unsafe { dlopen(n.as_ptr() as *const u8, RTLD_LAZY | RTLD_GLOBAL) };
            if h.is_null() {
                return None;
            }
            handles.push(h);
        }
        macro_rules! sym {
            ($h:expr, $name:expr) => {{
                let n = cstr($name);
                // вызов dlsym — под внешним unsafe блока transmute
                let p = dlsym($h, n.as_ptr() as *const u8);
                if p.is_null() {
                    return None;
                }
                p
            }};
        }
        // индексы хэндлов: 0 — glib, 1 — gobject, 2 — gtk, 3 — webkit
        Some(Libs {
            set_prgname: unsafe { std::mem::transmute(sym!(handles[0], "g_set_prgname")) },
            set_application_name:
                unsafe { std::mem::transmute(sym!(handles[0], "g_set_application_name")) },
            io_channel_unix_new:
                unsafe { std::mem::transmute(sym!(handles[0], "g_io_channel_unix_new")) },
            io_add_watch: unsafe { std::mem::transmute(sym!(handles[0], "g_io_add_watch")) },
            source_remove: unsafe { std::mem::transmute(sym!(handles[0], "g_source_remove")) },
            unix_signal_add: unsafe { std::mem::transmute(sym!(handles[0], "g_unix_signal_add")) },
            signal_connect_data:
                unsafe { std::mem::transmute(sym!(handles[1], "g_signal_connect_data")) },
            gtk_init: unsafe { std::mem::transmute(sym!(handles[2], "gtk_init")) },
            window_new: unsafe { std::mem::transmute(sym!(handles[2], "gtk_window_new")) },
            window_set_title:
                unsafe { std::mem::transmute(sym!(handles[2], "gtk_window_set_title")) },
            window_set_default_size: unsafe {
                std::mem::transmute(sym!(handles[2], "gtk_window_set_default_size"))
            },
            container_add: unsafe { std::mem::transmute(sym!(handles[2], "gtk_container_add")) },
            widget_show_all: unsafe { std::mem::transmute(sym!(handles[2], "gtk_widget_show_all")) },
            widget_hide: unsafe { std::mem::transmute(sym!(handles[2], "gtk_widget_hide")) },
            widget_destroy: unsafe { std::mem::transmute(sym!(handles[2], "gtk_widget_destroy")) },
            window_present:
                unsafe { std::mem::transmute(sym!(handles[2], "gtk_window_present")) },
            main: unsafe { std::mem::transmute(sym!(handles[2], "gtk_main")) },
            main_quit: unsafe { std::mem::transmute(sym!(handles[2], "gtk_main_quit")) },
            window_set_icon_from_file: unsafe {
                std::mem::transmute(sym!(handles[2], "gtk_window_set_icon_from_file"))
            },
            web_view_new: unsafe { std::mem::transmute(sym!(handles[3], "webkit_web_view_new")) },
            web_view_load_uri:
                unsafe { std::mem::transmute(sym!(handles[3], "webkit_web_view_load_uri")) },
            web_view_set_background_color: unsafe {
                std::mem::transmute(sym!(handles[3], "webkit_web_view_set_background_color"))
            },
        })
    }

    /// Есть ли дисплей (X11 или Wayland) для окна (Python:
    /// `_linux_display_ok`): при недоступном дисплее gtk_init не бросает
    /// исключение, а аварийно завершает процесс (g_error) — лучше заранее
    /// уйти в браузер.
    pub(crate) fn display_ok() -> bool {
        if let Ok(wld) = std::env::var("WAYLAND_DISPLAY") {
            let wld = wld.trim();
            if !wld.is_empty() {
                let rd = std::env::var("XDG_RUNTIME_DIR")
                    .unwrap_or_else(|_| format!("/run/user/{}", unsafe { getuid() }));
                return Path::new(&rd).join(wld).exists();
            }
        }
        let d = std::env::var("DISPLAY").unwrap_or_default();
        let d = d.trim();
        if d.is_empty() {
            // DISPLAY не задан вовсе — дефолт GDK «:0»; задан, но пуст —
            // GDK возьмёт пустое имя и gtk_init аварийно завершится
            // (g_error) — лучше заранее уйти в браузер
            if std::env::var("DISPLAY").is_err() {
                return Path::new("/tmp/.X11-unix/X0").exists();
            }
            return false;
        }
        if let Some(num) = d.strip_prefix(':') {
            // ":0", ":0.0", ":1"
            let num = num.split('.').next().unwrap_or("");
            return match num.parse::<u32>() {
                Ok(n) => Path::new(&format!("/tmp/.X11-unix/X{n}")).exists(),
                Err(_) => false, // нестандартный вид — не рискуем
            };
        }
        // форма host:port
        match d.rsplit_once(':') {
            Some((host, port)) => {
                let host = if host.is_empty() { "127.0.0.1" } else { host };
                port.parse::<u16>()
                    .ok()
                    .and_then(|p| {
                        TcpStream::connect_timeout(
                            &(host, p).to_socket_addrs().ok()?.next()?,
                            Duration::from_secs(1),
                        )
                        .ok()
                    })
                    .is_some()
            }
            None => false,
        }
    }

    // ------------------------------------------------------------- колбэки

    /// load-changed: WebKit прогрет (страница загружена) — трю можно
    /// стартовать (Python: `_on_load_changed`).
    unsafe extern "C" fn on_load_changed(_view: *mut c_void, event: c_int, _data: *mut c_void) {
        if event == WEBKIT_LOAD_FINISHED {
            super::READY.store(true, Ordering::SeqCst);
        }
    }

    /// Закрытие окна менеджером окон (крестик, Alt+F4). Режим «tray»
    /// (по умолчанию) прячет окно — закрытие отменено; режим «quit»
    /// закрывает (destroy завершит цикл GTK) (Python: `_linux_on_delete`).
    unsafe extern "C" fn on_delete(
        _win: *mut c_void,
        _event: *mut c_void,
        data: *mut c_void,
    ) -> c_int {
        if close_mode(data) == "quit" {
            return 0; // закрываем: destroy завершит цикл
        }
        if let Some(libs) = LIBS.get() {
            let win = WIN.load(Ordering::SeqCst);
            if win != 0 {
                (libs.widget_hide)(win as *mut c_void);
                return 1; // окно спрятано, программа жива
            }
        }
        0 // спрятать не удалось — просто закрываем
    }

    /// Окно уничтожено — завершаем цикл GTK (Python: destroy → main_quit).
    unsafe extern "C" fn on_destroy(_win: *mut c_void, _data: *mut c_void) {
        if let Some(libs) = LIBS.get() {
            (libs.main_quit)();
        }
    }

    /// Команды из других потоков через трубу: «s» — показать (если спрятано
    /// в трей), «q» — выйти (закрыть окно; destroy → main_quit) (Python:
    /// `on_pipe`).
    unsafe extern "C" fn on_pipe(_chan: *mut c_void, _cond: c_int, _data: *mut c_void) -> c_int {
        let rd = PIPE_RD.load(Ordering::SeqCst);
        let mut buf = [0u8; 64];
        loop {
            let n = read(rd, buf.as_mut_ptr() as *mut c_void, buf.len());
            if n <= 0 {
                break; // EAGAIN (неблокирующий конец) или закрытие
            }
            for &ch in &buf[..n as usize] {
                let win = WIN.load(Ordering::SeqCst);
                if win == 0 {
                    continue;
                }
                let Some(libs) = LIBS.get() else { break };
                match ch {
                    b'q' => (libs.widget_destroy)(win as *mut c_void),
                    b's' => (libs.window_present)(win as *mut c_void),
                    _ => {}
                }
            }
        }
        1 // источник continuing
    }

    /// Сигнал при работающем цикле GTK (Ctrl+C, kill, SIGHUP): лишь пишем
    /// команду выхода в трубу — окно закроется в колбэке главного потока
    /// (Python: `_linux_signal_handler`). Источник снимаем после первого
    /// сигнала (возврат 0): процесс уже завершается.
    unsafe extern "C" fn on_signal(_data: *mut c_void) -> c_int {
        let wr = PIPE_WR.load(Ordering::SeqCst);
        if wr != NO_FD {
            let cmd = [b'q'];
            write(wr, cmd.as_ptr() as *const c_void, cmd.len());
        }
        0
    }

    /// Режим закрытия окна из settings.json (Python: `_window_close_mode`).
    /// data — NUL-строка пути к settings.json; при любой неудаче — «tray».
    /// Внутренний помощник (не FFI-колбэк).
    unsafe fn close_mode(data: *mut c_void) -> &'static str {
        let p = data as *const u8;
        if p.is_null() {
            return "tray";
        }
        let mut len = 0usize;
        while *p.add(len) != 0 {
            len += 1;
        }
        let bytes = std::slice::from_raw_parts(p, len);
        let path = std::str::from_utf8(bytes).unwrap_or("");
        super::close_mode_at(path)
    }

    // ------------------------------------------------------------- открытие

    /// Логотип в таскбаре окна (best-effort: не вышло — у окна не будет
    /// значка). GTK грузит файл сразу, временный файл убираем тут же
    /// (Python: `_linux_set_window_icon`, PNG 256 из того же рендера).
    unsafe fn set_window_icon(libs: &Libs, win: *mut c_void) {
        let p = std::env::temp_dir()
            .join(format!("basalt-manager-icon-{}.png", std::process::id()));
        match std::fs::write(&p, crate::tray::build_png(256, &crate::tray::render_icon(256))) {
            Ok(()) => {
                let path = cstr(&p.to_string_lossy());
                (libs.window_set_icon_from_file)(win, path.as_ptr(), std::ptr::null_mut());
                let _ = std::fs::remove_file(&p);
            }
            Err(_) => {}
        }
    }

    /// Снять источники цикла и закрыть трубу. remove_sources — только на
    /// пути неудачного старта (до цикла): после gtk_main источники уже
    /// сняты сами (сигнальный — возвратом 0), повторное снятие шумит
    /// GLib-CRITICAL (Python: source_remove в try/except).
    unsafe fn cleanup(remove_sources: bool) {
        if remove_sources {
            if let Some(libs) = LIBS.get() {
                let src = PIPE_SRC.swap(NO_SRC, Ordering::SeqCst);
                if src != NO_SRC {
                    (libs.source_remove)(src);
                }
                for s in SIG_SRCS.iter() {
                    let v = s.swap(NO_SRC, Ordering::SeqCst);
                    if v != NO_SRC {
                        (libs.source_remove)(v);
                    }
                }
            }
        }
        for slot in [&PIPE_RD, &PIPE_WR] {
            let fd = slot.swap(NO_FD, Ordering::SeqCst);
            if fd != NO_FD {
                close(fd);
            }
        }
    }

    /// Открыть панель в нативном окне (GTK3 + WebKit2) по
    /// `http://127.0.0.1:<port>`. Вызывать из главного потока; блокирует в
    /// цикле GTK до закрытия окна. Возвращает false, если окно создать не
    /// удалось — вызывающий откроет браузер вместо него.
    pub fn open(port: u16, settings_path: &Path) -> bool {
        let Some(webkit) = stack() else {
            return false; // стека нет — браузер (Python: _linux_window_stack)
        };
        if !display_ok() {
            return false; // дисплей пропал — браузер
        }
        let Some(libs) = resolve(&webkit) else {
            return false; // символы не разрешлись — браузер
        };
        // Libs живёт вечно (одна open на процесс): колбэки читают через LIBS.
        let libs: &'static Libs = Box::leak(Box::new(libs));
        if LIBS.set(libs).is_err() {
            return false;
        }
        let libs = LIBS.get().unwrap();

        // WM_CLASS окна: prgname задаёт «basalt-manager» — таскбар покажет
        // имя из меню и сгруппирует окно с записей меню (Python:
        // GLib.set_prgname/set_application_name).
        let prg = cstr("basalt-manager");
        let appname = cstr("Basalt Manager");
        unsafe {
            (libs.set_prgname)(prg.as_ptr());
            (libs.set_application_name)(appname.as_ptr());
            (libs.gtk_init)(std::ptr::null_mut(), std::ptr::null_mut());

            // труба команд (обе стороны неблокирующие — как у Python)
            let mut fds = [0i32; 2];
            if pipe2(fds.as_mut_ptr(), O_NONBLOCK) != 0 {
                cleanup(true);
                return false;
            }
            PIPE_RD.store(fds[0], Ordering::SeqCst);
            PIPE_WR.store(fds[1], Ordering::SeqCst);
            let settings = cstr(&settings_path.to_string_lossy());
            SETTINGS.store(settings.as_ptr() as isize, Ordering::SeqCst);
            std::mem::forget(settings); // строка живёт до конца цикла

            let win = (libs.window_new)(GTK_WINDOW_TOPLEVEL);
            if win.is_null() {
                cleanup(true);
                return false;
            }
            let title = cstr("Basalt Manager");
            (libs.window_set_title)(win, title.as_ptr());
            (libs.window_set_default_size)(win, 1200, 880);
            set_window_icon(libs, win);

            let view = (libs.web_view_new)();
            if view.is_null() {
                (libs.widget_destroy)(win);
                cleanup(true);
                return false;
            }
            (libs.container_add)(win, view);
            // фон страницы — чтобы не мелькало белое (Python: #0a0d12)
            let rgba = [10.0 / 255.0, 13.0 / 255.0, 18.0 / 255.0, 1.0];
            (libs.web_view_set_background_color)(view, &rgba);
            let url = cstr(&format!("http://127.0.0.1:{port}"));
            (libs.web_view_load_uri)(view, url.as_ptr());

            // сигналы: загрузка, закрытие, уничтожение (Python: connect).
            // GCallback — указатель без сигнатуры: fn-указатель колбэка
            // transmutes-ится в GCallback (размер одинаков).
            let sd = SETTINGS.load(Ordering::SeqCst) as *mut c_void;
            (libs.signal_connect_data)(
                view,
                cstr("load-changed").as_ptr(),
                std::mem::transmute(
                    on_load_changed as unsafe extern "C" fn(*mut c_void, c_int, *mut c_void),
                ),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
            );
            (libs.signal_connect_data)(
                win,
                cstr("delete-event").as_ptr(),
                std::mem::transmute(
                    on_delete as unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> c_int,
                ),
                sd,
                std::ptr::null_mut(),
                0,
            );
            (libs.signal_connect_data)(
                win,
                cstr("destroy").as_ptr(),
                std::mem::transmute(
                    on_destroy as unsafe extern "C" fn(*mut c_void, *mut c_void),
                ),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
            );

            // команда-труба в главный поток (Python: GLib.io_add_watch)
            let chan = (libs.io_channel_unix_new)(PIPE_RD.load(Ordering::SeqCst));
            if !chan.is_null() {
                let src =
                    (libs.io_add_watch)(chan, G_IO_IN, on_pipe as IoFn, std::ptr::null_mut());
                PIPE_SRC.store(src, Ordering::SeqCst);
            }
            // сигналы: GLib (signalfd в контексте главного цикла) —
            // обработчик лишь пишет «q» в трубу и снимается
            let mut i = 0usize;
            for sig in [2i32, 15, 1] {
                // SIGINT, SIGTERM, SIGHUP
                let src = (libs.unix_signal_add)(sig, on_signal as SigFn, std::ptr::null_mut());
                SIG_SRCS[i].store(src, Ordering::SeqCst);
                i += 1;
            }

            WIN.store(win as isize, Ordering::SeqCst);
            (libs.widget_show_all)(win);
            super::NATIVE.store(true, Ordering::SeqCst);

            // цикл GTK до закрытия окна (Python: Gtk.main())
            (libs.main)();

            super::NATIVE.store(false, Ordering::SeqCst);
            WIN.store(0, Ordering::SeqCst);
            cleanup(false);
        }
        true
    }

    /// Команда в главный поток через трубу (Python: `_linux_pipe_send`).
    fn pipe_send(cmd: u8) {
        let wr = PIPE_WR.load(Ordering::SeqCst);
        if wr == NO_FD {
            return;
        }
        unsafe {
            let c = [cmd];
            write(wr, c.as_ptr() as *const c_void, 1);
        }
    }

    pub fn show() {
        pipe_send(b's');
    }

    pub(crate) fn force_quit() {
        pipe_send(b'q');
    }
}

#[cfg(unix)]
pub(crate) fn linux_stack() -> Option<String> {
    gtk::stack()
}

#[cfg(unix)]
pub fn open(port: u16, p: &crate::paths::Paths) -> bool {
    gtk::open(port, &p.settings)
}

#[cfg(unix)]
pub fn show() {
    gtk::show();
}

#[cfg(unix)]
pub(crate) fn force_quit() {
    gtk::force_quit();
}

// ------------------------------------------------------- открытие браузера

/// Аналог `webbrowser.open`: отказ не считается ошибкой запуска. Возвращает,
/// удалось ли найти инструмент (для ответа `/api/open-interface`). Живёт здесь,
/// а не в main.rs, потому что tray.rs и http.rs (библиотечные модули) тоже им
/// пользуются.
#[cfg(unix)]
pub fn open_browser(url: &str) -> bool {
    for tool in ["xdg-open", "gio"] {
        let args: &[&str] = if tool == "gio" { &["open", url] } else { &[url] };
        if let Ok(mut child) = std::process::Command::new(tool)
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            // ждём процесс в фоновом потоке: без wait() xdg-open/gio оставался
            // бы зомби до выхода панели (на каждый клик — один зомби)
            std::thread::spawn(move || {
                let _ = child.wait();
            });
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

// ----------------------------------------------------------------- Windows

#[cfg(windows)]
mod win_window {
    //! Нативное окно (Python, секция 6d): WebView2 в своём окне Win32.
    //! Схема как у pywebview: окно в главном потоке, HTTP-сервер в фоновом;
    //! команды из трея идут через PostMessage (потокобезопасно). Асинхронные
    //! колбэки WebView2 приходят в очередь сообщений этого же потока —
    //! wait_with_pump крутит её, пока результат не придёт.
    //!
    //! На gnu-цели ссылки на WebView2Loader.dll динамические (крейт
    //! webview2-com-sys): dll кладётся рядом с exe сборочными скриптами
    //! (требование Microsoft — раздел 16 аудита).

    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::sync::OnceLock;

    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use webview2_com::{
        CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
        CoreWebView2EnvironmentOptions,
    };
    use windows::core::{HSTRING, Interface, PCWSTR};
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::HBRUSH;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::*;

    /// Просьба показать окно (клик трея, /api/show-window): восстановить и
    /// вывести на передний план.
    const WM_SHOW: u32 = WM_APP + 1;

    // Рукой написано (иконка и кисть — несколько функций, как в win_tray)
    extern "system" {
        fn CreateSolidBrush(color: u32) -> isize;
        fn DeleteObject(h: isize) -> i32;
        fn LoadIconW(instance: isize, name: *const u16) -> isize;
        fn LoadImageW(instance: isize, name: *const u16, type_: u32, w: i32, h: i32, flags: u32) -> isize;
        fn DestroyIcon(h: isize) -> i32;
        fn SendMessageW(hwnd: isize, msg: u32, wp: isize, lp: isize) -> isize;
        fn GetSystemMetrics(index: i32) -> i32;
    }

    // Тёмная полоса заголовка (DWM). dwmapi линкуем явно: windows-крейт без
    // фичи Win32_Graphics_Dwm его не подтягивает (user32/gdi32 уже на линии
    // линковки через крейт, поэтому GetSystemMetrics выше без #[link]).
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(hwnd: isize, attr: u32, pv: *const c_void, cb: u32) -> i32;
    }

    const SM_CXSCREEN: i32 = 0;
    const SM_CYSCREEN: i32 = 1;

    const WM_SETICON: u32 = 0x0080;
    const ICON_SMALL: isize = 0;
    const ICON_BIG: isize = 1;
    const IMAGE_ICON: u32 = 1;
    const LR_DEFAULTSIZE: u32 = 0x40;
    const LR_LOADFROMFILE: u32 = 0x10;

    /// «Выход» из трея: закрыть окно, не пряча в трей (Python:
    /// _WIN_CLOSING_FORCE).
    static FORCE: AtomicBool = AtomicBool::new(false);
    /// hwnd окна для PostMessage из потока трея (0 — окна нет).
    static HWND_MAIN: AtomicIsize = AtomicIsize::new(0);
    /// Путь к settings.json для режима закрытия (Python: _window_close_mode).
    static SETTINGS: OnceLock<std::path::PathBuf> = OnceLock::new();
    /// Контроллер WebView2 для WM_SIZE (следит за размером окна). Доступ —
    /// только из STA-потока цикла сообщений; Send/Sync помечены вручную.
    static CTRL: OnceLock<SyncCtrl> = OnceLock::new();
    struct SyncCtrl(ICoreWebView2Controller);
    unsafe impl Send for SyncCtrl {}
    unsafe impl Sync for SyncCtrl {}
    /// Иконка окна (уничтожается на WM_DESTROY) и фоновая кисть.
    static HICON: AtomicIsize = AtomicIsize::new(0);
    static BRUSH: AtomicIsize = AtomicIsize::new(0);

    /// Страж кисти: удаляет GDI-кисть при выходе из `open` — на ЛЮБОМ пути,
    /// включая ранние возвраты при ошибках окна/WebView2. Без него каждая
    /// неудачная попытка оставляла бы новую кисть в памяти процесса.
    struct BrushGuard;
    impl Drop for BrushGuard {
        fn drop(&mut self) {
            let b = BRUSH.swap(0, Ordering::SeqCst);
            if b != 0 {
                unsafe {
                    DeleteObject(b);
                }
            }
        }
    }

    /// Сравнение точечных версий (Python: _version_ge).
    fn version_ge(installed: &str, minimum: &str) -> bool {
        let parts = |v: &str| {
            v.split('.')
                .map(|p| p.parse::<i64>().unwrap_or(0))
                .collect::<Vec<_>>()
        };
        parts(installed) >= parts(minimum)
    }

    /// Установлен ли WebView2 Runtime — реплика проверки pywebview
    /// (Python: _webview2_ok): .NET 4.6.2+ (Release >= 394802) и хотя бы
    /// одна запись EdgeUpdate Clients (Runtime/Beta/Dev/Canary) с версией
    /// >= 86.0.622.0, HKCU/HKLM × 64/32-битное представление. Без рантайма
    /// pywebview молча откатывается на устаревший MSHTML — нам это не
    /// нужно: лучше открыть браузер.
    pub(crate) fn webview2_ok() -> bool {
        use crate::win::{reg_dword, reg_str, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        const FULL_KEY: &str = r"SOFTWARE\Microsoft\NET Framework Setup\NDP\v4\Full";
        // Release — REG_DWORD (Python: str(release) от QueryValueEx)
        let release = reg_dword(HKEY_LOCAL_MACHINE, FULL_KEY, "Release")
            .map(|v| v.to_string())
            .or_else(|| reg_str(HKEY_LOCAL_MACHINE, FULL_KEY, "Release"));
        let Some(release) = release else { return false };
        if !version_ge(&release, "394802") {
            return false;
        }
        const GUIDS: [&str; 4] = [
            "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}", // Runtime
            "{2CD8A007-E189-409D-A2C8-9AF4EF3C72AA}", // Beta
            "{0D50BFEC-CD6A-4F9A-964C-C7416E3ACB10}", // Dev
            "{65C35B14-6C1D-4122-AC46-7148CC9D6497}", // Canary
        ];
        for guid in GUIDS {
            // рантайм может быть записан и в 64-битном, и в 32-битном представлении
            for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
                for sub in [
                    format!(r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{guid}"),
                    format!(r"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{guid}"),
                ] {
                    if let Some(pv) = reg_str(root, &sub, "pv") {
                        if version_ge(&pv, "86.0.622.0") {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    /// Режим закрытия окна из settings.json (Python: _window_close_mode).
    fn close_mode() -> &'static str {
        match SETTINGS.get() {
            Some(p) => super::close_mode_at(p),
            None => "tray",
        }
    }

    ///_proc окна: закрытие (спрятать в трей / выйти), размер (контроллер
    /// следует), минимальный размер, просьба показать, уничтожение
    /// (Python: _win_on_closing + обработка формы).
    unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_CLOSE => {
                // «Выход» из трея или режим «quit» — закрываем окно; иначе
                // прячем в трей — закрытие отменено (программа жива)
                if FORCE.load(Ordering::SeqCst) || close_mode() == "quit" {
                    let _ = DestroyWindow(hwnd);
                } else {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                LRESULT(0)
            }
            WM_SIZE => {
                if let Some(ctrl) = CTRL.get() {
                    let mut rect = RECT::default();
                    if GetClientRect(hwnd, &mut rect).is_ok() {
                        let _ = ctrl.0.SetBounds(rect);
                    }
                }
                LRESULT(0)
            }
            WM_GETMINMAXINFO => {
                // минимальный размер (Python: min_size=(940, 620))
                let mmi = &mut *(lp.0 as *mut MINMAXINFO);
                mmi.ptMinTrackSize.x = 940;
                mmi.ptMinTrackSize.y = 620;
                LRESULT(0)
            }
            WM_SHOW => {
                // клик трея / /api/show-window: восстановить и вывести на
                // передний план (Python: _win_show; второй экземпляр до этого
                // вызывает AllowSetForegroundWindow(pid) — Windows даёт фокус)
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = SetForegroundWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                let hicon = HICON.swap(0, Ordering::SeqCst);
                if hicon != 0 {
                    DestroyIcon(hicon);
                }
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }

    /// Иконка окна: из ресурса exe (icon.rc: `1 ICON «art/icon.ico»`).
    /// Ресурс встроена в бинарь — LoadIconW грузит её надёжно; прежний путь
    /// (ICO во временный файл + LoadImageW) молча падал на дефолтную иконку
    /// окна. (Python: build_icon(64) + pywebview icon=)
    unsafe fn set_window_icon(hwnd: HWND) {
        let hinst = GetModuleHandleW(PCWSTR::null())
            .ok()
            .map(|hm| HINSTANCE(hm.0))
            .unwrap_or_default();
        // MAKEINTRESOURCE(1): id ресурса как указатель
        let mut hicon = LoadIconW(hinst.0 as isize, 1 as *const u16);
        // Запасной путь: ресурс-иконки id 1 в exe нет (сборка без windres-
        // иконки) — рисуем логотип сами (crate::tray::build_icon: DIB-ICO, его
        // LoadImageW грузит, в отличие от PNG-in-ICO) и кладём во временный
        // файл. Иначе окно получало дефолтную иконку (тот же путь, что в
        // запасном варианте трея).
        if hicon == 0 {
            let ico = std::env::temp_dir()
                .join(format!("basalt-manager-window-{}.ico", std::process::id()));
            if std::fs::write(&ico, crate::tray::build_icon(64)).is_ok() {
                let pw = crate::win::utf16(&ico.to_string_lossy());
                hicon = LoadImageW(0, pw.as_ptr(), IMAGE_ICON, 0, 0, LR_DEFAULTSIZE | LR_LOADFROMFILE);
                let _ = std::fs::remove_file(&ico);
            }
        }
        if hicon != 0 {
            SendMessageW(hwnd.0 as isize, WM_SETICON, ICON_SMALL, hicon);
            SendMessageW(hwnd.0 as isize, WM_SETICON, ICON_BIG, hicon);
            HICON.store(hicon, Ordering::SeqCst);
        }
    }

    /// Цвет рамки заголовка окна следует системной теме Windows: светлая тема
    /// — светлая рамка, тёмная — тёмная. Режим читаем из AppsUseLightTheme
    /// (1 = светлая, 0 = тёмная); если ключ не читается (старая Windows) —
    /// тёмная рамка, как раньше.
    /// DWMWA_USE_IMMERSIVE_DARK_MODE — id 20 (Win10 2004+/Win11), 19
    /// (Win10 1809–1903); пробуем 20, при неудаче 19.
    unsafe fn set_titlebar_theme(hwnd: HWND) {
        let light = crate::win::reg_dword(
            crate::win::HKEY_CURRENT_USER,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Themes\Personalize",
            "AppsUseLightTheme",
        );
        let use_dark: i32 = if light == Some(1) { 0 } else { 1 };
        let pv = &use_dark as *const i32 as *const c_void;
        if DwmSetWindowAttribute(hwnd.0 as isize, 20, pv, 4) != 0 {
            let _ = DwmSetWindowAttribute(hwnd.0 as isize, 19, pv, 4);
        }
    }

    /// Открыть панель в нативном окне (WebView2) по
    /// `http://127.0.0.1:<port>`. Вызывать из главного потока; блокирует до
    /// закрытия окна. Возвращает false, если окно создать не удалось —
    /// вызывающий откроет браузер вместо него.
    ///
    /// localStorage (например, флаг «мастер не показывать») живёт в каталоге
    /// состояния и переживает перезапуски (Python: private_mode=False +
    /// storage_path=STATE_DIR/webview).
    pub unsafe fn open(port: u16, p: &crate::paths::Paths) -> bool {
        // «Выход» из трея нажали, пока окно ещё создавалось, — не открываем
        // (Python: проверка _TRAY_EXIT.is_set)
        if super::tray_exit_pressed() {
            return true;
        }
        let _ = SETTINGS.set(p.settings.clone());
        // STA-квартира: колбэки WebView2 приходят в очередь этого потока
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

        // окно-хост (как у трея, но видимое): тёмная кисть фона — чтобы не
        // мелькало белое (Python: background_color="#0a0d12")
        let class_name = crate::win::utf16("BasaltManagerWindow");
        let brush = CreateSolidBrush(10 | (13 << 8) | (18 << 16)); // COLORREF #0a0d12
        BRUSH.store(brush, Ordering::SeqCst);
        let _brush_guard = BrushGuard; // удалит кисть на любом выходе из open
        let hinst = GetModuleHandleW(PCWSTR::null())
            .ok()
            .map(|hm| HINSTANCE(hm.0))
            .unwrap_or_default();
        let title = crate::win::utf16("Basalt Manager");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst,
            hbrBackground: if brush != 0 {
                HBRUSH(brush as *mut c_void)
            } else {
                HBRUSH(std::ptr::null_mut())
            },
            lpszClassName: PCWSTR::from_raw(class_name.as_ptr()),
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            return false;
        }
        // Размер окна — 85% экрана, по центру: весь интерфейс панела (боковая
        // панель 236px + контент до 1280px) помещается при старте, а не только
        // его часть. Минимум — 940×620 (см. WM_GETMINMAXINFO). Фолбэк 1200×880,
        // если метрики экрана не получились.
        let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
        let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
        let (win_x, win_y, win_w, win_h) = if sw > 0 && sh > 0 {
            let w = ((sw * 85) / 100).max(940);
            let h = ((sh * 85) / 100).max(620);
            ((sw - w) / 2, (sh - h) / 2, w, h)
        } else {
            (CW_USEDEFAULT, CW_USEDEFAULT, 1200, 880)
        };
        let hwnd = match CreateWindowExW(
            Default::default(),
            PCWSTR::from_raw(class_name.as_ptr()),
            PCWSTR::from_raw(title.as_ptr()),
            WS_OVERLAPPEDWINDOW,
            win_x,
            win_y,
            win_w,
            win_h,
            None,
            None,
            Some(hinst),
            None,
        ) {
            Ok(h) => h,
            Err(_) => return false,
        };
        set_window_icon(hwnd);
        set_titlebar_theme(hwnd);
        let _ = ShowWindow(hwnd, SW_SHOW);
        HWND_MAIN.store(hwnd.0 as isize, Ordering::SeqCst);
        super::NATIVE.store(true, Ordering::SeqCst);

        // среда WebView2: каталог пользовательских данных — состояние
        // (Python: storage_path=STATE_DIR/webview); опции по умолчанию
        let user_data = crate::win::utf16(&p.root.join("webview").to_string_lossy());
        let options = ICoreWebView2EnvironmentOptions::from(CoreWebView2EnvironmentOptions::default());
        let (tx, rx) = std::sync::mpsc::channel();
        let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
            move |result, env| {
                let _ = tx.send((result, env));
                Ok(())
            },
        ));
        let env_call = CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            PCWSTR::from_raw(user_data.as_ptr()),
            &options,
            &handler,
        );
        // ждём асинхронный результат через опрос сообщений (тот же поток)
        let env = match (env_call, webview2_com::wait_with_pump(rx)) {
            (Ok(()), Ok((Ok(()), Some(env)))) => env,
            _ => {
                // рантайма нет/создать не удалось — браузер (Python: except)
                super::NATIVE.store(false, Ordering::SeqCst);
                HWND_MAIN.store(0, Ordering::SeqCst);
                let _ = DestroyWindow(hwnd);
                return false;
            }
        };
        // «Выход» нажали, пока создавалась среда — не открываем
        if super::tray_exit_pressed() {
            super::NATIVE.store(false, Ordering::SeqCst);
            HWND_MAIN.store(0, Ordering::SeqCst);
            let _ = DestroyWindow(hwnd);
            return true;
        }

        // контроллер на окне-хосте
        let (tx2, rx2) = std::sync::mpsc::channel();
        let handler2 = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
            move |result, ctrl| {
                let _ = tx2.send((result, ctrl));
                Ok(())
            },
        ));
        let ctrl = match (
            env.CreateCoreWebView2Controller(hwnd, &handler2),
            webview2_com::wait_with_pump(rx2),
        ) {
            (Ok(()), Ok((Ok(()), Some(ctrl)))) => ctrl,
            _ => {
                super::NATIVE.store(false, Ordering::SeqCst);
                HWND_MAIN.store(0, Ordering::SeqCst);
                let _ = DestroyWindow(hwnd);
                return false;
            }
        };
        let _ = CTRL.set(SyncCtrl(ctrl.clone()));

        // границы, фон, навигация, видимость (Python: create_window + start)
        let mut rect = RECT::default();
        if GetClientRect(hwnd, &mut rect).is_ok() {
            let _ = ctrl.SetBounds(rect);
        }
        if let Ok(ctrl2) = ctrl.cast::<ICoreWebView2Controller2>() {
            let _ = ctrl2.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: 255, R: 10, G: 13, B: 18 });
        }
        let webview = match ctrl.CoreWebView2() {
            Ok(w) => w,
            Err(_) => {
                super::NATIVE.store(false, Ordering::SeqCst);
                HWND_MAIN.store(0, Ordering::SeqCst);
                let _ = DestroyWindow(hwnd);
                return false;
            }
        };
        let url = HSTRING::from(format!("http://127.0.0.1:{port}"));
        if webview.Navigate(&url).is_err() {
            super::NATIVE.store(false, Ordering::SeqCst);
            HWND_MAIN.store(0, Ordering::SeqCst);
            let _ = DestroyWindow(hwnd);
            return false;
        }
        let _ = ctrl.SetIsVisible(true);
        super::mark_ready();

        // цикл сообщений до закрытия окна (WM_DESTROY → PostQuitMessage)
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        super::NATIVE.store(false, Ordering::SeqCst);
        HWND_MAIN.store(0, Ordering::SeqCst);
        // кисть удалит _brush_guard при выходе из функции
        true
    }

    /// Показать нативное окно (клик трея, /api/show-window, повторный запуск
    /// exe). Вызывается из других потоков — PostMessage thread-safe, окно
    /// реагирует в своём потоке (Python: _win_show).
    pub fn show() {
        let hwnd = HWND_MAIN.load(Ordering::SeqCst);
        if hwnd != 0 {
            unsafe {
                let _ = PostMessageW(Some(HWND(hwnd as *mut c_void)), WM_SHOW, WPARAM(0), LPARAM(0));
            }
        }
    }

    /// «Выход» из трея при работающем нативном окне: форсируем закрытие —
    /// WM_CLOSE с флагом FORCE уничтожает окно, цикл сообщений вернётся,
    /// open() завершится штатно (Python: _win_force_quit). True — выход
    /// обработалось окном; False — окна нет, вызывающий завершается своим
    /// путём.
    pub(crate) fn force_quit() -> bool {
        let hwnd = HWND_MAIN.load(Ordering::SeqCst);
        if hwnd == 0 {
            return false;
        }
        FORCE.store(true, Ordering::SeqCst);
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd as *mut c_void)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        true
    }
}

#[cfg(windows)]
pub fn open(port: u16, p: &crate::paths::Paths) -> bool {
    // unsafe: Win32/COM-вызовы внутри (окно, среда WebView2, цикл сообщений)
    unsafe { win_window::open(port, p) }
}

#[cfg(windows)]
pub fn show() {
    win_window::show();
}

#[cfg(windows)]
pub(crate) fn force_quit() {
    win_window::force_quit();
}

/// Установлен ли WebView2 Runtime (Python: _webview2_ok).
#[cfg(windows)]
fn webview2_ok() -> bool {
    win_window::webview2_ok()
}