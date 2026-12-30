//! Железо и ОС: то же, что читает Python, — /proc, nvidia-smi и statvfs.
//! Windows-ветки (реестр, GlobalMemoryStatusEx, GetSystemTimes, PDH-счётчики,
//! GetDiskFreeSpaceExW) — партия W2; здесь только гейты, чтобы цель
//! x86_64-pc-windows-gnu компилировалась.
#[cfg(unix)]
use std::fs;
use std::net::{ToSocketAddrs, UdpSocket};
#[cfg(unix)]
use std::os::raw::c_char;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::fmt;

// -----------------------------------------------------------------  ЦП и ОЗУ

/// Снимок счётчиков ЦП: (простой, всего). Unix — из /proc/stat
/// (простой + iowait), Windows — из GetSystemTimes (idle, kernel+user).
pub type CpuSnap = (u64, u64);

pub fn cpu_percent(prev: Option<CpuSnap>) -> (f64, CpuSnap) {
    let cur: Option<CpuSnap> = {
        #[cfg(unix)]
        {
            match fs::read_to_string("/proc/stat") {
                Ok(txt) => match txt.lines().next() {
                    Some(line) => {
                        let vals: Vec<u64> = line.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
                        if vals.len() > 4 {
                            Some((vals[3] + vals[4], vals.iter().sum()))
                        } else {
                            None
                        }
                    }
                    None => None,
                },
                Err(_) => None,
            }
        }
        #[cfg(windows)]
        {
            // Python: cur = (idle, kernel + user); при ошибке — (0.0, prev)
            crate::win::system_times().map(|(idle, kern, user)| (idle, kern + user))
        }
    };
    let cur = match cur {
        Some(c) => c,
        None => return (0.0, prev.unwrap_or((0, 0))),
    };
    let Some((p_idle, p_total)) = prev else {
        return (0.0, cur);
    };
    if cur.1 <= p_total {
        return (0.0, cur);
    }
    let pct = 100.0 * (1.0 - (cur.0 - p_idle) as f64 / (cur.1 - p_total).max(1) as f64);
    (pct.clamp(0.0, 100.0), cur)
}

pub fn cpu_model() -> String {
    #[cfg(windows)]
    {
        // Python: winreg ProcessorNameString; фолбэк platform.processor()
        // (= переменная PROCESSOR_IDENTIFIER) или «ЦП»
        if let Some(s) = crate::win::reg_str(
            crate::win::HKEY_LOCAL_MACHINE,
            r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
            "ProcessorNameString",
        ) {
            return s;
        }
        let fb = std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_default();
        let fb = fb.trim();
        return if fb.is_empty() { "ЦП".to_string() } else { fb.to_string() };
    }
    #[cfg(unix)]
    {
        if let Ok(txt) = fs::read_to_string("/proc/cpuinfo") {
            for line in txt.lines() {
                if line.to_lowercase().starts_with("model name") {
                    if let Some((_, v)) = line.split_once(':') {
                        return v.trim().to_string();
                    }
                }
            }
        }
        "ЦП".to_string()
    }
}

/// Логических процессоров — как `os.cpu_count()`, то есть все ядра, а не
/// доступные текущему cgroup (их считает `available_parallelism`).
/// Unix — строки cpuN из /proc/stat; Windows — GetSystemInfo.
pub fn cpu_count() -> usize {
    #[cfg(windows)]
    {
        crate::win::logical_cpus()
    }
    #[cfg(unix)]
    {
        if let Ok(txt) = fs::read_to_string("/proc/stat") {
            let n = txt
                .lines()
                .filter(|l| {
                    let w = l.split_whitespace().next().unwrap_or("");
                    w.starts_with("cpu") && w[3..].chars().all(|c| c.is_ascii_digit()) && w.len() > 3
                })
                .count();
            if n > 0 {
                return n;
            }
        }
        std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0)
    }
}

/// (всего байт, свободно байт) — MemTotal и MemAvailable; Windows —
/// GlobalMemoryStatusEx (Python ошибки не проверяет: при сбое нули).
pub fn read_meminfo() -> (u64, u64) {
    #[cfg(windows)]
    {
        crate::win::mem_status()
    }
    #[cfg(unix)]
    {
        let mut total = 0u64;
        let mut free = 0u64;
        if let Ok(txt) = fs::read_to_string("/proc/meminfo") {
            for line in txt.lines() {
                if let Some((k, v)) = line.split_once(':') {
                    let kb = v.split_whitespace().next().and_then(|x| x.parse::<u64>().ok());
                    match k.trim() {
                        "MemTotal" => total = kb.unwrap_or(0) * 1024,
                        "MemAvailable" => free = kb.unwrap_or(0) * 1024,
                        _ => {}
                    }
                }
            }
        }
        (total, free)
    }
}

// ----------------------------------------------------------------------  GPU

#[derive(Clone)]
pub struct Gpu {
    pub name: Option<String>,
    pub util: Option<f64>,
    pub mem_total: Option<u64>,
    pub mem_used: Option<u64>,
    /// Температура (°C) и потребление (Вт) — для карточек TUI-монитора. В
    /// `to_json` не попадают намеренно: снимок панели паритетен с Python,
    /// а этих полей там нет.
    pub temp_c: Option<f64>,
    pub power_w: Option<f64>,
}

/// Python: `_GPU_INFO = {"ts": 0.0, "data": None}` — результат кэшируется
/// на 3 с: UI опрашивает состояние каждые 2 с, а nvidia-smi — отдельный
/// процесс (~50–300 мс); без кэша каждый опрос панели платил бы этим
/// subprocess-вызовом.
static GPU_CACHE: std::sync::Mutex<Option<(std::time::Instant, Gpu)>> =
    std::sync::Mutex::new(None);

impl Gpu {
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "name": self.name, "util": self.util,
            "mem_total": self.mem_total, "mem_used": self.mem_used,
        })
    }
}

/// Путь к nvidia-smi — единый источник для hw.rs (мониторинг GPU), fork.rs
/// (сверка форка) и proc.rs (VRAM процесса): Windows — стандартные пути плюс
/// поиск по PATH (разделитель ';'), Linux — PATH (разделитель ':').
pub(crate) fn nvidia_smi() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        // Python: стандартные пути Windows + поиск по PATH (разделитель ';')
        for p in [
            r"C:\Windows\System32\nvidia-smi.exe",
            r"C:\Program Files\NVIDIA Corporation\NVSMI\nvidia-smi.exe",
        ] {
            let path = Path::new(p);
            if path.is_file() {
                return Some(path.to_path_buf());
            }
        }
        for dir in std::env::var("PATH").unwrap_or_default().split(';') {
            let dir = dir.trim();
            if dir.is_empty() {
                continue;
            }
            let cand = Path::new(dir).join("nvidia-smi.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
        return None;
    }
    #[cfg(unix)]
    {
        let path = std::env::var("PATH").unwrap_or_default();
        for dir in path.split(':') {
            let cand = Path::new(dir).join("nvidia-smi");
            if cand.is_file() {
                return Some(cand);
            }
        }
        None
    }
}

/// Python: `gpu_info()`. Замечание: переменные подмены `BASALT_GPU_*` относятся
/// к сверке форка (партия 2), здесь их нет и в Python.
pub fn gpu_info() -> Gpu {
    use std::sync::atomic::{AtomicBool, Ordering};
    static FETCHING: AtomicBool = AtomicBool::new(false);
    let cache = GPU_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((ts, g)) = cache.as_ref() {
        if ts.elapsed().as_secs_f64() < 3.0 {
            return g.clone();
        }
    }
    drop(cache);
    // singleflight: пока другой поток уже тянет nvidia-smi, дублирующий процесс
    // не запускаем — возвращаем устаревший кэш (отставание на секунды лучше
    // лавины subprocess-ов при параллельных сборках снимка)
    if FETCHING.swap(true, Ordering::SeqCst) {
        let cache = GPU_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        return match cache.as_ref() {
            Some((_, g)) => g.clone(),
            None => Gpu { name: None, util: None, mem_total: None, mem_used: None, temp_c: None, power_w: None },
        };
    }
    let _g = FetchGuard(&FETCHING);
    let out = gpu_info_full();
    let mut cache = GPU_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    *cache = Some((std::time::Instant::now(), out.clone()));
    out
}

/// singleflight-страж: сбрасывает флаг «идёт запрос» при выходе из области
/// видимости — в том числе при раскручивании паники (иначе флаг остался бы
/// true навсегда и кэш замёрз бы навсегда).
pub(crate) struct FetchGuard<'a>(pub &'a std::sync::atomic::AtomicBool);

impl Drop for FetchGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

fn gpu_info_full() -> Gpu {
    let mut out = Gpu { name: None, util: None, mem_total: None, mem_used: None, temp_c: None, power_w: None };
    if let Some(exe) = nvidia_smi() {
        // Python: _run([...], timeout=8) — ошибки и таймаут глотает («»)
        let txt = crate::proc::run_stdout(
            &exe.to_string_lossy(),
            &[
                "--query-gpu=name,utilization.gpu,memory.total,memory.used,temperature.gpu,power.draw",
                "--format=csv,noheader,nounits",
            ],
            Duration::from_secs(8),
        );
        for line in txt.trim().lines() {
            let parts: Vec<&str> = line.split(',').map(|p| p.trim()).collect();
            if parts.len() >= 4 {
                let (Ok(util), Ok(mt), Ok(mu)) = (
                    parts[1].parse::<f64>(),
                    parts[2].parse::<f64>(),
                    parts[3].parse::<f64>(),
                ) else {
                    continue;
                };
                out.name = Some(parts[0].to_string());
                out.util = Some(util);
                out.mem_total = Some(mt as u64 * 1024 * 1024);
                out.mem_used = Some(mu as u64 * 1024 * 1024);
                // температура и мощность — новые поля запроса; старые драйверы
                // отдают их как «N/A», тогда остаётся None
                if parts.len() >= 6 {
                    out.temp_c = parts[4].parse::<f64>().ok();
                    out.power_w = parts[5].parse::<f64>().ok();
                }
                break;
            }
        }
    }
    // Запасной путь Linux: карта NVIDIA по vendor id в sysfs
    // (Python: `if out["name"] is None and not IS_WIN`).
    #[cfg(unix)]
    if out.name.is_none() {
        if let Ok(rd) = fs::read_dir("/sys/class/drm") {
            let mut cards: Vec<PathBuf> = rd
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .map(|n| n.starts_with("card") && n.chars().skip(4).all(|c| c.is_ascii_digit()))
                        .unwrap_or(false)
                })
                .collect();
            cards.sort();
            for card in cards {
                if let Ok(v) = fs::read_to_string(card.join("device/vendor")) {
                    if v.trim() == "0x10de" {
                        out.name = Some("NVIDIA GPU".to_string());
                        break;
                    }
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------  Диск

#[cfg(unix)]
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Statvfs {
    f_bsize: u64,
    f_frsize: u64,
    f_blocks: u64,
    f_bfree: u64,
    f_bavail: u64,
    f_files: u64,
    f_ffree: u64,
    f_favail: u64,
    f_fsid: u64,
    f_flag: u64,
    f_namemax: u64,
    __f_spare: [i32; 6],
}

#[cfg(unix)]
extern "C" {
    fn statvfs(path: *const c_char, buf: *mut Statvfs) -> i32;
}

/// shutil.disk_usage: total = blocks·frsize, used = (blocks − bfree)·frsize,
/// free = bavail·frsize.
#[cfg(unix)]
fn disk_usage(path: &Path) -> (u64, u64, u64) {
    let c = match std::ffi::CString::new(path.as_os_str().to_string_lossy().as_bytes().to_vec()) {
        Ok(c) => c,
        Err(_) => return (0, 0, 0),
    };
    let mut st = Statvfs::default();
    let rc = unsafe { statvfs(c.as_ptr(), &mut st) };
    if rc != 0 {
        return (0, 0, 0);
    }
    let fr = st.f_frsize;
    (
        st.f_blocks * fr,
        st.f_blocks.saturating_sub(st.f_bfree) * fr,
        st.f_bavail * fr,
    )
}

/// Windows: GetDiskFreeSpaceExW (Python: shutil.disk_usage поверх os.statvfs —
/// total — весь объём, used = total − free, free — доступное вызывающему).
#[cfg(windows)]
fn disk_usage(path: &Path) -> (u64, u64, u64) {
    crate::win::disk_usage(path).unwrap_or((0, 0, 0))
}

/// shutil.disk_usage(path).free: None — statvfs не отработал (проверка места
/// перед переносом моделей, раздел 4b Python).
#[cfg(unix)]
pub fn disk_free(path: &Path) -> Option<u64> {
    let c = std::ffi::CString::new(path.as_os_str().to_string_lossy().as_bytes().to_vec()).ok()?;
    let mut st = Statvfs::default();
    if unsafe { statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    Some(st.f_bavail * st.f_frsize)
}

/// Windows: GetDiskFreeSpaceExW (доступное вызывающему — как f_bavail у statvfs).
#[cfg(windows)]
pub fn disk_free(path: &Path) -> Option<u64> {
    crate::win::disk_usage(path).map(|(_, _, free)| free)
}

/// Точка монтирования и ФС по самому длинному совпадению префикса (/proc/mounts),
/// как в Python. Экранирование пробелов в /proc/mounts не снимаем — Python тоже.
/// Windows: Python берёт букву раздела (Path(mount).drive) и «NTFS».
#[cfg(unix)]
fn mount_of(target: &str) -> (String, String) {
    let mut best: Option<(String, String)> = None;
    if let Ok(txt) = fs::read_to_string("/proc/mounts") {
        for line in txt.lines() {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() >= 3 && target.starts_with(f[1]) {
                if best.as_ref().map(|(m, _)| f[1].len() > m.len()).unwrap_or(true) {
                    best = Some((f[1].to_string(), f[2].to_string()));
                }
            }
        }
    }
    match best {
        Some((m, fs)) => (m, fs),
        None => (target.to_string(), "—".to_string()),
    }
}

#[cfg(windows)]
fn mount_of(target: &str) -> (String, String) {
    // Python: mount = Path(mount).drive or mount; fs = "NTFS"
    let drive = PathBuf::from(target)
        .components()
        .next()
        .and_then(|c| match c {
            std::path::Component::Prefix(pfx) => {
                Some(pfx.as_os_str().to_string_lossy().into_owned())
            }
            _ => None,
        })
        .unwrap_or_else(|| target.to_string());
    (drive, "NTFS".to_string())
}

#[derive(Clone)]
#[cfg_attr(windows, allow(dead_code))] // Windows: снимок — носитель (скорости — PDH-счётчики)
pub struct DiskSnap {
    pub t: f64,
    pub sectors: Vec<(String, u64, u64)>,
}

/// Метки времени в секундах (time.time()).
pub(crate) fn now_s() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// /proc/diskstats: секторы прочитано/записано по физическим устройствам
/// (partition/loop/ram/zram/dm- отброшены — регулярка та же, что в Python).
/// Windows: Python хранит только время (скорости — отдельно через typeperf).
fn disk_sample() -> DiskSnap {
    #[cfg(windows)]
    {
        DiskSnap { t: now_s(), sectors: Vec::new() }
    }
    #[cfg(unix)]
    {
        let mut sectors: Vec<(String, u64, u64)> = Vec::new();
        if let Ok(txt) = fs::read_to_string("/proc/diskstats") {
            'outer: for line in txt.lines() {
                let f: Vec<&str> = line.split_whitespace().collect();
                if f.len() < 10 {
                    continue;
                }
                for bad in ["partition", "loop", "ram", "zram", "dm-"] {
                    if f[2].contains(bad) {
                        continue 'outer;
                    }
                }
                if let (Ok(r), Ok(w)) = (f[5].parse::<u64>(), f[9].parse::<u64>()) {
                    sectors.push((f[2].to_string(), r, w));
                }
            }
        }
        DiskSnap { t: now_s(), sectors }
    }
}

/// Скорости ЧТ/ЗП всего диска на Windows: через PDH (`win::win_disk_speeds_pdh`)
/// — PdhAddEnglishCounterW принимает английские имена счётчиков на любой
/// локали. typeperf с английскими именами на локализованных системах не
/// работает (Python-овский `_win_disk_speeds` на русских системах получал
/// всегда (0, 0)), а по таймауту ещё и отбрасывал набранный вывод.
#[cfg(windows)]
fn win_disk_speeds() -> (f64, f64) {
    crate::win::win_disk_speeds_pdh()
}

pub struct DiskOut {
    pub json: serde_json::Value,
    pub snap: DiskSnap,
}

pub(crate) fn disk_stats(target: &Path, prev: Option<&DiskSnap>) -> DiskOut {
    #[cfg(windows)]
    let _ = prev; // Windows-скорости идут через PDH, снимок секторов не нужен
    // Python: target = path if path.exists() else ROOT — корень проекта
    // (раньше здесь был «/» — правка паритета W2; переопределение fs_name
    // «—» убрано: mount_of уже возвращает (цель, «—») при отсутствии
    // совпадения, а когда цель сама является точкой монтирования Python
    // показывает настоящую ФС)
    let path = if target.exists() {
        target.to_path_buf()
    } else {
        crate::paths::project_root()
    };
    let (total, used, free) = disk_usage(&path);
    let (mount, fs_name) = mount_of(&path.to_string_lossy());
    let cur = disk_sample();
    let (rd_mb, wr_mb) = {
        #[cfg(windows)]
        {
            // скорости Windows — внутрипроцессный PDH (win_disk_speeds_pdh)
            win_disk_speeds()
        }
        #[cfg(unix)]
        {
            let mut rd_mb = 0.0;
            let mut wr_mb = 0.0;
            if let Some(p) = prev {
                if !cur.sectors.is_empty() && !p.sectors.is_empty() {
                    let dt = (cur.t - p.t).max(1e-6);
                    let mut rd = 0i64;
                    let mut wr = 0i64;
                    for (dev, r_new, w_new) in &cur.sectors {
                        let (r_old, w_old) = p
                            .sectors
                            .iter()
                            .find(|(d, _, _)| d == dev)
                            .map(|(_, r, w)| (*r, *w))
                            .unwrap_or((0, 0));
                        rd += (*r_new as i64 - r_old as i64).max(0);
                        wr += (*w_new as i64 - w_old as i64).max(0);
                    }
                    rd_mb = rd as f64 * 512.0 / dt / 1e6;
                    wr_mb = wr as f64 * 512.0 / dt / 1e6;
                }
            }
            (rd_mb, wr_mb)
        }
    };
    let pct = if total > 0 { serde_json::Value::from(fmt::round1(100.0 * used as f64 / total as f64)) } else { serde_json::json!(0) };
    let json = serde_json::json!({
        "total": total, "used": used, "free": free, "pct": pct,
        "fs": fs_name, "mount": mount,
        "read_mb": rd_mb, "write_mb": wr_mb,
    });
    DiskOut { json, snap: cur }
}

// ------------------------------------------------------------------------  ОС

/// Редакция Windows («Pro», «Home», …) из реестра. EditionID
/// (HKLM\…\CurrentVersion) достовернее ProductName: тот может устареть и
/// врать номером версии. None — редакцию определить не удалось.
#[cfg(windows)]
fn win_edition() -> Option<String> {
    const CV: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    if let Some(id) = crate::win::reg_str(crate::win::HKEY_LOCAL_MACHINE, CV, "EditionID") {
        let trimmed = id.trim();
        let mapped = match trimmed {
            "Professional" => Some("Pro"),
            "ProfessionalEducation" => Some("Education"),
            "ProfessionalWorkstation" => Some("Pro for Workstations"),
            "Core" => Some("Home"),
            "CoreN" => Some("Home N"),
            "CoreCountrySpecific" => Some("Home China"),
            "CoreSingleLanguage" => Some("Home Single Language"),
            "Education" => Some("Education"),
            "Enterprise" => Some("Enterprise"),
            "EnterpriseN" => Some("Enterprise N"),
            "EnterpriseG" => Some("Enterprise"),
            "EnterpriseGN" => Some("Enterprise N"),
            "EnterpriseS" => Some("Enterprise S"),
            _ => None,
        };
        if let Some(e) = mapped {
            return Some(e.to_string());
        }
        // неизвестная редакция — показываем как есть, если строка непустая
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    // Запасной путь: суффикс редакции из ProductName («Windows 10 Pro» → «Pro»)
    let product = crate::win::reg_str(crate::win::HKEY_LOCAL_MACHINE, CV, "ProductName")?;
    for prefix in ["Windows 11 ", "Windows 10 "] {
        if let Some(rest) = product.strip_prefix(prefix) {
            let rest = rest.trim();
            if !rest.is_empty() {
                return Some(rest.to_string());
            }
        }
    }
    None
}

pub fn os_info() -> serde_json::Value {
    #[cfg(windows)]
    {
        // Версию берём из RtlGetVersion (данные ядра), а не из реестра:
        // ProductName/CurrentVersion могут устареть или быть подделаны — на
        // настоящей Windows 11 там может лежать «Windows 10 Pro» / «6.3».
        // Номер версии: build >= 22000 — Windows 11, иначе Windows 10.
        // Редацию берём из EditionID (достовернее ProductName), а «ядро»
        // показываем как реальную версию NT с build.
        let (major, minor, build) = crate::win::rtl_version();
        if build > 0 {
            let num = if build >= 22000 { "11" } else { "10" };
            let os = match win_edition() {
                Some(e) => format!("Windows {num} {e}"),
                None => format!("Windows {num}"),
            };
            let kernel = format!("{major}.{minor} (build {build})");
            return serde_json::json!({"os": os, "kernel": kernel});
        }
        // Запасной путь (RtlGetVersion не удался) — как раньше, из реестра.
        let os = crate::win::reg_str(
            crate::win::HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
            "ProductName",
        )
        .unwrap_or_else(|| "Windows".to_string());
        let kernel = crate::win::reg_str(
            crate::win::HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
            "CurrentVersion",
        )
        .unwrap_or_default();
        return serde_json::json!({"os": os, "kernel": kernel});
    }
    #[cfg(unix)]
    {
        let mut os = "Linux".to_string();
        if let Ok(txt) = fs::read_to_string("/etc/os-release") {
            for line in txt.lines() {
                if let Some(rest) = line.strip_prefix("PRETTY_NAME=") {
                    os = rest.trim().trim_matches('"').to_string();
                    break;
                }
            }
        }
        let kernel = fs::read_to_string("/proc/sys/kernel/osrelease")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        serde_json::json!({"os": os, "kernel": kernel})
    }
}

/// Не-loopback IPv4: UDP-connect ничего не отправляет (тот же приём, что в Python).
pub fn lan_ip() -> Option<String> {
    let ok = |ip: &str| -> bool {
        !ip.is_empty() && !ip.starts_with("127.") && !ip.starts_with("169.254.") && !ip.starts_with("0.")
    };
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect(("10.255.255.255", 1)).is_ok() {
            if let Ok(a) = sock.local_addr() {
                let ip = a.ip().to_string();
                if ok(&ip) {
                    return Some(ip);
                }
            }
        }
    }
    let host = Command::new("hostname").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())?;
    if let Ok(addrs) = (host.as_str(), 0u16).to_socket_addrs() {
        for a in addrs {
            let ip = a.ip().to_string();
            if ok(&ip) {
                return Some(ip);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(unix)]
    fn disk_usage_sanity() {
        // Путь берём тот, который заведомо существует и является обычной ФС:
        // домашний каталог, иначе каталог сборки. Жёсткий путь не годится —
        // на атомарных дистрибутивах есть /var/home, на Ubuntu его нет, а на
        // composefs-корне ещё и used == total, поэтому проверка «used < total»
        // там была бы бессмысленной.
        let dir = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")));
        let (total, used, free) = disk_usage(&dir);
        // нули означают, что структура `libc::statvfs` не совпала с C-ной, —
        // это главная причина, по которой нужен тест
        assert!(total > 0, "statvfs({:?}) вернул 0 — структура расогласована", dir);
        assert!(used <= total, "использовано {used} больше объёма {total}");
        assert!(free <= total, "свободно {free} больше объёма {total}");
        assert!(used + free <= total, "использовано + свободно не влезает в объём");
        // disk_free читает то же поле f_bavail — расхождение значит, что одна из
        // двух функций сломалась (а именно её показывают «свободно на диске»)
        assert_eq!(disk_free(&dir), Some(free));
        // несуществующий путь не должен пугать: Python там падает, мы отдаём нули
        assert_eq!(disk_usage(Path::new("/нет/такого/пути")), (0, 0, 0));
    }

    #[test]
    fn cpu_snapshot_needs_two_calls() {
        let (pct, snap) = cpu_percent(None);
        assert_eq!(pct, 0.0);
        let (pct2, _) = cpu_percent(Some(snap));
        assert!((0.0..=100.0).contains(&pct2));
    }
}
