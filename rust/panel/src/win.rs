//! Win32 FFI для Windows-ветки (партия W2): реестр, память, счётчики ЦП,
//! процессы, диск. Python делает то же самое через ctypes (winreg/kernel32) —
//! сигнатуры и семантика идентичны: MEMORYSTATUSEX, GetSystemTimes,
//! OpenProcess + STILL_ACTIVE (259), GetDiskFreeSpaceExW.
//!
//! Модуль существует только под целью x86_64-pc-windows-gnu: в main.rs он
//! объявлен как `#[cfg(windows)] mod win;`.

use std::ffi::c_void;
use std::path::Path;

// ------------------------------------------------------------------ реестр

/// HKEY — 32-битный дескриптор, знаково расширенный до 64 (как в Python:
/// winreg.HKEY_LOCAL_MACHINE == -2147483646).
pub type HKEY = isize;
pub const HKEY_LOCAL_MACHINE: HKEY = 0x8000_0002u32 as i32 as isize;
pub const HKEY_CURRENT_USER: HKEY = 0x8000_0001u32 as i32 as isize;

const KEY_READ: u32 = 0x20019;
/// KEY_SET_VALUE — запись/удаление значения реестра.
const KEY_SET_VALUE: u32 = 0x20006;
/// KEY_WOW64_64KEY — 64-битное представление ключа (W2: для 32-битного
/// представления HKLM\Software есть отдельный literal-путь WOW6432Node).
const KEY_WOW64_64KEY: u32 = 0x100;
const ERROR_SUCCESS: u32 = 0;
/// REG_SZ — строковое значение реестра.
const REG_SZ: u32 = 1;

/// UTF-16 строка с NUL на конце (Win32-строки широкие).
pub(crate) fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Чтение строкового значения REG_SZ (Python: `winreg.QueryValueEx(k, name)[0]`
/// и `.strip()`). None — ключа/значения нет (исключение в Python → фолбэк
/// вызывающего).
pub(crate) fn reg_str(root: HKEY, sub: &str, value: &str) -> Option<String> {
    let sub_w = utf16(sub);
    let val_w = utf16(value);
    let mut key: HKEY = 0;
    let rc = unsafe { RegOpenKeyExW(root, sub_w.as_ptr(), 0, KEY_READ, &mut key) };
    if rc != ERROR_SUCCESS || key == 0 {
        return None;
    }
    let out = unsafe {
        // первый вызов: размер в lpcbData, буфер — null
        let mut size: u32 = 0;
        let mut type_: u32 = 0;
        let rc1 = RegQueryValueExW(
            key, val_w.as_ptr(), std::ptr::null_mut(), &mut type_, std::ptr::null_mut(), &mut size,
        );
        if rc1 != ERROR_SUCCESS || type_ != REG_SZ || size == 0 {
            RegCloseKey(key);
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        let rc2 = RegQueryValueExW(
            key, val_w.as_ptr(), std::ptr::null_mut(), &mut type_, buf.as_mut_ptr(), &mut size,
        );
        RegCloseKey(key);
        if rc2 != ERROR_SUCCESS {
            return None;
        }
        // UTF-16 → String; хвостовой NUL — не часть строки
        let units: Vec<u16> = buf
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
        // Python: str(QueryValueEx(...)[0]).strip()
        String::from_utf16_lossy(&units[..end]).trim().to_string()
    };
    Some(out)
}

/// Чтение DWORD-значения (Python: `winreg.QueryValueEx` — тип для вызывающего
/// не важен; у .NET-ветки «Release» тип REG_DWORD). None — ключа/значения нет.
pub(crate) fn reg_dword(root: HKEY, sub: &str, value: &str) -> Option<u32> {
    let sub_w = utf16(sub);
    let val_w = utf16(value);
    let mut key: HKEY = 0;
    let rc = unsafe { RegOpenKeyExW(root, sub_w.as_ptr(), 0, KEY_READ, &mut key) };
    if rc != ERROR_SUCCESS || key == 0 {
        return None;
    }
    let mut size: u32 = 4;
    let mut data: u32 = 0;
    let mut type_: u32 = 0;
    let rc = unsafe {
        RegQueryValueExW(
            key, val_w.as_ptr(), std::ptr::null_mut(), &mut type_,
            &mut data as *mut u32 as *mut u8, &mut size,
        )
    };
    unsafe { RegCloseKey(key) };
    if rc != ERROR_SUCCESS || size < 4 {
        return None;
    }
    Some(data)
}

/// Существует ли ключ (Python: `winreg.OpenKey(root, sub)` — исключение
/// OSError означает «ключа нет», цикл вариантов идёт дальше).
pub(crate) fn reg_key_exists(root: HKEY, sub: &str) -> bool {
    let sub_w = utf16(sub);
    let mut key: HKEY = 0;
    let rc = unsafe { RegOpenKeyExW(root, sub_w.as_ptr(), 0, KEY_READ, &mut key) };
    if rc == ERROR_SUCCESS && key != 0 {
        unsafe { RegCloseKey(key) };
        true
    } else {
        false
    }
}

/// Удаляет ключ (Python: `winreg.DeleteKey(root, sub)` — на 64-битном
/// Python это RegDeleteKeyExW с KEY_WOW64_64KEY). False — ключа нет или
/// удалить нельзя (Python: OSError → pass).
pub(crate) fn reg_delete_key(root: HKEY, sub: &str) -> bool {
    let sub_w = utf16(sub);
    let rc =
        unsafe { RegDeleteKeyExW(root, sub_w.as_ptr(), KEY_WOW64_64KEY, std::ptr::null_mut()) };
    rc == ERROR_SUCCESS
}

/// Удаляет строковое значение из ключа (Python: OpenKey с KEY_SET_VALUE +
/// `winreg.DeleteValue`). False — ключа или значения нет (OSError → False).
pub(crate) fn reg_delete_value(root: HKEY, sub: &str, value: &str) -> bool {
    let sub_w = utf16(sub);
    let val_w = utf16(value);
    let mut key: HKEY = 0;
    let rc = unsafe { RegOpenKeyExW(root, sub_w.as_ptr(), 0, KEY_SET_VALUE, &mut key) };
    if rc != ERROR_SUCCESS || key == 0 {
        return false;
    }
    let ok = unsafe { RegDeleteValueW(key, val_w.as_ptr()) == ERROR_SUCCESS };
    unsafe { RegCloseKey(key) };
    ok
}

unsafe extern "system" {
    fn RegOpenKeyExW(
        h_key: HKEY,
        sub_key: *const u16,
        options: u32,
        desired: u32,
        result: *mut HKEY,
    ) -> u32;
    fn RegQueryValueExW(
        h_key: HKEY,
        value: *const u16,
        reserved: *mut u32,
        data_type: *mut u32,
        data: *mut u8,
        data_size: *mut u32,
    ) -> u32;
    fn RegSetValueExW(
        h_key: HKEY,
        value_name: *const u16,
        reserved: u32,
        data_type: u32,
        data: *const u8,
        data_size: u32,
    ) -> u32;
    fn RegCloseKey(h_key: HKEY) -> u32;
    fn RegDeleteKeyExW(h_key: HKEY, sub_key: *const u16, options: u32, reserved: *mut c_void) -> u32;
    fn RegDeleteValueW(h_key: HKEY, value: *const u16) -> u32;
}

// ------------------------------------------------- диалоги и повышение (W4)

/// Запущены ли с правами администратора (Python:
/// `ctypes.windll.shell32.IsUserAnAdmin()`, исключение → False).
pub(crate) fn is_user_admin() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}

/// Модальное окно MessageBoxW: «\n» заменяется на «\r\n» (Win32-разрыв
/// строк; tkinter делает то же самое автоматически). Возвращает код
/// кнопки: IDYES (6) / IDNO (2) / IDCANCEL (2) / IDOK (1) и т.д.
pub(crate) fn message_box(flags: u32, title: &str, text: &str) -> i32 {
    let title_w = utf16(title);
    let text_w = utf16(&text.replace('\n', "\r\n"));
    unsafe { MessageBoxW(0, text_w.as_ptr(), title_w.as_ptr(), flags) }
}

/// ShellExecuteW (shell32): системный запуск файла/URL с операцией
/// («open», «runas»…). Код возврата > 32 — успех (семантика Win32).
pub(crate) fn shell_execute(operation: &str, file: &str, params: &str, directory: Option<&str>, show: i32) -> isize {
    let op_w = utf16(operation);
    let file_w = utf16(file);
    let params_w = utf16(params);
    let dir_w;
    let dir_ptr = match directory {
        Some(d) => {
            dir_w = utf16(d);
            dir_w.as_ptr()
        }
        None => std::ptr::null(),
    };
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op_w.as_ptr(),
            file_w.as_ptr(),
            params_w.as_ptr(),
            dir_ptr,
            show,
        )
    }
}

/// Перезапуск себя с правами администратора (запрос UAC) — Python:
/// `ShellExecuteW(None, "runas", exe, params, None, SW_SHOWNORMAL) > 32`.
pub(crate) fn shell_execute_runas(exe: &str, params: &str) -> bool {
    shell_execute("runas", exe, params, None, 1) > 32 // 1 = SW_SHOWNORMAL
}

#[link(name = "user32")]
unsafe extern "system" {
    fn MessageBoxW(hwnd: isize, text: *const u16, caption: *const u16, flags: u32) -> i32;
    fn SendMessageTimeoutW(
        hwnd: isize,
        msg: u32,
        wparam: isize,
        lparam: isize,
        flags: u32,
        timeout: u32,
        result: *mut isize,
    ) -> isize;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn IsUserAnAdmin() -> i32;
    fn ShellExecuteW(
        hwnd: *mut c_void,
        operation: *const u16,
        file: *const u16,
        params: *const u16,
        directory: *const u16,
        show: i32,
    ) -> isize;
}

// ------------------------------------------------------- память и счётчики

/// MEMORYSTATUSEX — структура GlobalMemoryStatusEx (поля как у Python).
#[repr(C)]
pub struct MemoryStatusEx {
    pub dw_length: u32,
    pub dw_memory_load: u32,
    pub ull_total_phys: u64,
    pub ull_avail_phys: u64,
    pub ull_total_page_file: u64,
    pub ull_avail_page_file: u64,
    pub ull_total_virtual: u64,
    pub ull_avail_virtual: u64,
    pub ull_avail_extended_virtual: u64,
}

/// (всего байт, свободно байт) — GlobalMemoryStatusEx. Python ошибки не
/// проверяет: при сбое в структуре нули — тот же ответ (0, 0).
pub(crate) fn mem_status() -> (u64, u64) {
    let mut m = MemoryStatusEx {
        dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
        dw_memory_load: 0,
        ull_total_phys: 0,
        ull_avail_phys: 0,
        ull_total_page_file: 0,
        ull_avail_page_file: 0,
        ull_total_virtual: 0,
        ull_avail_virtual: 0,
        ull_avail_extended_virtual: 0,
    };
    if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 {
        return (0, 0);
    }
    (m.ull_total_phys, m.ull_avail_phys)
}

/// (idle, kernel, user) — GetSystemTimes (Python: cpu_percent IS_WIN).
pub(crate) fn system_times() -> Option<(u64, u64, u64)> {
    let (mut idle, mut kern, mut user) = (0u64, 0u64, 0u64);
    if unsafe { GetSystemTimes(&mut idle, &mut kern, &mut user) } == 0 {
        return None;
    }
    Some((idle, kern, user))
}

/// SYSTEM_INFO — раскладка полей x64 (DWORD_PTR — 8 байт).
#[repr(C)]
struct SystemInfo {
    w_processor_architecture: u16,
    w_reserved: u16,
    dw_page_size: u32,
    lp_minimum_application_address: *mut c_void,
    lp_maximum_application_address: *mut c_void,
    dw_active_processor_mask: usize,
    dw_number_of_processors: u32,
    dw_processor_type: u32,
    dw_allocation_granularity: u32,
    w_processor_level: u16,
    w_processor_revision: u16,
}

/// Логических процессоров — GetSystemInfo (Python: `os.cpu_count()`).
pub(crate) fn logical_cpus() -> usize {
    let mut info = SystemInfo {
        w_processor_architecture: 0, w_reserved: 0, dw_page_size: 0,
        lp_minimum_application_address: std::ptr::null_mut(),
        lp_maximum_application_address: std::ptr::null_mut(),
        dw_active_processor_mask: 0, dw_number_of_processors: 0,
        dw_processor_type: 0, dw_allocation_granularity: 0,
        w_processor_level: 0, w_processor_revision: 0,
    };
    unsafe { GetSystemInfo(&mut info) };
    info.dw_number_of_processors as usize
}

unsafe extern "system" {
    fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> i32;
    fn GetSystemTimes(idle: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
    fn GetSystemInfo(info: *mut SystemInfo);
}

// ---------------------------------------------------------------- процессы

/// Жив ли процесс (Python: `_win_pid_alive`): OpenProcess с
/// PROCESS_QUERY_LIMITED_INFORMATION (0x1000) + GetExitCodeProcess ==
/// STILL_ACTIVE (259). `kill(pid, 0)` на Windows УБИВАЕТ процесс — не годится.
pub(crate) fn pid_alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    let handle = unsafe { OpenProcess(0x1000, 0, pid as u32) };
    if handle.is_null() {
        return false;
    }
    let mut code: u32 = 0;
    let ok = unsafe { GetExitCodeProcess(handle, &mut code) };
    unsafe { CloseHandle(handle) };
    ok != 0 && code == 259
}

/// Полный путь образа процесса (QueryFullProcessImageNameW) — для сверки
/// «тот ли это процесс» перед kill (PID из маркера мог устареть и быть
/// переиспользованным чужим процессом). None — прочитать не удалось
/// (процесс мёртв или прав не хватает).
pub(crate) fn process_image(pid: i32) -> Option<String> {
    if pid <= 0 {
        return None;
    }
    let handle = unsafe { OpenProcess(0x1000, 0, pid as u32) }; // PROCESS_QUERY_LIMITED_INFORMATION
    if handle.is_null() {
        return None;
    }
    let mut buf = vec![0u16; 512];
    let mut size: u32 = 512;
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size) };
    unsafe { CloseHandle(handle) };
    if ok == 0 || size == 0 {
        return None;
    }
    let units: Vec<u16> = buf[..size as usize].iter().copied().collect();
    Some(String::from_utf16_lossy(&units))
}

unsafe extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
    fn GetExitCodeProcess(handle: *mut c_void, code: *mut u32) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
    fn QueryFullProcessImageNameW(handle: *mut c_void, flags: u32, name: *mut u16, size: *mut u32) -> i32;
}

// -------------------------------------------------------------------- диск

/// Диск (total, used, free) — GetDiskFreeSpaceExW. Python: shutil.disk_usage
/// поверх os.statvfs: total — весь объём, used = total − free, free —
/// доступное вызывающему.
pub(crate) fn disk_usage(path: &Path) -> Option<(u64, u64, u64)> {
    let w = utf16(&path.to_string_lossy());
    let mut free_avail = 0u64;
    let mut total = 0u64;
    let mut total_free = 0u64;
    if unsafe {
        GetDiskFreeSpaceExW(w.as_ptr(), &mut free_avail, &mut total, &mut total_free)
    } == 0
    {
        return None;
    }
    Some((total, total.saturating_sub(total_free), free_avail))
}

unsafe extern "system" {
    fn GetDiskFreeSpaceExW(
        dir: *const u16,
        free_avail_to_caller: *mut u64,
        total_number_of_bytes: *mut u64,
        total_number_of_free_bytes: *mut u64,
    ) -> i32;
}

// ------------------------------------------------------- один экземпляр (W10)

/// Именованный мьютекс одного экземпляра: держим до выхода процесса (ядро
/// освободит его при завершении/падении). Python: `_SINGLE_INSTANCE_MUTEX`.
static SINGLE_MUTEX: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Windows: захватить именованный мьютекс `Local\BasaltManager-<16 hex>`
/// (Python: `_acquire_single_instance`). False — в этом сеансе уже работает
/// другой экземпляр с тем же каталогом состояния. Мьютекс — надёжная основа
/// single-instance: ядро само освобождает его при завершении/падении процесса,
/// он не зависит от маркера manager.json и от скорости HTTP-эндпоинтов.
///
/// Имя — как у Python: `sha256(normcase(abspath(STATE_DIR)))[:16]`, в пределах
/// сеанса пользователя (префикс `Local\`), но своё для каждого каталога
/// состояния (тесты с BASALT_MANAGER_STATE_DIR не мешают друг другу).
pub fn acquire_single_instance(state_dir: &Path) -> bool {
    use std::sync::atomic::Ordering;
    // Python: os.path.normcase(os.path.abspath(str(STATE_DIR))) — на Windows
    // normcase приводит путь к нижнему регистру
    let key = state_dir.to_string_lossy().to_lowercase();
    let digest = crate::sha::hex(&crate::sha::sha256(key.as_bytes()));
    let name = format!("Local\\BasaltManager-{}", &digest[..16]);
    let name_w = utf16(&name);
    let handle = unsafe { CreateMutexW(std::ptr::null_mut(), 0, name_w.as_ptr()) };
    if handle.is_null() {
        return true; // не удалось создать — не блокируем запуск
    }
    if unsafe { GetLastError() } == 183 {
        // ERROR_ALREADY_EXISTS
        unsafe { CloseHandle(handle) };
        return false;
    }
    SINGLE_MUTEX.store(handle as isize, Ordering::Relaxed); // держим до выхода
    true
}

/// Разрешить уже работающему менеджеру (pid) вывести окно на передний план:
/// без этого Windows может лишь мигнуть его кнопкой на панели задач
/// (Python: `_allow_set_foreground`).
pub fn allow_set_foreground(pid: i64) {
    if pid <= 0 {
        return;
    }
    unsafe { AllowSetForegroundWindow(pid as u32) };
}

unsafe extern "system" {
    fn CreateMutexW(
        mutex_attributes: *mut c_void,
        initially_owned: i32,
        name: *const u16,
    ) -> *mut c_void;
    fn GetLastError() -> u32;
    fn AllowSetForegroundWindow(dw_process_id: u32) -> i32;
}

// --------------------------------------------------------- версия ОС (W11)

/// OSVERSIONINFOW для RtlGetVersion: нужны только поля версии.
#[repr(C)]
struct OsVersionInfoW {
    dw_os_version_info_size: u32,
    dw_major_version: u32,
    dw_minor_version: u32,
    dw_build_number: u32,
    dw_platform_id: u32,
    sz_csd_version: [u16; 128],
}

/// Реальные (major, minor, build) системы через RtlGetVersion (ntdll).
/// Реестру (ProductName/CurrentVersion) доверять нельзя: значения могут
/// устареть или быть подделаны — на настоящей Windows 11 там может лежать
/// «Windows 10 Pro» / «6.3». RtlGetVersion читает данные ядра, им не
/// манипулируют. (0, 0, 0) — вызов не удался.
pub(crate) fn rtl_version() -> (u32, u32, u32) {
    let mut info = OsVersionInfoW {
        dw_os_version_info_size: std::mem::size_of::<OsVersionInfoW>() as u32,
        dw_major_version: 0,
        dw_minor_version: 0,
        dw_build_number: 0,
        dw_platform_id: 0,
        sz_csd_version: [0; 128],
    };
    let rc = unsafe { RtlGetVersion(&mut info) };
    if rc != 0 {
        return (0, 0, 0);
    }
    (
        info.dw_major_version,
        info.dw_minor_version,
        info.dw_build_number,
    )
}

unsafe extern "system" {
    fn RtlGetVersion(info: *mut OsVersionInfoW) -> u32; // ntdll; 0 = STATUS_SUCCESS
}

// ------------------------------------------------------- кодировка консоли

/// Перевести консоль на UTF-8 (65001): иначе русский текст отчётов (println!
/// пишет UTF-8) в консоли с CP866/CP1251 показывается кракозябрами. Консоли
/// нет (GUI-запуск) — вызовы просто завершаются ошибкой, игнорируем.
pub fn set_console_utf8() {
    unsafe {
        SetConsoleOutputCP(65001);
        SetConsoleCP(65001);
    }
}

unsafe extern "system" {
    fn SetConsoleOutputCP(code: u32) -> i32;
    fn SetConsoleCP(code: u32) -> i32;
}

// ------------------------------------------------------- скорости диска (PDH)

// typeperf с английскими именами счётчиков на локализованных Windows не
// работает (счётчики названы на языке системы) — Python-овский
// `_win_disk_speeds` на русских системах всегда получал (0, 0). PDH с
// PdhAddEnglishCounterW принимает английские имена на любой локали: это
// внутрипроцессный вызов без дочернего процесса и без разбора текста.
//
// pdh.dll грузим динамически (LoadLibraryA + GetProcAddress — как
// ChangeWindowMessageFilterEx в tray.rs): тулчейн windows-gnu не поставляет
// импорт-библиотеку pdh, а сам pdh.dll есть во всех Windows начиная с Vista.

/// PDH_FMT_COUNTERVALUE: CStatus (DWORD), затем объединение с doubleVal
/// (выровнено по 8 байт — padding обязателен).
#[repr(C)]
struct PdhFmtCounterValue {
    c_status: u32,
    _pad: u32,
    double_val: f64,
}

unsafe extern "system" {
    fn LoadLibraryA(name: *const i8) -> isize;
    fn GetProcAddress(module: isize, proc_name: *const i8) -> *mut c_void;
}

/// Указатели на функции PDH (загружаются один раз; если pdh.dll недоступна —
/// скорости диска просто (0, 0), как при неудачной инициализации запроса).
struct PdhApi {
    open: unsafe extern "system" fn(*const c_void, usize, *mut usize) -> i32,
    add_english: unsafe extern "system" fn(usize, *const u16, usize, *mut usize) -> i32,
    collect: unsafe extern "system" fn(usize) -> i32,
    formatted: unsafe extern "system" fn(usize, u32, *mut u32, *mut PdhFmtCounterValue) -> i32,
    close: unsafe extern "system" fn(usize) -> i32,
}

fn pdh_api() -> Option<&'static PdhApi> {
    static API: std::sync::OnceLock<Option<PdhApi>> = std::sync::OnceLock::new();
    API.get_or_init(|| unsafe {
        let lib = LoadLibraryA(b"pdh.dll\0".as_ptr() as *const i8);
        if lib == 0 {
            return None;
        }
        let addr = |name: &[u8]| GetProcAddress(lib, name.as_ptr() as *const i8);
        let (open, add, coll, fmt, cls) = (
            addr(b"PdhOpenQueryW\0"),
            addr(b"PdhAddEnglishCounterW\0"),
            addr(b"PdhCollectQueryData\0"),
            addr(b"PdhGetFormattedCounterValue\0"),
            addr(b"PdhCloseQuery\0"),
        );
        // любой функции нет — библиотека считается непригодной (скорости (0, 0))
        if open.is_null() || add.is_null() || coll.is_null() || fmt.is_null() || cls.is_null() {
            return None;
        }
        Some(PdhApi {
            open: std::mem::transmute(open),
            add_english: std::mem::transmute(add),
            collect: std::mem::transmute(coll),
            formatted: std::mem::transmute(fmt),
            close: std::mem::transmute(cls),
        })
    })
    .as_ref()
}

/// Формат «double» (токенов/байт в секунду — как PDH_FMT_DOUBLE).
const PDH_FMT_DOUBLE: u32 = 0x0000_0200;

struct PdhCounters {
    query: usize,
    read: usize,
    write: usize,
}

fn pdh_counters() -> &'static std::sync::Mutex<Option<PdhCounters>> {
    static C: std::sync::OnceLock<std::sync::Mutex<Option<PdhCounters>>> =
        std::sync::OnceLock::new();
    C.get_or_init(|| std::sync::Mutex::new(None))
}

fn pdh_add(api: &PdhApi, query: usize, path: &str, out: &mut usize) -> bool {
    let w = utf16(path);
    unsafe { (api.add_english)(query, w.as_ptr(), 0, out) == 0 }
}

fn pdh_read(api: &PdhApi, counter: usize) -> f64 {
    let mut v = PdhFmtCounterValue { c_status: 0, _pad: 0, double_val: 0.0 };
    let mut dtype: u32 = 0;
    let rc = unsafe { (api.formatted)(counter, PDH_FMT_DOUBLE, &mut dtype, &mut v) };
    if rc != 0 || v.c_status != 0 {
        return 0.0;
    }
    v.double_val
}

/// Скорости чтения/записи диска (MiB/s, деление на 1e6 — как в Python).
///
/// При первом вызове создаётся запрос PDH и один раз собирается проба:
/// скорость считается по разнице двух проб, поэтому первый снимок даёт
/// (0, 0), а настоящий — со второго (снимки делаются каждые ~2 с). При
/// неудаче — (0, 0); неудачная инициализация повторяется на следующем
/// снимке (дешёво: отказ приходит сразу).
pub(crate) fn win_disk_speeds_pdh() -> (f64, f64) {
    let Some(api) = pdh_api() else {
        return (0.0, 0.0);
    };
    let mut guard = pdh_counters().lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        let mut query: usize = 0;
        let mut read: usize = 0;
        let mut write: usize = 0;
        let ok = unsafe { (api.open)(std::ptr::null(), 0, &mut query) == 0 }
            && pdh_add(api, query, "\\PhysicalDisk(_Total)\\Disk Read Bytes/sec", &mut read)
            && pdh_add(api, query, "\\PhysicalDisk(_Total)\\Disk Write Bytes/sec", &mut write);
        if !ok {
            if query != 0 {
                unsafe { (api.close)(query) };
            }
            return (0.0, 0.0);
        }
        *guard = Some(PdhCounters { query, read, write });
        if let Some(c) = guard.as_ref() {
            unsafe { (api.collect)(c.query) };
        }
        return (0.0, 0.0);
    }
    let (rd, wr) = {
        let c = guard.as_ref().unwrap();
        if unsafe { (api.collect)(c.query) } != 0 {
            return (0.0, 0.0);
        }
        (pdh_read(api, c.read), pdh_read(api, c.write))
    };
    (rd / 1e6, wr / 1e6)
}

// ------------------------------------------------------- PATH пользователя

/// HKCU\Environment\Path как есть (без раскрытия %VAR%) + тип значения.
/// None — нет ключа или значения. Тип нужен для записи обратно: у значения
/// REG_EXPAND_SZ записи с %USERPROFILE%… не должны сломаться.
pub(crate) fn env_path() -> Option<(String, u32)> {
    unsafe {
        let mut key: HKEY = 0;
        let sub = utf16("Environment");
        if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_READ, &mut key) != ERROR_SUCCESS
            || key == 0
        {
            return None;
        }
        let name = utf16("Path");
        let mut vtype: u32 = 0;
        let mut size: u32 = 0;
        let rc = RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null_mut(),
            &mut vtype,
            std::ptr::null_mut(),
            &mut size,
        );
        if rc != ERROR_SUCCESS {
            RegCloseKey(key);
            return None;
        }
        let mut buf = vec![0u16; (size / 2) as usize + 1];
        let rc2 = RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null_mut(),
            &mut vtype,
            buf.as_mut_ptr() as *mut u8,
            &mut size,
        );
        RegCloseKey(key);
        if rc2 != ERROR_SUCCESS {
            return None;
        }
        let units: Vec<u16> = buf.into_iter().take_while(|&u| u != 0).collect();
        Some((String::from_utf16_lossy(&units), vtype))
    }
}

/// Записать HKCU\Environment\Path обратно с тем же типом значения (kind).
pub(crate) fn set_env_path(value: &str, kind: u32) -> bool {
    unsafe {
        let mut key: HKEY = 0;
        let sub = utf16("Environment");
        if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_READ | KEY_SET_VALUE, &mut key)
            != ERROR_SUCCESS
            || key == 0
        {
            return false;
        }
        let name = utf16("Path");
        let w = utf16(value);
        let rc = RegSetValueExW(
            key,
            name.as_ptr(),
            0,
            kind,
            w.as_ptr() as *const u8,
            (w.len() * 2) as u32,
        );
        RegCloseKey(key);
        rc == ERROR_SUCCESS
    }
}

/// Оповестить Explorer и запущенные программы об изменении окружения
/// (WM_SETTINGCHANGE «Environment») — как [Environment]::SetEnvironmentVariable.
pub(crate) fn broadcast_env_change() {
    unsafe {
        let w = utf16("Environment");
        let mut result: isize = 0;
        // HWND_BROADCAST = 0xFFFF; WM_SETTINGCHANGE = 0x1A; SMTO_ABORTIFHUNG = 0x2
        SendMessageTimeoutW(0xFFFF, 0x1A, 0, w.as_ptr() as isize, 0x0002, 5000, &mut result);
    }
}

/// Вырезать каталог из списка PATH (разделитель «;»), сохранив порядок.
/// Сравнение без учёта регистра и хвостовых «\» — та же семантика, что у
/// однострочника install.ps1/install.sh. Возвращает (новый список, что-то
/// удалено). Пустые записи отбрасываются.
pub(crate) fn remove_path_entry(current: &str, dir: &str) -> (String, bool) {
    let norm = |s: &str| s.trim().trim_end_matches(|c: char| c == '\\').to_lowercase();
    let target = norm(dir);
    let mut removed = false;
    let kept: Vec<&str> = current
        .split(';')
        .filter(|p| {
            let t = p.trim();
            if t.is_empty() {
                return false;
            }
            if norm(p) == target {
                removed = true;
                false
            } else {
                true
            }
        })
        .collect();
    (kept.join(";"), removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_entry_removed_case_insensitive() {
        let (new, changed) = remove_path_entry(r"C:\a;C:\Basalt Manager\bin;C:\b", r"C:\basalt manager\BIN");
        assert!(changed);
        assert_eq!(new, r"C:\a;C:\b");
    }

    #[test]
    fn path_entry_absent_unchanged() {
        let (new, changed) = remove_path_entry(r"C:\a;C:\b", r"C:\x");
        assert!(!changed);
        assert_eq!(new, r"C:\a;C:\b");
    }

    #[test]
    fn path_trailing_separator_and_backslash() {
        let (new, changed) = remove_path_entry(r"C:\a\;C:\b;", r"C:\a");
        assert!(changed);
        assert_eq!(new, r"C:\b");
    }
}
