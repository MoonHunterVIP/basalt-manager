//! Видеокарта и форк движка: одна сборка — одна архитектура.
//!
//! Порт раздела 5c Python-версии: `nvidia_gpus`, `_cc_norm`, `fork_by_cc`,
//! `fork_by_name`, `binary_cc`, `tree_fork`, `gpu_fork`, `_fork_state_msg`.
//! Порядок выбора форка и тексты сообщений совпадают дословно — по ним панель
//! решает, глушить ли кнопку «Запустить» и что писать в баннере.

use crate::{hw, paths, settings};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Минимум ветки драйвера: движок собран под CUDA 13.
pub const DRIVER_MIN: i64 = 580;
/// `nvidia-smi` дёргаем не чаще раза в 10 минут (как `GPU_FORK_TTL`).
pub const GPU_FORK_TTL: f64 = 600.0;

/// Один форк движка — те же три строки, что `ENGINE_FORKS` (порядок важен:
/// список поддержанных сборок в сообщении строится по нему).
pub struct Fork {
    pub key: &'static str,
    pub repo: &'static str,
    pub name: &'static str,
    pub cc: &'static [&'static str],
    pub cards: &'static str,
}

pub const ENGINE_FORKS: [Fork; 3] = [
    Fork {
        key: "ampere",
        repo: "dunkman/Basalt-Ampere",
        name: "Basalt-Ampere",
        cc: &["8.6"],
        cards: "RTX 3000 (3090, 3080, 3070, 3060), RTX A6000/A5000/A4000/A2000, A40",
    },
    Fork {
        key: "ada",
        repo: "KurrynDev13/Basalt-Ada",
        name: "Basalt-Ada",
        cc: &["8.9"],
        cards: "RTX 4000 (4090, 4080, 4070, 4060), RTX 6000 Ada, L40S, L40, L4",
    },
    Fork {
        key: "blackwell",
        repo: "jesdga95/basalt",
        name: "Basalt",
        cc: &["12.0", "12.1"],
        cards: "RTX 5000 (5090, 5080, 5070, 5060), RTX PRO Blackwell, DGX Spark",
    },
];

pub fn fork(key: Option<&str>) -> Option<&'static Fork> {
    key.and_then(|k| ENGINE_FORKS.iter().find(|f| f.key == k))
}

/// Название форка для текстов; неизвестное значение показываем как есть,
/// пустое — прочерком (так же делает Python).
pub fn fork_name(key: Option<&str>) -> String {
    fork(key)
        .map(|f| f.name.to_string())
        .unwrap_or_else(|| {
            key.filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| "—".to_string())
        })
}

pub(crate) fn fork_repo(key: Option<&str>) -> Option<String> {
    fork(key).map(|f| f.repo.to_string())
}

/// «8.9», «sm_89», «compute_120», «89_» -> «8.9» / «12.0». Числа без точки
/// трактуются как в CUDA: последняя цифра — минорный разряд.
pub(crate) fn cc_norm(cc: &str) -> Option<String> {
    let s: String = cc.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect();
    if s.trim_matches('.').is_empty() {
        return None;
    }
    if let Some(i) = s.find('.') {
        let major = s[..i].trim_matches('.');
        let minor = s[i + 1..].trim_matches('.');
        let minor1 = minor.chars().next().unwrap_or('0');
        if major.is_empty() || !major.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        if !minor1.is_ascii_digit() {
            return None;
        }
        let mj: i64 = major.parse().ok()?;
        return Some(format!("{mj}.{}", minor1 as i64 - '0' as i64));
    }
    if s.chars().all(|c| c.is_ascii_digit()) && s.len() >= 2 {
        let head: i64 = s[..s.len() - 1].parse().ok()?;
        let tail: i64 = s[s.len() - 1..].parse().ok()?;
        return Some(format!("{head}.{tail}"));
    }
    if s.chars().all(|c| c.is_ascii_digit()) {
        let n: i64 = s.parse().ok()?;
        return Some(format!("{n}.0"));
    }
    None
}

pub(crate) fn fork_by_cc(cc: Option<&str>) -> Option<&'static str> {
    let cc = cc.and_then(cc_norm)?;
    ENGINE_FORKS.iter().find(|f| f.cc.contains(&cc.as_str())).map(|f| f.key)
}

/// Запасной путь: форк по названию карты, когда nvidia-smi не даёт compute_cap.
/// Порядок проверок тот же, что в Python: «Ada» встречается и в названиях карт
/// эпохи Blackwell, а «RTX A6000» — это Ampere.
///
/// Регулярки Python заменены разбором по словам: имя приводится к верхнему
/// регистру и разбивается на буквенно-цифровые токены, `\s*` между словами —
/// это соседние токены, `\b` — границы токена. Совпадение с Python проверяет
/// тест `совпадение_с_python` на таблице имён.
pub(crate) fn fork_by_name(name: &str) -> Option<&'static str> {
    let toks = split_tokens(&name.to_uppercase());
    if toks.is_empty() {
        return None;
    }
    let word = |w: &str| toks.iter().any(|t| t == w);

    // чёрный список: карты, под которые готовых сборок нет вовсе
    let bad = ["A800", "A30", "H100", "H200", "H20", "H800", "B200", "B100", "GB200", "GB300", "T4", "V100", "A100", "A1100", "JETSON", "ORIN", "XAVIER"]
        .iter()
        .any(|w| word(w))
        || after_num(&toks, "GTX", &|n| is_4(n) && n.starts_with('1') && matches!(n.as_bytes()[1], b'0' | b'5' | b'6'))
        || after_num(&toks, "RTX", &|n| is_4(n) && n.starts_with('2'));
    if bad {
        return None;
    }

    if word("ADA")
        || word("L40")
        || word("L40S")
        || word("L20")
        || word("L4")
        || after_num(&toks, "RTX", &|n| is_4(n) && n.starts_with('4'))
    {
        return Some("ada");
    }
    if word("BLACKWELL")
        || word("GB10")
        || word("N1X")
        || adjacent(&toks, "DGX", "SPARK")
        || adjacent(&toks, "RTX", "SPARK")
        || after_num_opt(&toks, "RTX", &|n| is_4(n) && n.starts_with('5'))
    {
        return Some("blackwell");
    }
    if word("A40")
        || word("A10")
        || word("A16")
        || after(&toks, "RTX", &|t| {
            // «RTX A6000», «RTX A2000»: буква A и 3–4 цифры
            t.starts_with('A') && is_num(&t[1..]) && (t.len() == 4 || t.len() == 5)
        })
        || after_num(&toks, "RTX", &|n| is_4(n) && n.starts_with('3'))
    {
        return Some("ampere");
    }
    None
}

/// «RTX 4090»: сразу за словом `head` идёт число, подходящее под предикат.
fn after_num(toks: &[String], head: &str, pred: &dyn Fn(&str) -> bool) -> bool {
    after(toks, head, &|t| is_num(t) && pred(t))
}

/// Как предыдущее, но между словом и числом может стоять «PRO»/«P»
/// (`RTX\s*PRO?\s*5\d{3}` в Python).
fn after_num_opt(toks: &[String], head: &str, pred: &dyn Fn(&str) -> bool) -> bool {
    toks.iter().enumerate().any(|(i, t)| {
        if t != head {
            return false;
        }
        match toks.get(i + 1) {
            Some(n) if is_num(n) => pred(n),
            Some(m) if m == "PRO" || m == "P" => toks
                .get(i + 2)
                .map(|n| is_num(n) && pred(n))
                .unwrap_or(false),
            _ => false,
        }
    })
}

/// Два слова подряд: «DGX SPARK».
fn adjacent(toks: &[String], a: &str, b: &str) -> bool {
    toks.windows(2).any(|w| w[0] == a && w[1] == b)
}

/// Сразу за словом `head` идёт токен, подходящий под предикат.
fn after(toks: &[String], head: &str, pred: &dyn Fn(&str) -> bool) -> bool {
    toks.windows(2).any(|w| w[0] == head && pred(&w[1]))
}

fn split_tokens(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            cur.push(ch);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn is_num(t: &str) -> bool {
    !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit())
}

fn is_4(t: &str) -> bool {
    is_num(t) && t.len() == 4
}

/// Форк по тегу релиза: v0.7.2-ampere.1 -> ampere, v0.8.0 -> blackwell.
pub(crate) fn fork_by_tag(tag: &str) -> Option<&'static str> {
    let t = tag.to_lowercase();
    if t.contains("ampere") {
        return Some("ampere");
    }
    if t.contains("ada") {
        return Some("ada");
    }
    if t.starts_with('v') {
        let rest = &t[1..];
        if rest.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return Some("blackwell");
        }
    } else if t.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        return Some("blackwell");
    }
    None
}

/// Архитектура для имени архива релиза.
pub(crate) fn arch_tag() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        _ => "x64",
    }
}

/// Суффикс архива релиза под платформу (Python: .zip на Windows, .tar.gz на
/// Linux) — общий для списков релизов движка и переключения версий.
pub(crate) fn archive_suffix() -> &'static str {
    if cfg!(windows) { ".zip" } else { ".tar.gz" }
}

// -------------------------------------------------------------  бинарник

/// Кэш архитектуры бинарника по «путь|mtime|размер» — файл ~200 МБ.
fn bin_cache() -> &'static Mutex<HashMap<String, Option<String>>> {
    static C: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// nvcc пишет «-arch sm_89» в секцию .comment; ищем по частям, как Python.
pub(crate) fn binary_arch(path: &Path) -> Option<String> {
    let md = fs::metadata(path).ok()?;
    let key = format!(
        "{}|{}|{}",
        path.display(),
        md.modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0),
        md.len()
    );
    {
        let cache = bin_cache().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(hit) = cache.get(&key) {
            return hit.clone();
        }
    }
    let mut arch: Option<String> = None;
    if let Ok(mut f) = fs::File::open(path) {
        use std::io::Read;
        let mut tail: Vec<u8> = Vec::new();
        loop {
            let mut chunk = vec![0u8; 8 << 20];
            let n = f.read(&mut chunk).unwrap_or(0);
            if n == 0 {
                break;
            }
            chunk.truncate(n);
            let mut buf = std::mem::take(&mut tail);
            buf.extend_from_slice(&chunk);
            if let Some(i) = find_arch(&buf) {
                arch = Some(i);
                break;
            }
            if buf.len() > 64 {
                tail = buf[buf.len() - 64..].to_vec();
            } else {
                tail = buf;
            }
        }
    }
    bin_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(key, arch.clone());
    arch
}

/// `-arch (sm_\d{2,3}[a-z]?)` — то же окно, что регулярка Python.
fn find_arch(buf: &[u8]) -> Option<String> {
    let pat = b"-arch ";
    let mut from = 0;
    while let Some(off) = find_bytes(&buf[from..], pat) {
        let mut i = from + off + pat.len();
        if buf.get(i..i + 3) == Some(&b"sm_"[..]) {
            i += 3;
            let start = i;
            while i < buf.len() && buf[i].is_ascii_digit() && i - start < 3 {
                i += 1;
            }
            if i - start >= 2 {
                let mut end = i;
                if buf.get(end).is_some_and(|b| b.is_ascii_lowercase()) {
                    end += 1;
                }
                return String::from_utf8(buf[start..end].to_vec()).ok().map(|d| format!("sm_{d}"));
            }
        }
        from += off + 1;
    }
    None
}

fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

pub(crate) fn binary_cc(p: &paths::Paths) -> Option<String> {
    for name in ["basalt", "basalt.exe"] {
        if let Some(arch) = binary_arch(&p.bin.join(name)) {
            return cc_norm(&arch);
        }
    }
    None
}

pub fn engine_installed(p: &paths::Paths) -> bool {
    ["basalt", "basalt.exe"].iter().any(|n| p.bin.join(n).exists())
}

/// Какому форку принадлежит дерево в папке движка.
pub(crate) fn tree_fork(p: &paths::Paths) -> Option<&'static str> {
    if let Some(cc) = binary_cc(p) {
        return fork_by_cc(Some(&cc));
    }
    if !engine_installed(p) {
        return None;
    }
    if p.engine.join("requirements.txt").exists() && !p.engine.join("uv.lock").exists() {
        return Some("ampere");
    }
    None
}

pub(crate) fn installed_fork(p: &paths::Paths, settings: &Value) -> Option<String> {
    if let Some(tf) = tree_fork(p) {
        return Some(tf.to_string());
    }
    if let Some(st) = settings.get("engine_fork").and_then(|v| v.as_str()) {
        if fork(Some(st)).is_some() {
            return Some(st.to_string());
        }
    }
    let rec = read_installed_tag(p);
    fork_by_tag(&rec).map(|s| s.to_string())
}

fn read_installed_tag(p: &paths::Paths) -> String {
    paths::read_json(&p.installed)
        .get("tag")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

/// Версия из docs/changelog установленного дерева (максимальный тег-файл).
/// Публична: терминал (doctor/update) показывает ею движок, когда sidecar
/// installed-version.json потерян (переезд раскладки 1.2), а дерево на месте.
pub fn installed_version(p: &paths::Paths) -> Option<String> {
    let dir = p.engine.join("docs").join("changelog");
    let rd = fs::read_dir(&dir).ok()?;
    let mut best: Option<[u32; 3]> = None;
    for e in rd.flatten() {
        let path = e.path();
        if path.extension().and_then(|s| s.to_str()) != Some("md") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else { continue };
        let parts: Vec<&str> = stem.split('.').collect();
        if parts.len() != 3 || !parts.iter().all(|p| is_num(p)) {
            continue;
        }
        let v = [
            parts[0].parse().unwrap_or(0),
            parts[1].parse().unwrap_or(0),
            parts[2].parse().unwrap_or(0),
        ];
        if best.map(|b| v > b).unwrap_or(true) {
            best = Some(v);
        }
    }
    best.map(|v| format!("{}.{}.{}", v[0], v[1], v[2]))
}

// -------------------------------------------------------------  nvidia-smi

pub struct GpuRow {
    pub name: Option<String>,
    pub cc: Option<String>,
    pub mem_mib: Option<i64>,
}

impl GpuRow {
    fn to_json(&self) -> Value {
        json!({"name": self.name, "cc": self.cc, "mem_mib": self.mem_mib})
    }
}

fn env(key: &str) -> String {
    std::env::var(key).unwrap_or_default().trim().to_string()
}

/// Подмена вывода nvidia-smi из окружения (только для тестов).
fn gpu_probe_env() -> Option<(String, String, String, String)> {
    let cc = env("BASALT_GPU_CC");
    if cc.is_empty() {
        return None;
    }
    let name = {
        let n = env("BASALT_GPU_NAME");
        if n.is_empty() { "Test GPU".to_string() } else { n }
    };
    let mem = {
        let m = env("BASALT_GPU_MEM_MIB");
        if m.is_empty() { "24576".to_string() } else { m }
    };
    let drv = {
        let d = env("BASALT_GPU_DRIVER");
        if d.is_empty() { "610.00".to_string() } else { d }
    };
    Some((name, cc, mem, drv))
}

/// Поиск nvidia-smi — общий с hw.rs (Windows: стандартные пути + PATH через
/// ';'; Linux: PATH через ':'). Прежняя ветка резала PATH через ':' на всех
/// платформах и на Windows не находила утилиту вовсе — сверка форка
/// отказывала («nvidia-smi не найден»), блокируя установку и запуск.
fn nvidia_smi_exe() -> Option<PathBuf> {
    hw::nvidia_smi()
}

fn run(cmd: &Path, args: &[&str]) -> String {
    // M4: внешний процесс ВСЕГДА с таймаутом. Голый `.output()` на зависшем
    // драйвере вешал gpu_fork (а с ним state-воркер, гейт форка и обновления)
    // навсегда. run_stdout: CREATE_NO_WINDOW (Python: _no_console) + kill по
    // таймауту, вывод — stdout, как и было.
    crate::proc::run_stdout(&cmd.to_string_lossy(), args, std::time::Duration::from_secs(5))
}

/// Список карт в том же порядке, что нумерует их движок.
pub(crate) fn nvidia_gpus() -> Vec<GpuRow> {
    if let Some((name, cc, mem, _drv)) = gpu_probe_env() {
        return vec![GpuRow {
            name: Some(name),
            cc: cc_norm(&cc),
            mem_mib: Some(mem.parse::<f64>().unwrap_or(0.0) as i64),
        }];
    }
    let Some(exe) = nvidia_smi_exe() else { return Vec::new() };
    let txt = run(
        &exe,
        &[
            "--query-gpu=name,compute_cap,memory.total,driver_version",
            "--format=csv,noheader,nounits",
        ],
    );
    let mut out = Vec::new();
    for line in txt.trim().lines() {
        let parts: Vec<&str> = line.split(',').map(|p| p.trim()).collect();
        if parts.len() < 3 || parts[0].is_empty() {
            continue;
        }
        out.push(GpuRow {
            name: Some(parts[0].to_string()),
            cc: cc_norm(parts[1]),
            mem_mib: parts[2].parse::<f64>().ok().map(|v| v as i64),
        });
    }
    out
}

pub(crate) fn gpu_driver() -> Option<String> {
    if let Some(p) = gpu_probe_env() {
        return Some(p.3);
    }
    let exe = nvidia_smi_exe()?;
    let txt = run(&exe, &["--query-gpu=driver_version", "--format=csv,noheader"]);
    txt.lines().map(|l| l.trim()).find(|l| !l.is_empty()).map(|s| s.to_string())
}

/// Версию не удалось разобрать — считаем пригодной: лучше не мешать, чем
/// ложно запретить запуск.
pub(crate) fn driver_too_old(drv: Option<&str>) -> bool {
    let s = drv.unwrap_or("").trim_start();
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    match digits.parse::<i64>() {
        Ok(n) => n < DRIVER_MIN,
        Err(_) => false,
    }
}

fn sm(cc: Option<&str>) -> String {
    match cc {
        Some(v) => format!("sm_{}", v.replace('.', "")),
        None => "sm_?".to_string(),
    }
}

/// (короткий статус, готовый текст для панели) — тексты те же, что в Python.
pub(crate) fn fork_state_msg(
    state: &str,
    gpus: &[GpuRow],
    inst: Option<&str>,
    want: Option<&str>,
    drv: Option<&str>,
    bin_cc: Option<&str>,
    engine_dir: &Path,
) -> (String, String) {
    let name0 = gpus.first().and_then(|g| g.name.clone());
    let cc = gpus.first().and_then(|g| g.cc.clone());
    let gpu = match name0 {
        Some(n) if !n.is_empty() => n,
        _ => {
            let joined = gpus
                .iter()
                .map(|g| g.name.clone().unwrap_or_else(|| "?".to_string()))
                .collect::<Vec<_>>()
                .join("—");
            if joined.is_empty() { "—".to_string() } else { joined }
        }
    };
    let cc_s = cc.as_deref();

    if state == "ok" {
        return (
            state.to_string(),
            format!(
                "Видеокарта {gpu} (архитектура {}) — движок {}",
                sm(cc_s),
                fork_name(want)
            ),
        );
    }
    let drv_bad = driver_too_old(drv);
    let drv_hint = match (drv_bad, drv) {
        (true, Some(d)) => format!("Драйвер NVIDIA {d} старше ветки R{DRIVER_MIN} — обновите его."),
        _ => format!("Установите драйвер NVIDIA ветки R{DRIVER_MIN} или новее."),
    };
    if state == "no_gpu" {
        return (state.to_string(), format!(
            "Не можем определить видеокарту: утилита nvidia-smi не найдена — \
             похоже, нет драйвера NVIDIA. {drv_hint} Установка и запуск движка \
             недоступны; перезапустите менеджер после установки драйвера."));
    }
    if state == "unknown_gpu" {
        return (state.to_string(), format!(
            "Не можем определить архитектуру видеокарты {gpu}: nvidia-smi не \
             сообщает compute capability, а в списке карт этой модели нет. \
             {drv_hint} Установка и запуск движка недоступны."));
    }
    if state == "unsupported" {
        let drv_txt = match (drv_bad, drv) {
            (true, Some(d)) => format!(" Кроме того, драйвер NVIDIA {d} старше ветки R{DRIVER_MIN}."),
            _ => String::new(),
        };
        let sup = ENGINE_FORKS
            .iter()
            .map(|f| {
                let ccs = f.cc.iter().map(|c| sm(Some(c))).collect::<Vec<_>>().join(", ");
                format!("{} ({ccs}) — {}", fork_name(Some(f.key)), f.cards)
            })
            .collect::<Vec<String>>()
            .join("; ");
        let cc_txt = if cc.is_some() { format!(" (архитектура {})", sm(cc_s)) } else { String::new() };
        return (state.to_string(), format!(
            "Видеокарта {gpu}{cc_txt} не поддерживается.{drv_txt} \
             Готовые сборки движка есть только для: {sup}."));
    }
    if state == "arm_no_build" {
        return (state.to_string(), format!(
            "Эта карта ({gpu}, {}) требует Arm64-архивов, а {} собирается только \
             под x86-64: на Arm64 выпускается только Basalt для Blackwell \
             (DGX Spark, RTX Spark).",
            sm(cc_s),
            fork_name(want)));
    }
    if state == "mismatch" {
        return (state.to_string(), format!(
            "Похоже, видеокарту сменили: в папке {} лежит {} ({}), а сейчас стоит \
             {} ({}) — ей нужен {}. Запуск заблокирован: движок собран под другую \
             архитектуру и на этой карте не заработает.",
            engine_dir.display(),
            fork_name(inst),
            sm(bin_cc),
            gpu,
            sm(cc_s),
            fork_name(want)));
    }
    (state.to_string(), String::new())
}

/// Кэш сверки (TTL) и отметки «Пропустить» — как `_GPU_FORK_CACHE`.
struct ForkCache {
    ts: f64,
    info: Option<Value>,
}

fn fork_cache() -> &'static Mutex<ForkCache> {
    static C: OnceLock<Mutex<ForkCache>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(ForkCache { ts: 0.0, info: None }))
}

/// Сверка видеокарты этого ПК с форком движка — основа логики запуска и
/// обновлений. Поля и тексты совпадают с Python (`gpu_fork`).
pub fn gpu_fork(p: &paths::Paths, st: &Value, refresh: bool) -> Value {
    let now = hw::now_s();
    if !refresh {
        let c = fork_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(info) = &c.info {
            if now - c.ts < GPU_FORK_TTL {
                return info.clone();
            }
        }
    }

    let gpus = nvidia_gpus();
    let name = gpus.first().and_then(|g| g.name.clone());
    let cc = gpus.first().and_then(|g| g.cc.clone());
    let drv = gpu_driver();
    let want = match cc {
        Some(ref c) => fork_by_cc(Some(c)),
        None => fork_by_name(name.as_deref().unwrap_or("")),
    };
    let mut state = if gpus.is_empty() {
        "no_gpu"
    } else if cc.is_none() && want.is_none() {
        "unknown_gpu"
    } else if want.is_none() {
        "unsupported"
    } else if arch_tag() == "arm64" && want != Some("blackwell") {
        "arm_no_build"
    } else {
        "ok"
    };

    let installed = if engine_installed(p) { installed_fork(p, st) } else { None };
    let mut warn: Option<String> = None;
    if state == "ok" && installed.is_some() && installed.as_deref() != want {
        state = "mismatch";
    }
    if (state == "ok" || state == "mismatch") && drv.is_some() && driver_too_old(drv.as_deref()) {
        warn = Some(format!(
            "Драйвер NVIDIA {} старше ветки R{DRIVER_MIN}: движок собран под CUDA 13 \
             и на этом драйвере не запустится — обновите драйвер.",
            drv.as_deref().unwrap_or("")
        ));
    }
    let distinct: usize = {
        let mut v: Vec<String> = gpus.iter().filter_map(|g| g.cc.clone()).collect();
        v.sort();
        v.dedup();
        v.len()
    };
    if (state == "ok" || state == "mismatch") && distinct > 1 {
        let extra = "В системе несколько карт разных архитектур: движок использует \
                     первую ({name}) — остальные будут простаивать.";
        let extra = extra.replace("{name}", name.as_deref().unwrap_or(""));
        warn = Some(match warn {
            Some(w) => format!("{w} {extra}"),
            None => extra,
        });
    }

    let bin_cc = if engine_installed(p) { binary_cc(p) } else { None };
    let (state_s, message) = fork_state_msg(state, &gpus, installed.as_deref(), want, drv.as_deref(), bin_cc.as_deref(), &p.engine);
    let gpu_json: Vec<Value> = gpus.iter().map(|g| g.to_json()).collect();

    let info = json!({
        "ok": state == "ok",
        "can_start": state == "ok",
        "can_install": state == "ok" || state == "mismatch",
        "state": state_s,
        "fork": want,
        "fork_name": want.map(|w| fork_name(Some(w))),
        "repo": want.and_then(|w| fork_repo(Some(w))),
        "cc": cc,
        "gpu": name,
        "gpus": gpu_json,
        "installed": installed,
        "installed_name": installed.as_deref().map(|i| fork_name(Some(i))),
        "installed_cc": bin_cc,
        "needs_switch": state == "mismatch",
        "driver": drv,
        "driver_min": DRIVER_MIN,
        "driver_warn": warn,
        "message": message,
        "checked": now,
        "engine": engine_installed(p),
    });

    let mut c = fork_cache().lock().unwrap_or_else(|e| e.into_inner());
    c.ts = now;
    c.info = Some(info.clone());
    drop(c);

    // просроченная отметка «Пропустить»: карта и форк снова совпали — ключ не
    // должен вечно жить в настройках
    if info["state"] == "ok" && st.get("fork_notice_skip").and_then(|v| v.as_str()).unwrap_or("") != "" {
        settings::save(&p.settings, &[("fork_notice_skip", json!(""))]);
    }
    let _ = fs::create_dir_all(&p.root);
    let slim = json!({
        "state": info["state"], "fork": info["fork"], "cc": info["cc"],
        "gpu": info["gpu"], "installed": info["installed"],
        "driver": info["driver"], "checked": info["checked"],
    });
    let _ = fs::write(&p.gpu_fork, serde_json::to_string(&slim).unwrap_or_default());
    info
}

/// Python: `fork_gate` — разрешено ли действие на этом железе.
/// `what`="start" — запуск движка, "install" — установка/обновление/переключение.
/// Кэш карты сбрасывается намеренно (refresh=true): карта — единственное, что
/// решает, заработает ли движок, а операция одна.
pub fn fork_gate(p: &paths::Paths, st: &Value, what: &str, action: &str) -> (bool, Option<String>) {
    let info = gpu_fork(p, st, true);
    let allowed = info
        .get(if what == "start" { "can_start" } else { "can_install" })
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if allowed {
        return (true, None);
    }
    let msg = info
        .get("message")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Видеокарта не определена");
    (false, Some(format!("{msg} ({action} невозможен)")))
}

/// Ключ предупреждения о видеокарте/форке или None, если предупреждать не о чём.
pub(crate) fn fork_notice_key(gf: &Value) -> Option<String> {
    let state = gf.get("state").and_then(|v| v.as_str()).unwrap_or("");
    if state == "ok" {
        return None;
    }
    let part = |k: &str| gf.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    Some(format!("{}|{}|{}|{}", state, part("gpu"), part("cc"), part("installed")))
}

pub(crate) fn fork_notice_skipped(gf: &Value, st: &Value) -> bool {
    match fork_notice_key(gf) {
        Some(key) => st.get("fork_notice_skip").and_then(|v| v.as_str()).unwrap_or("") == key,
        None => false,
    }
}

/// Запоминает (или снимает) осознанно закрытое предупреждение о форке —
/// кнопка «Пропустить» и проверка заново. На запуск не влияет: он заблокирован
/// самой сверкой, баннер лишь перестаёт перекрывать экран.
pub(crate) fn set_notice_skip(p: &paths::Paths, gf: &Value, skip: bool) {
    let key = match (skip, fork_notice_key(gf)) {
        (true, Some(key)) => key,
        _ => String::new(),
    };
    settings::save(&p.settings, &[("fork_notice_skip", json!(key))]);
}
