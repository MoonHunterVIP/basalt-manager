//! Значок в трее (Python: `tray_start`, `_tray_linux`, `_tray_open`,
//! `_tray_status`, `_render_icon`, `_to_argb`).
//!
//! SNI-протокол: интерфейс org.kde.StatusNotifierItem (его ожидают и
//! GNOME-клиент ubuntu-appindicators, и KDE Plasma) плюс меню
//! com.canonical.dbusmenu на пути /MenuBar. IconPixmap шлём в сетевом
//! порядке байт (A, R, G, B): Plasma делает ntohl и читает как
//! Format_ARGB32, GNOME конвертирует обратно через argbToRgba.
//! ItemIsMenu=False — одиночный ЛКМ шлёт Activate, ПКМ рисует меню через
//! libdbusmenu (GetLayout(0, 1, []) — плоское меню: все пункты — прямые
//! дети корня 0, свойства корня клиенту не нужны).
//!
//! Дерево меню: корень — id 0 (пустые свойства: baseItems у клиента уже
//! есть); дети: 1 — заголовок «Basalt Manager» (выключен); 2 — разделитель;
//! 3 — «Открыть панель»; 4 — разделитель; 5 — статус сервера (выключен,
//! подпись обновляет опрос каждые 3 с); 6 — разделитель; 7 — «Выход».
//!
//! Отличия от Python (задокументированы в аудите 13.9):
//!   * потеря имени (перезапуск сессионной шины) трей не завершает
//!     (Python: выход из цикла GLib) — редкий случай, значок может
//!     остаться в списке хоста до его перезапуска;
//!   * иконка рендерится тем же алгоритмом, что и Python-овский
//!     _render_icon (суперсэмплинг 2×2, округление градиента —
//!     «banker's rounding», как round() в Python).

use crate::paths;
use std::sync::OnceLock;
// zbus-трей — только Unix (партия 8). Windows-трей — Shell_NotifyIconW
// (партия W3, порт Python `_tray_windows`); общий тут только рендер иконки.
#[cfg(unix)]
use std::collections::HashMap;
#[cfg(unix)]
use std::sync::atomic::{AtomicU32, Ordering};
#[cfg(unix)]
use std::sync::{Arc, Mutex};
#[cfg(unix)]
use std::time::Duration;
#[cfg(unix)]
use zbus::object_server::SignalEmitter;
#[cfg(unix)]
use zbus::zvariant::{ObjectPath, OwnedValue, StructureBuilder, Value};

/// Python: `_TRAY_URL` — main() задаёт его до tray_start().
static TRAY_URL: OnceLock<String> = OnceLock::new();

/// Запуск трея в фоновом потоке (Python: tray_start — daemon-поток).
/// Отказ недетальный: нет сессионной шины/рантайма — менеджер работает
/// как раньше, просто без значка.
#[cfg(unix)]
pub fn start(url: String, p: paths::Paths) {
    let _ = TRAY_URL.set(url);
    let _ = std::thread::Builder::new()
        .name("tray".into())
        .spawn(move || {
            // Тишина на время инициализации WebKit в главном потоке (Python:
            // _LINUX_WINDOW_READY.wait(10)): трогать D-Bus раньше времени
            // нельзя. Ждём загрузки страницы максимум 10 с; если окно так и
            // не загрузилось — стартуем всё равно: трей best-effort.
            crate::window::ready_wait(Duration::from_secs(10));
            // однопоточный рантайм: трей — единственная async-задача
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_io()
                .enable_time()
                .build()
            {
                Ok(rt) => rt,
                Err(_) => return,
            };
            rt.block_on(run(p));
        });
}

/// Значок в трее Windows — Shell_NotifyIconW (порт Python `_tray_windows`).
/// Отказ недетальный: не удалось создать значок — панель работает как
/// раньше, просто без значка (Python: `tray_start` best-effort).
#[cfg(windows)]
pub fn start(url: String, p: paths::Paths) {
    let _ = TRAY_URL.set(url);
    let _ = std::thread::Builder::new()
        .name("tray".into())
        .spawn(move || win_tray::run(p));
}

// ------------------------------------------------------- Windows-трей (W3)
// Порт Python-овского `_tray_windows`: чистый WinAPI, без зависимостей.
// Схема как у pystray: топ-левое окно WS_POPUP получает сообщения трея
// (uCallbackMessage, мышь — в lParam) и широковещательный TaskbarCreated —
// при перезапуске Explorer значок добавляется заново. Двойной клик открывает
// панель; правый клик — меню (пересобирается при каждом открытии, статус
// всегда свежий); «Выход» — убирает значок, завершает цикл сообщений и гасит
// панель (код выхода браузерного режима — 0, как у Python: PostQuitMessage →
// httpd.shutdown → штатный finally).

#[cfg(windows)]
mod win_tray {
    use super::{build_icon, open_panel, tray_status};
    use crate::paths;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
    use std::sync::OnceLock;

    // Контекст для wnd_proc (обычная функция, замыканий нет): hicon и пути —
    // в статиках; hwnd wnd_proc получает параметром (сообщения идут в наше окно).
    static TRAY_HICON: AtomicIsize = AtomicIsize::new(0);
    static TASKBAR_MSG: AtomicU32 = AtomicU32::new(0);
    static TRAY_PATHS: OnceLock<paths::Paths> = OnceLock::new();

    const WM_USER: u32 = 0x0400;
    const WM_TRAY: u32 = WM_USER + 11; // shell шлёт сюда события мыши
    const WM_RBUTTONUP: u32 = 0x0205;
    const WM_LBUTTONDBLCLK: u32 = 0x0203;
    const WM_LBUTTONUP: u32 = 0x0202; // Windows 11: одиночный ЛКМ тоже показывает
    const WM_TIMER: u32 = 0x0113;
    const WM_NCCREATE: u32 = 0x0081;
    const WM_CREATE: u32 = 0x0001;
    const TIMER_ID: usize = 1; // повтор NIM_ADD, если Explorer был не готов
    const IDI_APPLICATION: u32 = 32512; // ресурс-идентификатор (MAKEINTRESOURCE)
    const WS_POPUP: u32 = 0x8000_0000;
    const NIM_ADD: u32 = 0;
    const NIM_DELETE: u32 = 2;
    const NIF_MESSAGE: u32 = 1;
    const NIF_ICON: u32 = 2;
    const NIF_TIP: u32 = 4;
    const MFT_STRING: u32 = 0x0;
    const MFT_SEPARATOR: u32 = 0x800;
    const MFS_DISABLED: u32 = 0x3;
    const MIIM_ID: u32 = 0x2;
    const MIIM_STRING: u32 = 0x40;
    const MIIM_STATE: u32 = 0x1;
    const MIIM_FTYPE: u32 = 0x100;
    const TPM_RETURNCMD: u32 = 0x100;
    const TPM_RIGHTBUTTON: u32 = 0x2;
    const LR_DEFAULTSIZE: u32 = 0x40;
    const LR_LOADFROMFILE: u32 = 0x10;
    const IMAGE_ICON: u32 = 1;
    const MSGFLT_ALLOW: u32 = 1;

    #[repr(C)]
    struct NotifyIconDataW {
        cb_size: u32,
        hwnd: isize,
        uid: u32,
        uflags: u32,
        ucallback: u32,
        hicon: isize,
        sz_tip: [u16; 128],
        dw_state: u32,
        dw_state_mask: u32,
        sz_info: [u16; 256],
        u_timeout: u32,
        sz_info_title: [u16; 64],
        dw_info_flags: u32,
        guid_item: [u8; 16],
        hballoon: isize,
    }

    #[repr(C)]
    struct WndClassExW {
        cb_size: u32,
        style: u32,
        wndproc: Option<unsafe extern "system" fn(isize, u32, usize, isize) -> isize>,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        hinstance: isize,
        hicon: isize,
        hcursor: isize,
        hbr_background: isize,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
        hicon_sm: isize,
    }

    #[repr(C)]
    struct MenuItemInfoW {
        cb_size: u32,
        f_mask: u32,
        f_type: u32,
        f_state: u32,
        wid: u32,
        hsub_menu: isize,
        hbmp_checked: isize,
        hbmp_unchecked: isize,
        dw_item_data: *mut c_void,
        dw_type_data: *const u16,
        cch: u32,
        hbmp_item: isize,
    }

    #[repr(C)]
    struct Msg {
        hwnd: isize,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt: [i32; 2],
    }

    unsafe extern "system" {
        fn RegisterClassExW(wc: *mut WndClassExW) -> u16;
        fn CreateWindowExW(
            ex_style: u32, class: *const u16, title: *const u16, style: u32,
            x: i32, y: i32, w: i32, h: i32, parent: isize, menu: isize,
            instance: isize, param: *mut c_void,
        ) -> isize;
        fn DefWindowProcW(hwnd: isize, msg: u32, wp: usize, lp: isize) -> isize;
        fn DestroyWindow(hwnd: isize) -> i32;
        fn UnregisterClassW(class: *const u16, instance: isize) -> i32;
        fn GetMessageW(msg: *mut Msg, hwnd: isize, filter_min: u32, filter_max: u32) -> i32;
        fn TranslateMessage(msg: *mut Msg) -> i32;
        fn DispatchMessageW(msg: *mut Msg) -> isize;
        fn PostQuitMessage(code: i32);
        fn RegisterWindowMessageW(name: *const u16) -> u32;
        fn SetForegroundWindow(hwnd: isize) -> i32;
        fn GetCursorPos(pt: *mut [i32; 2]) -> i32;
        fn CreatePopupMenu() -> isize;
        fn InsertMenuItemW(menu: isize, index: u32, by_position: i32, info: *mut MenuItemInfoW) -> i32;
        fn DestroyMenu(menu: isize) -> i32;
        fn TrackPopupMenuEx(menu: isize, flags: u32, x: i32, y: i32, hwnd: isize, reserved: *mut c_void) -> i32;
        fn DestroyIcon(icon: isize) -> i32;
        fn LoadImageW(instance: isize, name: *const u16, type_: u32, w: i32, h: i32, flags: u32) -> isize;
        fn LoadIconW(instance: isize, name: *const u16) -> isize;
        fn GetModuleHandleW(name: *const u16) -> isize;
        fn GetProcAddress(module: isize, proc_name: *const i8) -> *mut c_void;
        fn SetTimer(hwnd: isize, id: usize, ms: u32, proc: *mut c_void) -> usize;
        fn KillTimer(hwnd: isize, id: usize) -> i32;
        fn PostMessageW(hwnd: isize, msg: u32, wp: usize, lp: isize) -> i32;
    }
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn Shell_NotifyIconW(code: u32, data: *mut NotifyIconDataW) -> i32;
    }

    /// Shell_NotifyIconW: собрать NOTIFYICONDATAW и отправить (Python: notify).
    unsafe fn notify(code: u32, flags: u32, hwnd: isize, ucallback: u32, hicon: isize, tip: &str) -> bool {
        let mut data = NotifyIconDataW {
            cb_size: std::mem::size_of::<NotifyIconDataW>() as u32,
            hwnd,
            uid: 1,
            uflags: flags,
            ucallback,
            hicon,
            sz_tip: [0; 128],
            dw_state: 0,
            dw_state_mask: 0,
            sz_info: [0; 256],
            u_timeout: 0,
            sz_info_title: [0; 64],
            dw_info_flags: 0,
            guid_item: [0; 16],
            hballoon: 0,
        };
        let w = crate::win::utf16(tip);
        for (i, &c) in w.iter().take(127).enumerate() {
            data.sz_tip[i] = c;
        }
        Shell_NotifyIconW(code, &mut data) != 0
    }

    /// Меню: «Открыть панель» (1) / разделитель / статус (выключен) /
    /// разделитель / «Выход» (3). Пересобирается при каждом ПКМ — статус
    /// всегда актуальный (Python: build_menu).
    unsafe fn build_menu() -> isize {
        let hmenu = CreatePopupMenu();
        let status = match TRAY_PATHS.get() {
            Some(p) => tray_status(p),
            None => String::new(),
        };
        let items: Vec<(String, u32, u32, u32)> = vec![
            ("Открыть панель".to_string(), 1, MFT_STRING, 0),
            (String::new(), 0, MFT_SEPARATOR, 0),
            (status, 2, MFT_STRING, MFS_DISABLED),
            (String::new(), 0, MFT_SEPARATOR, 0),
            ("Выход".to_string(), 3, MFT_STRING, 0),
        ];
        for (i, (text, ident, ftype, fstate)) in items.iter().enumerate() {
            let tw = crate::win::utf16(text);
            let mut info = MenuItemInfoW {
                cb_size: std::mem::size_of::<MenuItemInfoW>() as u32,
                f_mask: MIIM_ID | MIIM_STRING | MIIM_STATE | MIIM_FTYPE,
                f_type: *ftype,
                f_state: *fstate,
                wid: *ident,
                hsub_menu: 0,
                hbmp_checked: 0,
                hbmp_unchecked: 0,
                dw_item_data: std::ptr::null_mut(),
                dw_type_data: tw.as_ptr(),
                // Python оставляет cch=0 (строка NUL-терминируется); ставим
                // реальный размер буфера — так требует API, строка та же
                cch: tw.len() as u32,
                hbmp_item: 0,
            };
            InsertMenuItemW(hmenu, i as u32, 1, &mut info);
        }
        hmenu
    }

    unsafe extern "system" fn wnd_proc(hwnd: isize, msg: u32, wp: usize, lp: isize) -> isize {
        if msg == WM_NCCREATE {
            return 1; // Python: True — создание продолжается
        }
        if msg == WM_CREATE {
            return 0;
        }
        let taskbar = TASKBAR_MSG.load(Ordering::Relaxed);
        if taskbar != 0 && msg == taskbar {
            // Explorer перезапустился — вернуть значок
            notify(
                NIM_ADD,
                NIF_MESSAGE | NIF_ICON | NIF_TIP,
                hwnd,
                WM_TRAY,
                TRAY_HICON.load(Ordering::Relaxed),
                "Basalt Manager",
            );
            return 0;
        }
        if msg == WM_TIMER && wp as usize == TIMER_ID {
            // Повтор NIM_ADD: оболочка могла быть не готова на старте (например,
            // автозапуск при входе в систему). Как только значок появился — снять
            // таймер. Python: обработка WM_TIMER.
            if notify(
                NIM_ADD,
                NIF_MESSAGE | NIF_ICON | NIF_TIP,
                hwnd,
                WM_TRAY,
                TRAY_HICON.load(Ordering::Relaxed),
                "Basalt Manager",
            ) {
                unsafe { KillTimer(hwnd, TIMER_ID) };
            }
            return 0;
        }
        if msg == WM_TRAY {
            // Одиночный ЛКМ (Windows 11) и двойной — показывают панель
            if lp as u32 == WM_LBUTTONUP || lp as u32 == WM_LBUTTONDBLCLK {
                open_panel();
            } else if lp as u32 == WM_RBUTTONUP {
                SetForegroundWindow(hwnd); // иначе меню не всплывёт
                let mut pt = [0i32; 2];
                GetCursorPos(&mut pt);
                let hmenu = build_menu();
                let cmd = TrackPopupMenuEx(
                    hmenu,
                    TPM_RETURNCMD | TPM_RIGHTBUTTON,
                    pt[0],
                    pt[1],
                    hwnd,
                    std::ptr::null_mut(),
                );
                DestroyMenu(hmenu);
                // без WM_NULL после меню оно иногда «залипает» до следующего клика
                unsafe { PostMessageW(hwnd, 0, 0, 0) };
                if cmd == 1 {
                    open_panel(); // «Открыть панель»
                } else if cmd == 3 {
                    // «Выход» (Python: _TRAY_EXIT.set → _win_force_quit →
                    // PostQuitMessage): флаг выхода, закрыть нативное окно
                    // (если оно есть — иначе обычный путь), завершить цикл
                    // сообщений; код выхода браузерного режима — 0
                    crate::window::set_tray_exit();
                    if crate::window::native() {
                        crate::window::force_quit();
                    } else {
                        crate::signals::tray_quit();
                    }
                    PostQuitMessage(0);
                }
            }
            return 0;
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }

    pub fn run(p: paths::Paths) {
        let _ = TRAY_PATHS.set(p);
        let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
        // Иконка — из ресурса exe (id 1, тот же логотип, что в окне и в
        // Проводнике): LoadIconW по ресурсу надёжен. Прежний путь (ICO во
        // временный файл + LoadImageW) молча падал на дефолтную иконку трея.
        // Ресурс-иконка не «своя» — не уничтожаем на выходе (own_icon=false).
        let mut own_icon = false;
        let mut hicon = if instance == 0 {
            0
        } else {
            unsafe { LoadIconW(instance, 1 as *const u16) }
        };
        // Запасной вариант: ресурс негрузится — старый путь (build_icon(64) +
        // LoadImageW из временного файла; иконка своя, уничтожим на выходе).
        if hicon == 0 {
            let ico_path = std::env::temp_dir()
                .join(format!("basalt-manager-tray-{}.ico", std::process::id()));
            hicon = match std::fs::write(&ico_path, build_icon(64)) {
                Ok(()) => {
                    let iw = crate::win::utf16(&ico_path.to_string_lossy());
                    let h = unsafe {
                        LoadImageW(0, iw.as_ptr(), IMAGE_ICON, 0, 0, LR_DEFAULTSIZE | LR_LOADFROMFILE)
                    };
                    let _ = std::fs::remove_file(&ico_path);
                    own_icon = h != 0;
                    h
                }
                Err(_) => 0,
            };
        }
        // Запасной вариант 2: стандартная иконка приложения, чтобы трей всё
        // равно появился (Python: LoadIconW(IDI_APPLICATION)).
        if hicon == 0 {
            hicon = unsafe { LoadIconW(0, IDI_APPLICATION as *const u16) };
        }
        if hicon == 0 {
            return; // не удалось получить даже стандартную иконку — нет трея, тихо
        }
        TRAY_HICON.store(hicon, Ordering::Relaxed);

        let taskbar_msg = {
            let w = crate::win::utf16("TaskbarCreated");
            unsafe { RegisterWindowMessageW(w.as_ptr()) }
        };
        TASKBAR_MSG.store(taskbar_msg, Ordering::Relaxed);

        let class_name = crate::win::utf16(&format!("BasaltManagerTray{}", std::process::id()));
        let mut wc = WndClassExW {
            cb_size: std::mem::size_of::<WndClassExW>() as u32,
            style: 0,
            wndproc: Some(wnd_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            hinstance: instance,
            hicon: 0,
            hcursor: 0,
            hbr_background: 0,
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
            hicon_sm: 0,
        };
        let atom = unsafe { RegisterClassExW(&mut wc) };
        if atom == 0 {
            if own_icon {
                unsafe { DestroyIcon(hicon) };
            }
            return;
        }
        // топ-левое окно (не message-only): только оно получает рассылку
        // TaskbarCreated при перезапуске Explorer
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0, 0, 0, 0,
                0, 0, instance,
                std::ptr::null_mut(),
            )
        };
        if hwnd == 0 {
            unsafe {
                if own_icon {
                    DestroyIcon(hicon);
                }
                UnregisterClassW(class_name.as_ptr(), instance);
            }
            return;
        }
        // Vista+: при запуске от администратора рассылку надо явно разрешить.
        // Функции может не быть в старой системе — берём через GetProcAddress
        // и молча пропускаем (Python: try/except AttributeError/OSError → pass).
        let user32 = unsafe { GetModuleHandleW(crate::win::utf16("user32").as_ptr()) };
        let fp =
            unsafe { GetProcAddress(user32, b"ChangeWindowMessageFilterEx\0".as_ptr() as *const i8) };
        if !fp.is_null() && taskbar_msg != 0 {
            type FilterFn = unsafe extern "system" fn(isize, u32, u32, *mut c_void) -> i32;
            let f: FilterFn = unsafe { std::mem::transmute(fp) };
            unsafe { f(hwnd, taskbar_msg, MSGFLT_ALLOW, std::ptr::null_mut()) };
        }

        // NIM_ADD: если оболочка ещё не готова (например, автозапуск при входе в
        // систему) — повторяем добавление по таймеру, пока значок не появится
        // (Python: SetTimer + обработка WM_TIMER).
        let added = unsafe {
            notify(
                NIM_ADD,
                NIF_MESSAGE | NIF_ICON | NIF_TIP,
                hwnd,
                WM_TRAY,
                hicon,
                "Basalt Manager",
            )
        };
        if !added {
            unsafe { SetTimer(hwnd, TIMER_ID, 2000, std::ptr::null_mut()) };
        }

        let mut msg = Msg { hwnd: 0, message: 0, wparam: 0, lparam: 0, time: 0, pt: [0; 2] };
        while unsafe { GetMessageW(&mut msg, 0, 0, 0) } > 0 {
            unsafe {
                TranslateMessage(&mut msg);
                DispatchMessageW(&mut msg);
            }
        }

        // цикл завершён («Выход»): убираем значок и освобождаем ресурсы.
        // Свою иконку уничтожаем; стандартную (IDI_APPLICATION) — нет (Python:
        // own_icon).
        unsafe {
            notify(NIM_DELETE, 0, hwnd, 0, 0, "");
            DestroyWindow(hwnd);
            if own_icon {
                DestroyIcon(hicon);
            }
            UnregisterClassW(class_name.as_ptr(), instance);
        }
    }

    // ------------------------------------------------------------- ICO (W3)
    // Запасная иконка трея — build_icon (DIB-ICO, см. ниже): `LoadImageW`
    // грузит только DIB-записи, PNG-in-ICO отвергает. PNG-энкодер
    // (super::build_png) остался для Unix-окна (иконка таскбара GTK).

}

/// PNG из RGBA-байтов render_icon: IHDR + IDAT + IEND, фильтр строк None
/// (Python: `_build_png`). Нужен Unix-окну (иконка таскбара GTK грузит PNG
/// из файла) и юнит-тестам: Windows-трей перешёл на DIB-ICO (build_icon —
/// `LoadImageW` грузит только DIB, PNG-in-ICO отвергает), здесь не вызывается.
#[cfg(any(unix, test))]
pub(crate) fn build_png(size: usize, rgba: &[u8]) -> Vec<u8> {
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;
    let stride = size * 4;
    let mut raw = Vec::with_capacity(size * (stride + 1));
    for y in 0..size {
        raw.push(0); // фильтр строки PNG: None
        raw.extend_from_slice(&rgba[y * stride..(y + 1) * stride]);
    }
    let mut idat = Vec::new();
    {
        let mut enc = ZlibEncoder::new(&mut idat, Compression::new(9));
        let _ = enc.write_all(&raw);
        let _ = enc.finish();
    }
    let mut out = Vec::new();
    // сигнатура PNG (8 байт) — без неё загрузчики (glycin/GDK) файл отвергают
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(size as u32).to_be_bytes());
    ihdr.extend_from_slice(&(size as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // глубина 8, цвет 6 (RGBA)
    push_chunk(&mut out, b"IHDR", &ihdr);
    push_chunk(&mut out, b"IDAT", &idat);
    push_chunk(&mut out, b"IEND", &[]);
    out
}

#[cfg(any(unix, test))]
fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    // CRC-32 (Python: zlib.crc32): по типу чанка и данным, инверсия в конце
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in kind.iter().chain(data.iter()) {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 != 0 { 0xEDB8_8320 } else { 0 };
        }
    }
    out.extend_from_slice(&(!crc).to_be_bytes());
}

/// ICO (DIB-запись, 32 бита/пиксель с альфой) — Python: `build_icon(size)`.
/// В ICO 256 пишется как 0.
///
/// Именно DIB, а не PNG в контейнере ICO: `LoadImageW` грузит только DIB-записи
/// — PNG-in-ICO он молча отвергал, и запасной путь трея (ресурс-иконка не
/// загрузилась → build_icon + LoadImageW) падал на дефолтную иконку. DIB
/// (BITMAPINFOHEADER + XOR-маска BGRA снизу вверх + нулевая AND-маска, альфа
/// уже в XOR) загружается `LoadImageW` на любой Windows.
#[cfg(windows)]
pub(crate) fn build_icon(size: usize) -> Vec<u8> {
    let rgba = render_icon(size);
    let and_row = (size + 31) / 32 * 4; // строка AND-маски, кратная 32 битам
    let dib_len = 40 + size * size * 4 + size * and_row;
    let mut out: Vec<u8> = Vec::with_capacity(22 + dib_len);
    // ICONDIR: reserved=0, type=1 (ICO), count=1
    out.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    // ICONDIRENTRY: ширина/высота (256 → 0), цветов=0, reserved=0, planes=1,
    // bitcount=32, размер DIB, смещение данных (6 + 16 = 22)
    let w = if size >= 256 { 0u8 } else { size as u8 };
    out.push(w);
    out.push(w);
    out.push(0);
    out.push(0);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&(dib_len as u32).to_le_bytes());
    out.extend_from_slice(&22u32.to_le_bytes()); // смещение данных — ICO целиком little-endian
    // BITMAPINFOHEADER (40 байт); biHeight = 2*size (XOR-маска + AND-маска)
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(size as i32).to_le_bytes());
    out.extend_from_slice(&((2 * size) as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&0u32.to_le_bytes()); // biSizeImage
    out.extend_from_slice(&0u32.to_le_bytes()); // biXPelsPerMeter
    out.extend_from_slice(&0u32.to_le_bytes()); // biYPelsPerMeter
    out.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
    out.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant
    // XOR-маска: BGRA, строки снизу вверх (render_icon даёт сверху вниз)
    for y in (0..size).rev() {
        for x in 0..size {
            let i = (y * size + x) * 4;
            out.push(rgba[i + 2]);
            out.push(rgba[i + 1]);
            out.push(rgba[i]);
            out.push(rgba[i + 3]);
        }
    }
    // AND-маска: нули (прозрачность уже в альфа-канале XOR), строки снизу вверх
    for _ in 0..size {
        out.extend(std::iter::repeat(0u8).take(and_row));
    }
    out
}

#[cfg(unix)]
async fn run(p: paths::Paths) {
    let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
    let status0 = tray_status(&p);
    let (menu, inner) = MenuState::new(&status0);
    let builder = match zbus::connection::Builder::session() {
        Ok(b) => b,
        Err(_) => return, // сессионная шина недоступна — нет трея
    };
    let builder = match builder.serve_at("/StatusNotifierItem", Sni) {
        Ok(b) => b,
        Err(_) => return,
    };
    let builder = match builder.serve_at("/MenuBar", menu) {
        Ok(b) => b,
        Err(_) => return,
    };
    let builder = match builder.name(name.clone()) {
        Ok(b) => b,
        Err(_) => return, // имя не получено — нет трея, тихо
    };
    let conn = match builder.build().await {
        Ok(c) => c,
        Err(_) => return,
    };

    register_with_watcher(&conn, &name).await;

    // опрос статуса сервера: при изменении — ItemsPropertiesUpdated,
    // клиент обновит подпись пункта меню (Python: tick каждые 3 с)
    let iface = match conn.object_server().interface::<_, MenuState>("/MenuBar").await {
        Ok(i) => i,
        Err(_) => return,
    };
    let mut last_status = status0;
    loop {
        tokio::time::sleep(Duration::from_secs(3)).await;
        let status = tray_status(&p);
        if status != last_status {
            last_status = status.clone();
            inner.set_status_label(&status);
            let mut props = HashMap::new();
            props.insert("label".to_string(), owned_str(status.clone()));
            let _ = MenuState::items_properties_updated(
                iface.signal_emitter(),
                vec![(5, props)],
                vec![],
            )
            .await; // клиент отвалился — не страшно (Python: pass)
        }
    }
}

/// Python: `_tray_status` — работает ли сервер Basalt (наш или усыновлённый
/// у терминала). Меню строится в message-лупе трея — статус берётся без
/// блокирующих опросов (server_pid_cached: pidfile + тёплый кэш).
fn tray_status(p: &paths::Paths) -> String {
    if crate::proc::server_pid_cached(p).is_some() {
        "Сервер Basalt: запущен".to_string()
    } else {
        "Сервер Basalt: не запущен".to_string()
    }
}

/// Python: `_tray_open` — клик по значку открывает панель: в нативном окне
/// (если оно работает), иначе в браузере; то же действие, что и ярлык в
/// меню приложений.
fn open_panel() {
    if crate::window::native() {
        crate::window::show();
        return;
    }
    if let Some(url) = TRAY_URL.get() {
        crate::window::open_browser(url);
    }
}

/// Python: `register_with_watcher` — сообщаем хосту трея (SNI-watcher) о
/// нашем значке. Имена пробуются оба: org.freedesktop и org.kde (Plasma
/// живёт под org.kde; GNOME ubuntu-appindicators тоже предоставляет
/// org.kde). Голое имя bus оба watcher'а понимают. Если хост ещё не
/// запущен — повтор через 3 с, максимум минуту (21 попытка), потом тихо.
#[cfg(unix)]
async fn register_with_watcher(conn: &zbus::Connection, name: &str) {
    let mut attempt = 0u32;
    loop {
        let mut ok = false;
        for wname in [
            "org.freedesktop.StatusNotifierWatcher",
            "org.kde.StatusNotifierWatcher",
        ] {
            // Python: call_sync с таймаутом 2 с; ошибка имени/хоста — пробуем
            // следующий
            let res = tokio::time::timeout(
                Duration::from_secs(2),
                conn.call_method(
                    Some(wname),
                    "/StatusNotifierWatcher",
                    Some(wname),
                    "RegisterStatusNotifierItem",
                    &(name,),
                ),
            )
            .await;
            if matches!(res, Ok(Ok(_))) {
                ok = true;
                break;
            }
        }
        if ok || attempt >= 20 {
            return;
        }
        attempt += 1;
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

// ------------------------------------------------------------------ меню

#[cfg(unix)]
type Props = HashMap<String, OwnedValue>;

/// OwnedValue из строки: у zvariant нет `From<String>` для OwnedValue
/// (только `Str<'a>`), конвертируем через Value.
#[cfg(unix)]
fn owned_str(s: String) -> OwnedValue {
    OwnedValue::try_from(Value::from(s)).expect("значение — строка")
}

/// Состояние меню: ревизия (растёт при изменениях) и пункты 1–7.
#[cfg(unix)]
struct MenuInner {
    revision: AtomicU32,
    items: Mutex<[ItemProps; 7]>,
}

#[cfg(unix)]
impl MenuInner {
    /// Подпись статуса сервера (пункт 5) + ревизия вверх (Python: tick).
    fn set_status_label(&self, status: &str) {
        let mut items = self.items.lock().unwrap_or_else(|e| e.into_inner());
        items[4].label = status.to_string();
        self.revision.fetch_add(1, Ordering::Relaxed);
    }
}

#[cfg(unix)]
struct MenuState {
    inner: Arc<MenuInner>,
}

#[cfg(unix)]
impl MenuState {
    fn new(status: &str) -> (MenuState, Arc<MenuInner>) {
        let inner = Arc::new(MenuInner {
            revision: AtomicU32::new(0),
            items: Mutex::new([
                ItemProps { visible: true, enabled: false, label: "Basalt Manager".into(), kind: "standard".into() },
                ItemProps { visible: true, enabled: true, label: String::new(), kind: "separator".into() },
                ItemProps { visible: true, enabled: true, label: "Открыть панель".into(), kind: "standard".into() },
                ItemProps { visible: true, enabled: true, label: String::new(), kind: "separator".into() },
                ItemProps { visible: true, enabled: false, label: status.to_string(), kind: "standard".into() },
                ItemProps { visible: true, enabled: true, label: String::new(), kind: "separator".into() },
                ItemProps { visible: true, enabled: true, label: "Выход".into(), kind: "standard".into() },
            ]),
        });
        (MenuState { inner: Arc::clone(&inner) }, inner)
    }
}

/// Полный набор свойств пункта: дефолты клиента + переопределения
/// (Python: item_props). Значения — variants: клиент проверяет тип.
#[cfg(unix)]
#[derive(Clone)]
struct ItemProps {
    visible: bool,
    enabled: bool,
    label: String,
    kind: String, // "standard" | "separator"
}

#[cfg(unix)]
impl ItemProps {
    fn to_map(&self) -> Props {
        let mut m = Props::new();
        m.insert("visible".to_string(), OwnedValue::from(self.visible));
        m.insert("enabled".to_string(), OwnedValue::from(self.enabled));
        m.insert("label".to_string(), owned_str(self.label.clone()));
        m.insert("type".to_string(), owned_str(self.kind.clone()));
        m
    }
}

/// Пункт меню как variant-структура (ia{sv}av) для раскладки: дети у
/// плоского меню пустые.
#[cfg(unix)]
fn child_owned(iid: i32, props: &ItemProps) -> OwnedValue {
    let st = StructureBuilder::new()
        .add_field(iid)
        .add_field(props.to_map())
        .add_field(Vec::<OwnedValue>::new())
        .build()
        .expect("структура из трёх полей не пуста");
    OwnedValue::try_from(Value::Structure(st)).expect("значение — структура")
}

#[cfg(unix)]
#[zbus::interface(name = "com.canonical.dbusmenu")]
impl MenuState {
    /// GetLayout в проводимом формате: дети в av, корень — id 0 с пустыми
    /// свойствами (у GNOME-клиента baseItems уже есть, Plasma свойства
    /// корня не читает). Глубина и propertyNames не важны — меню статично
    /// и плоское, отдаём всё дерево.
    async fn get_layout(
        &self,
        _parent_id: i32,
        _recursion_depth: i32,
        _property_names: Vec<String>,
    ) -> zbus::fdo::Result<(u32, (i32, Props, Vec<OwnedValue>))> {
        let items = self.inner.items.lock().unwrap_or_else(|e| e.into_inner());
        let children: Vec<OwnedValue> = items
            .iter()
            .enumerate()
            .map(|(i, p)| child_owned(i as i32 + 1, p))
            .collect();
        Ok((
            self.inner.revision.load(Ordering::Relaxed),
            (0, Props::new(), children),
        ))
    }

    async fn get_group_properties(
        &self,
        ids: Vec<i32>,
        _property_names: Vec<String>,
    ) -> zbus::fdo::Result<Vec<(i32, Props)>> {
        let items = self.inner.items.lock().unwrap_or_else(|e| e.into_inner());
        // порядок — как у Python: обход ids клиента
        Ok(ids
            .iter()
            .filter_map(|iid| {
                let p = items.get(usize::try_from(*iid - 1).ok()?)?;
                Some((*iid, p.to_map()))
            })
            .collect())
    }

    async fn get_property(&self, id: i32, name: String) -> zbus::fdo::Result<OwnedValue> {
        let items = self.inner.items.lock().unwrap_or_else(|e| e.into_inner());
        let p = usize::try_from(id - 1).ok().and_then(|i| items.get(i));
        Ok(match (p, name.as_str()) {
            (Some(p), "visible") => OwnedValue::from(p.visible),
            (Some(p), "enabled") => OwnedValue::from(p.enabled),
            (Some(p), "label") => owned_str(p.label.clone()),
            (Some(p), "type") => owned_str(p.kind.clone()),
            // неизвестный пункт или свойство — пустая строка (Python: None → "")
            _ => owned_str(String::new()),
        })
    }

    /// Клиент шлёт Event(id, 'clicked', V('i', 0), timestamp);
    /// 'opened'/'closed' (открытие/закрытие меню) — игнорируем.
    async fn event(
        &self,
        id: i32,
        event_id: String,
        _data: OwnedValue,
        _timestamp: u32,
    ) -> zbus::fdo::Result<()> {
        if event_id == "clicked" {
            if id == 3 {
                open_panel();
            } else if id == 7 {
                if crate::window::native() {
                    // нативное окно: команда выхода уйдёт в главный поток
                    // через трубу — окно закроется, main() доделает выход
                    // (Python: _linux_force_quit; SIGTERM до обработчика
                    // при работающем цикле GTK не доходит)
                    crate::window::force_quit();
                } else {
                    // выходим по уже отлаженному пути: SIGTERM себе →
                    // обработчик сигнала → штатная уборка (Python:
                    // os.kill(os.getpid(), signal.SIGTERM))
                    crate::signals::tray_quit();
                }
            }
        }
        Ok(())
    }

    async fn event_group(
        &self,
        _events: Vec<(i32, String, OwnedValue, u32)>,
    ) -> zbus::fdo::Result<Vec<i32>> {
        Ok(Vec::new()) // Python: ([],) — ошибок нет
    }

    /// Меню статично — перезапрос раскладки не нужен; статус приходит
    /// сигналом ItemsPropertiesUpdated (True заставил бы клиента
    /// перегружать раскладку на каждом открытии меню).
    async fn about_to_show(&self, _id: i32) -> zbus::fdo::Result<bool> {
        Ok(false)
    }

    async fn about_to_show_group(&self, _ids: Vec<i32>) -> zbus::fdo::Result<(Vec<i32>, Vec<i32>)> {
        Ok((Vec::new(), Vec::new())) // Python: ([], [])
    }

    // сигналы: emit возвращает zbus::Result (в отличие от методов — fdo::Result)
    #[zbus(signal)]
    async fn layout_updated(
        signal_emitter: &SignalEmitter<'_>,
        revision: u32,
        parent: i32,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn items_properties_updated(
        signal_emitter: &SignalEmitter<'_>,
        updates: Vec<(i32, Props)>,
        removed: Vec<(i32, Vec<String>)>,
    ) -> zbus::Result<()>;
}

// ------------------------------------------------------------------- SNI

/// Кэш IconPixmap: рендерим один раз (Python рендерит на каждый запрос
/// свойства — разница незаметна, но кэш дешевле).
#[cfg(unix)]
static PIXMAPS: OnceLock<Vec<(i32, i32, Vec<u8>)>> = OnceLock::new();

#[cfg(unix)]
struct Sni;

#[cfg(unix)]
#[zbus::interface(name = "org.kde.StatusNotifierItem")]
impl Sni {
    /// Activate: KDE Plasma шлёт по одиночному ЛКМ (ItemIsMenu=False),
    /// GNOME — по двойному; в обоих случаях открываем панель. Прочие
    /// методы на поведение менеджера не влияют — принимаем и игнорируем.
    async fn activate(&self, _x: i32, _y: i32) -> zbus::fdo::Result<()> {
        open_panel();
        Ok(())
    }

    async fn secondary_activate(&self, _x: i32, _y: i32) -> zbus::fdo::Result<()> {
        Ok(())
    }

    async fn x_ayatana_secondary_activate(&self, _timestamp: u32) -> zbus::fdo::Result<()> {
        Ok(())
    }

    async fn provide_xdg_activation_token(&self, _token: String) -> zbus::fdo::Result<()> {
        Ok(())
    }

    async fn scroll(&self, _delta: i32, _orientation: String) -> zbus::fdo::Result<()> {
        Ok(())
    }

    #[zbus(property)]
    fn category(&self) -> &'static str {
        "ApplicationStatus"
    }

    #[zbus(property)]
    fn id(&self) -> &'static str {
        "basalt-manager"
    }

    #[zbus(property)]
    fn title(&self) -> &'static str {
        "Basalt Manager"
    }

    #[zbus(property)]
    fn status(&self) -> &'static str {
        "Active"
    }

    #[zbus(property)]
    fn icon_name(&self) -> &'static str {
        ""
    }

    #[zbus(property)]
    fn icon_theme_path(&self) -> &'static str {
        ""
    }

    /// Проводимый порядок пикселей — A, R, G, B (сетевой порядок байт по
    /// спецификации SNI): GNOME конвертирует обратно через argbToRgba
    /// (pixmapsUtils.js), Plasma — ntohl + QImage::Format_ARGB32
    /// (statusnotifieritemsource.cpp).
    #[zbus(property)]
    fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        PIXMAPS
            .get_or_init(|| {
                vec![
                    (24, 24, to_argb(&render_icon(24))),
                    (48, 48, to_argb(&render_icon(48))),
                ]
            })
            .clone()
    }

    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn menu(&self) -> ObjectPath<'static> {
        ObjectPath::from_static_str("/MenuBar").expect("путь корректен")
    }
}

// ------------------------------------------------------- рендер иконки
// Порт Python-овских _render_icon/_hex_points/_inside/_lerp3/_to_argb:
// алгоритм один в один (суперсэмплинг 2×2, гексагональные кольца,
// градиент ember), округление — banker's rounding как round() в Python.
// Общий для обеих ОС: Unix-трей отдаёт ARGB-байты SNI, Windows-трей (W3)
// собирает из тех же байт ICO (build_icon).

const SIDE: f64 = 8.1; // сторона гексагона из svg
const MARK_RING: [((f64, f64), (u8, u8, u8)); 6] = [
    ((47.585, 32.0), (44, 53, 62)),
    ((39.795, 45.5), (34, 42, 49)),
    ((24.205, 45.5), (44, 53, 62)),
    ((16.415, 32.0), (34, 42, 49)),
    ((24.205, 18.5), (58, 69, 80)),
    ((39.795, 18.5), (44, 53, 62)),
];
const MARK_CENTER: (f64, f64) = (32.0, 32.0); // гексагон с градиентом ember
const EMBER: [(u8, u8, u8); 3] = [(255, 197, 102), (242, 102, 43), (201, 70, 28)];

/// Шесть вершин правильного «остриём кверху» гексагона с центром (cx, cy).
fn hex_points(cx: f64, cy: f64) -> [(f64, f64); 6] {
    let w = SIDE * 3.0f64.sqrt() / 2.0;
    [
        (cx, cy - SIDE),
        (cx + w, cy - SIDE / 2.0),
        (cx + w, cy + SIDE / 2.0),
        (cx, cy + SIDE),
        (cx - w, cy + SIDE / 2.0),
        (cx - w, cy - SIDE / 2.0),
    ]
}

/// Точка внутри выпуклого многоугольника (трассировка лучом вправо).
fn inside(px: f64, py: f64, pts: &[(f64, f64)]) -> bool {
    let mut inside = false;
    let mut j = pts.len() - 1;
    for i in 0..pts.len() {
        let (xi, yi) = pts[i];
        let (xj, yj) = pts[j];
        if (yi > py) != (yj > py) && px < (xj - xi) * (py - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// round() в Python — «banker's rounding»: половинки на чётное.
fn py_round(x: f64) -> f64 {
    let f = x.floor();
    let frac = x - f;
    if frac > 0.5 {
        f + 1.0
    } else if frac < 0.5 {
        f
    } else if (f as i64) % 2 == 0 {
        f
    } else {
        f + 1.0
    }
}

fn lerp3(a: (u8, u8, u8), b: (u8, u8, u8), t: f64) -> (u8, u8, u8) {
    (
        py_round(a.0 as f64 + (b.0 as f64 - a.0 as f64) * t) as u8,
        py_round(a.1 as f64 + (b.1 as f64 - a.1 as f64) * t) as u8,
        py_round(a.2 as f64 + (b.2 as f64 - a.2 as f64) * t) as u8,
    )
}

/// Рендерит логотип заданного размера в RGBA-пиксели (суперсэмплинг 2×2 —
/// сглаживание краёв); результат — size*size*4 байт.
pub(crate) fn render_icon(size: usize) -> Vec<u8> {
    let ss = 2usize; // суперсэмплинг 2×2
    let bw = size * ss;
    let bh = size * ss;
    let k = 64.0 / bw as f64; // масштаб поля 64×64 в пиксели
    let ring: [(Vec<(f64, f64)>, (u8, u8, u8)); 6] = std::array::from_fn(|i| {
        let ((cx, cy), col) = MARK_RING[i];
        (hex_points(cx, cy).to_vec(), col)
    });
    let center = hex_points(MARK_CENTER.0, MARK_CENTER.1);
    // bbox центрального гексагона — по нему считаем параметр градиента
    let xs: Vec<f64> = center.iter().map(|p| p.0).collect();
    let ys: Vec<f64> = center.iter().map(|p| p.1).collect();
    let (x0, x1) = (xs.iter().cloned().fold(f64::INFINITY, f64::min), xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max));
    let (y0, y1) = (ys.iter().cloned().fold(f64::INFINITY, f64::min), ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max));
    let mut buf = vec![0u8; bw * bh * 4];
    for y in 0..bh {
        let vy = (y as f64 + 0.5) * k;
        for x in 0..bw {
            let vx = (x as f64 + 0.5) * k;
            // скруглённый прямоугольник фона
            let dx = (14.0 - vx).max(0.0).max(vx - (64.0 - 14.0));
            let dy = (14.0 - vy).max(0.0).max(vy - (64.0 - 14.0));
            if dx * dx + dy * dy > 14.0 * 14.0 {
                continue;
            }
            let mut col = (14u8, 17u8, 20u8); // #0E1114
            for (pts, c) in &ring {
                if inside(vx, vy, pts) {
                    col = *c;
                }
            }
            if inside(vx, vy, &center) {
                let mut t = ((vx - x0) / (x1 - x0).max(1e-6)
                    + (vy - y0) / (y1 - y0).max(1e-6))
                    / 2.0;
                t = t.min(1.0).max(0.0);
                col = if t < 0.55 {
                    lerp3(EMBER[0], EMBER[1], t / 0.55)
                } else {
                    lerp3(EMBER[1], EMBER[2], (t - 0.55) / 0.45)
                };
            }
            let i = (y * bw + x) * 4;
            buf[i] = col.0;
            buf[i + 1] = col.1;
            buf[i + 2] = col.2;
            buf[i + 3] = 255;
        }
    }
    // даунсемплинг ss×ss → итоговый размер
    let mut out = vec![0u8; size * size * 4];
    let n = (ss * ss) as u32;
    for oy in 0..size {
        for ox in 0..size {
            let (mut rs, mut gs, mut bs, mut als) = (0u32, 0u32, 0u32, 0u32);
            for sy in 0..ss {
                let base = ((oy * ss + sy) * bw + ox * ss) * 4;
                for sx in 0..ss {
                    let i = base + sx * 4;
                    rs += buf[i] as u32;
                    gs += buf[i + 1] as u32;
                    bs += buf[i + 2] as u32;
                    als += buf[i + 3] as u32;
                }
            }
            let j = (oy * size + ox) * 4;
            out[j] = (rs / n) as u8;
            out[j + 1] = (gs / n) as u8;
            out[j + 2] = (bs / n) as u8;
            out[j + 3] = (als / n) as u8;
        }
    }
    out
}

/// RGBA → байты в проводимом для SNI IconPixmap порядке: на пиксель
/// A, R, G, B (сетевой порядок байт по спецификации SNI).
#[cfg(unix)]
fn to_argb(rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    for c in rgba.chunks(4) {
        out.extend_from_slice(&[c[3], c[0], c[1], c[2]]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn иконка_совпадает_с_python() {
        // эталон: Python _render_icon (замерен при переносе партии 8):
        // сумма всех байт и контрольные пиксели
        let i24 = render_icon(24);
        assert_eq!(i24.len(), 24 * 24 * 4);
        assert_eq!(i24.iter().map(|&b| b as u32).sum::<u32>(), 192132);
        // угол — прозрачный, центр — ember, край — фон #0E1114
        assert_eq!(&i24[0..4], &[0, 0, 0, 0]);
        let c = (12 * 24 + 12) * 4;
        assert_eq!(&i24[c..c + 4], &[238, 99, 42, 255]);
        let e = (12 * 24 + 2) * 4;
        assert_eq!(&i24[e..e + 4], &[14, 17, 20, 255]);
        assert_eq!(&i24[(23 * 24 + 23) * 4..(23 * 24 + 23) * 4 + 4], &[0, 0, 0, 0]);

        let i48 = render_icon(48);
        assert_eq!(i48.len(), 48 * 48 * 4);
        assert_eq!(i48.iter().map(|&b| b as u32).sum::<u32>(), 772033);
        assert_eq!(&i48[0..4], &[0, 0, 0, 0]);
        let c48 = (12 * 48 + 12) * 4;
        assert_eq!(&i48[c48..c48 + 4], &[14, 17, 20, 255]);
        let e48 = (23 * 48 + 23) * 4;
        assert_eq!(&i48[e48..e48 + 4], &[244, 118, 53, 255]);
    }

    #[test]
    fn png_энкодер_структура() {
        // PNG-энкодер build_png: сигнатура (без неё glycin/GDK файл отвергают —
        // так и было до W9: иконка Windows-трея молча падала на IDI_APPLICATION),
        // IHDR с размерами, финальный чанк IEND
        let rgba = vec![0u8; 4 * 4 * 4];
        let png = build_png(4, &rgba);
        assert_eq!(&png[0..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
                  "сигнатура PNG");
        // IHDR: длина 13, тип, ширина/высота (4×4), глубина 8, цвет 6
        assert_eq!(&png[8..12], &(13u32).to_be_bytes());
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(&png[16..20], &(4u32).to_be_bytes()); // ширина
        assert_eq!(&png[20..24], &(4u32).to_be_bytes()); // высота
        assert_eq!(png[24], 8); // глубина
        assert_eq!(png[25], 6); // цвет RGBA
        // хвост: IEND (длина 0 + тип + CRC)
        let tail = &png[png.len() - 12..];
        assert_eq!(&tail[0..4], &(0u32).to_be_bytes());
        assert_eq!(&tail[4..8], b"IEND");
        // CRC IEND — константа PNG-спека (0xAE426082)
        assert_eq!(&tail[8..12], &[0xAE, 0x42, 0x60, 0x82]);
    }

    #[test]
    fn округление_как_round_в_python() {
        // banker's rounding: половинки на чётное
        assert_eq!(py_round(0.5), 0.0);
        assert_eq!(py_round(1.5), 2.0);
        assert_eq!(py_round(2.5), 2.0);
        assert_eq!(py_round(3.5), 4.0);
        assert_eq!(py_round(2.4), 2.0);
        assert_eq!(py_round(2.6), 3.0);
        assert_eq!(lerp3((0, 0, 0), (100, 100, 100), 0.5), (50, 50, 50));
        // 1 + 0.25 = 1.25 → 1; 2 + 0.5 = 2.5 → 2 (на чётное); 3 + 0.75 = 3.75 → 4
        assert_eq!(lerp3((1, 2, 3), (2, 4, 6), 0.25), (1, 2, 4));
    }

    #[cfg(unix)]
    #[test]
    fn argb_перестановка() {
        // RGBA → A,R,G,B по пикселю
        assert_eq!(to_argb(&[1, 2, 3, 4, 5, 6, 7, 8]), &[4, 1, 2, 3, 8, 5, 6, 7]);
    }

    #[cfg(unix)]
    #[test]
    fn меню_семь_пунктов() {
        let (menu, inner) = MenuState::new("Сервер Basalt: не запущен");
        let items = inner.items.lock().unwrap();
        assert_eq!(items[0].label, "Basalt Manager");
        assert!(!items[0].enabled);
        assert_eq!(items[1].kind, "separator");
        assert_eq!(items[2].label, "Открыть панель");
        assert_eq!(items[4].label, "Сервер Basalt: не запущен");
        assert!(!items[4].enabled);
        assert_eq!(items[6].label, "Выход");
        drop(items);
        // смена статуса двигает ревизию (Python: rev += 1)
        inner.set_status_label("Сервер Basalt: запущен");
        assert_eq!(inner.revision.load(Ordering::Relaxed), 1);
        assert_eq!(menu.inner.items.lock().unwrap()[4].label, "Сервер Basalt: запущен");
    }
}
