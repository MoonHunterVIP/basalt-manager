//! Конфиг сервера и карточка «Запуск» (партия 3).
//!
//! Python: `sync_basalt_config`, `launch_config`, `delete_model`, `_net_action`,
//! `_model_probe`/`_basalt_meta`/`model_info`, `_unique_alias`, `_alias_hint`,
//! `_model_cfg_path`, `_model_file_ok`, `fmt_ctx`.
//!
//! Сообщения серверные — русские при любом языке интерфейса: в Python они тоже
//! русские (известное ограничение 1.0, см. docs/СОСТОЯНИЕ-И-ПЛАНЫ.md).
//!
//! Конфиги клиентов здесь намеренно не перегенерируются: `write_client_configs`
//! — партия 5; в Python вызов обёрнут в try/except и на ответ не влияет.

use crate::{assets, dl, fmt, hw, models, paths, settings, sha, state};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

/// Значения KV-кэша и бит на значение (Python: `KV_BITS`). Порядок важен:
/// из него складывается `kv_bpt` в model-info.json.
pub const KV_BITS: [(&str, f64); 7] = [
    ("fp16", 16.0),
    ("f32", 32.0),
    ("int8", 8.0),
    ("fp8", 8.0),
    ("nvfp4", 4.5),
    ("k8v4", 6.0),
    ("k8v5", 6.5),
];

pub fn is_kv(v: &str) -> bool {
    KV_BITS.iter().any(|(k, _)| *k == v)
}

/// Поддерживаемые KV-форматы по семейству модели. Движок строги: чужие
/// значения он отвергает при старте с перечнем принятых (документация Basalt,
/// «Context and KV cache»). None — семейство неизвестно (community-слаг):
/// разрешены все форматы KV_BITS, конечное слово за движком.
pub(crate) fn kv_supported(file: &str) -> Option<&'static [&'static str]> {
    let (base, _kind) = crate::community::infer_pack_family(file);
    match base.as_str() {
        // Flash-Next и Qwen4-35B-A3B — один движок (qwen4exp), один список
        "qwen4" | "qwen38-fn" => Some(&["fp16", "int8", "nvfp4", "k8v4", "k8v5"]),
        "qwen38-27b" | "qwen36" => Some(&["fp16", "int8", "nvfp4", "k8v5"]),
        "deepseek41" => Some(&["fp8", "fp16"]),
        "hy4" => Some(&["fp16", "fp8", "f32"]),
        "inkling2" => Some(&["fp16", "fp8", "int8", "nvfp4"]),
        "ernie55" => Some(&["fp8", "fp16"]),
        "gemma4" => Some(&["fp16", "fp8"]),
        _ => {
            // семейств нет в карте infer (Muse, Mistral, GLM и прочее) —
            // определяем подстрокой имени файла
            let low = file.to_lowercase();
            if low.contains("mistral") {
                Some(&["fp8", "int8"])
            } else if low.contains("muse") {
                Some(&["fp16", "fp8", "int8", "nvfp4"])
            } else {
                None
            }
        }
    }
}

/// Python: `fmt_ctx` — «32768» → «32K», «1048576» → «1M».
pub fn fmt_ctx(v: i64) -> String {
    if v >= (1 << 20) {
        format!("{}M", v / (1 << 20))
    } else {
        format!("{}K", v / 1024)
    }
}

// -------------------------------------------------------------  каталог паков

fn catalog_map() -> &'static Value {
    static MAP: OnceLock<Value> = OnceLock::new();
    MAP.get_or_init(|| serde_json::from_str(assets::by_file_raw()).unwrap_or_else(|_| json!({})))
}

/// Паки, добавленные пользователем через «Обновить модели» (community-
/// репозитории): живут в extra-catalog.json и при следующем запуске снова
/// попадают в каталог — добавленный пак переживает перезапуск менеджера
/// (Python: `_load_extra_catalog`/`_save_extra_catalog`).
#[derive(Default)]
pub struct CatalogStore {
    loaded: bool,
    pub added: Vec<Value>,
}

impl CatalogStore {
    /// Python: `_load_extra_catalog` — один раз за процесс из каталога состояния.
    fn ensure(&mut self, p: &paths::Paths) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        let data = paths::read_json(&p.root.join("extra-catalog.json"));
        if let Some(list) = data.as_array() {
            for e in list {
                // Python: isinstance(e, dict) and e.get("repo") and e.get("file")
                let ok = e
                    .get("repo")
                    .and_then(|v| v.as_str())
                    .map(|s| !s.is_empty())
                    .unwrap_or(false)
                    && e
                        .get("file")
                        .and_then(|v| v.as_str())
                        .map(|s| !s.is_empty())
                        .unwrap_or(false);
                if ok {
                    self.added.push(e.clone());
                }
            }
        }
    }
}

fn catalog_store() -> &'static std::sync::Mutex<CatalogStore> {
    static C: OnceLock<std::sync::Mutex<CatalogStore>> = OnceLock::new();
    C.get_or_init(|| std::sync::Mutex::new(CatalogStore::default()))
}

fn catalog_lock() -> std::sync::MutexGuard<'static, CatalogStore> {
    catalog_store().lock().unwrap_or_else(|e| e.into_inner())
}

/// Пути по текущим настройкам (каталог-хранилище живёт дольше запроса).
fn cur_paths() -> paths::Paths {
    let root = paths::state_dir();
    paths::Paths::new(&settings::load(&root.join("settings.json")))
}

/// Ключ записи каталога — имя файла НА ДИСКЕ (save_as, если задано).
fn disk_name(e: &Value) -> &str {
    e.get("save_as")
        .and_then(|v| v.as_str())
        .or_else(|| e.get("file").and_then(|v| v.as_str()))
        .unwrap_or("")
}

/// Весь каталог списком: базовые паки (порядок ассета = порядок CATALOG) +
/// добавленные пользователем (Python: `CATALOG`).
pub fn catalog_entries() -> Vec<Value> {
    let p = cur_paths();
    let st = catalog_lock();
    let mut st = st;
    st.ensure(&p);
    let mut out: Vec<Value> = catalog_map()
        .as_object()
        .map(|o| o.values().cloned().collect())
        .unwrap_or_default();
    out.extend(st.added.iter().cloned());
    out
}

/// Запись каталога по имени файла на диске (Python: `CATALOG_BY_FILE.get(name)`):
/// добавленные паки перекрывают базовый каталог (они дописаны в CATALOG позже).
pub(crate) fn catalog_entry(name: &str) -> Option<Value> {
    let p = cur_paths();
    let st = catalog_lock();
    let mut st = st;
    st.ensure(&p);
    st.added
        .iter()
        .rev()
        .find(|e| disk_name(e) == name)
        .cloned()
        .or_else(|| catalog_map().get(name).cloned())
}

/// Сохраняет добавленные пакеты (только их; остальное — константа файла).
/// Python: `_save_extra_catalog`.
pub(crate) fn save_extra_catalog(p: &paths::Paths) {
    let st = catalog_lock();
    let added: Vec<&Value> = st.added.iter().collect();
    let _ = paths::write_json(&p.root.join("extra-catalog.json"), &json!(added));
}

/// Добавляет запись в каталог (вызывает `catalog_add` из dl.rs).
pub(crate) fn catalog_push_added(entry: Value) {
    let mut st = catalog_lock();
    st.loaded = true; // каталог уже поднят — не перечитываем файл
    st.added.push(entry);
}

/// Добавленные пользователем паки (каталог UI и дедупликация обнаружения):
/// Python — записи `CATALOG` с флагом `added`.
pub fn added_entries() -> Vec<Value> {
    let p = cur_paths();
    let st = catalog_lock();
    let mut st = st;
    st.ensure(&p);
    st.added.clone()
}

/// Целостность модели на диске (Python: `_model_integrity`) — единая проверка
/// «докачан ли файл» для sync_basalt_config, launch_config, start_server и
/// интерфейса.
#[derive(Clone)]
pub struct Integrity {
    pub ok: bool,
    pub expected: Option<u64>,
    pub percent: Option<f64>,
    pub reason: Option<String>,
}

/// Ядро Python `_model_integrity`: мера первого порядка — заголовок BASALTMF
/// (файл цел, когда размер равен total_size и конец последней секции не
/// выходит за файл); запасной путь — размер: `want` > 0 — против размера
/// Hugging Face/каталога, 0 — файл не из каталога («не пустой»). Устаревший
/// CATALOG.bytes больше не объявляет весь файл «недокачанным» (баг Qwen4 STQ).
fn integrity_core(path: &Path, size: u64, want: u64) -> Integrity {
    let mut out = Integrity { ok: false, expected: None, percent: None, reason: None };
    if let Some(h) = basalt_header(path) {
        if h.total_size > 0 {
            out.expected = Some(h.total_size);
            let end = h
                .sections
                .iter()
                .map(|(_, off, sz)| off.saturating_add(*sz))
                .max()
                .unwrap_or(0);
            if size == h.total_size && end <= size {
                out.ok = true;
            } else if size < h.total_size {
                out.percent = Some(fmt::round1(100.0 * size as f64 / h.total_size as f64));
                out.reason = Some(format!(
                    "скачка прервана: {} из {} — «Скачать» продолжит с того же места",
                    fmt::human(size as i64, "ru"),
                    fmt::human(h.total_size as i64, "ru")
                ));
            } else {
                out.reason = Some(format!(
                    "файл повреждён: на диске {}, заголовок объявляет {}",
                    fmt::human(size as i64, "ru"),
                    fmt::human(h.total_size as i64, "ru")
                ));
            }
            return out;
        }
    }
    if want == 0 {
        // не из каталога: любой непустой файл
        out.ok = size > 0;
        if !out.ok {
            out.reason = Some("файл пустой".into());
        }
        return out;
    }
    out.expected = Some(want);
    if size >= want {
        out.ok = true;
    } else {
        out.percent = Some(fmt::round1(100.0 * size as f64 / want as f64));
        out.reason = Some(format!(
            "файл повреждён или докачан не полностью ({} из {})",
            fmt::human(size as i64, "ru"),
            fmt::human(want as i64, "ru")
        ));
    }
    out
}

/// Python: `_model_integrity(name)` — с каталогом и последним опросом HF
/// (запасной размер `_pack_size` берёт из MU закачек/проверок).
pub fn model_integrity(app: &state::App, models_dir: &Path, name: &str) -> Integrity {
    let path = models_dir.join(name);
    let size = match fs::metadata(&path) {
        Ok(m) => m.len(),
        Err(_) => {
            return Integrity {
                ok: false,
                expected: None,
                percent: None,
                reason: Some("файл не найден".into()),
            }
        }
    };
    let want = match catalog_entry(name) {
        None => 0,
        Some(entry) => dl::pack_size(app, &entry),
    };
    integrity_core(&path, size, want)
}

/// Python: `_model_file_ok` — та же проверка, что и для интерфейса
/// (`_model_integrity`): заголовок BASALTMF первым делом, размер — запасной
/// путь. Один источник истины для всех проверок готовности.
pub fn model_file_ok(app: &state::App, models_dir: &Path, name: &str) -> bool {
    model_integrity(app, models_dir, name).ok
}

/// Заголовок контейнера BASALTMF v2: магия 8 байт, версия u32, число секций
/// u32, общий размер u64 (по смещению 16), резерв 40 байт. Таблица секций —
/// по смещению 64, секция 128 байт: имя 64, смещение u64, размер u64, 32+16.
/// Python: `_basalt_sections` — total_size есть единственный надёжный источник
/// истины о «полноте» пака.
pub(crate) struct BasaltHeader {
    pub total_size: u64,
    /// (имя секции, смещение, размер) каждой секции
    pub sections: Vec<(String, u64, u64)>,
}

/// Читает заголовок и таблицу секций (первые 64 КиБ хватает: секций единицы).
/// None — не BASALTMF, обрезанный или битый файл (заголовок нечитаем): у Python
/// struct.error и проверка `0 < n <= 65536` дают тот же результат.
pub(crate) fn basalt_header(path: &Path) -> Option<BasaltHeader> {
    let mut f = fs::File::open(path).ok()?;
    let mut head = vec![0u8; 64 * 1024];
    let n = f.read(&mut head).ok()?;
    if n < 64 || &head[..8] != b"BASALTMF" {
        return None;
    }
    let total_size = u64::from_le_bytes(head[16..24].try_into().ok()?);
    let count = u32::from_le_bytes(head[12..16].try_into().ok()?) as usize;
    if count == 0 || count > 65536 {
        return None;
    }
    // таблица секций может не влезть в прочитанные 64 КиБ — дочитаем
    let need = 64 + count.saturating_mul(128);
    let table = if need > n {
        let mut buf = vec![0u8; need.saturating_sub(n)];
        match f.read(&mut buf) {
            Ok(k) if k == buf.len() => {
                head.resize(need, 0);
                head[n..].copy_from_slice(&buf);
                need
            }
            _ => return None,
        }
    } else {
        n
    };
    let mut sections = Vec::with_capacity(count);
    for i in 0..count {
        let off = 64 + i * 128;
        if off + 128 > table {
            return None;
        }
        // Python: raw.rstrip(b"\0").decode("utf-8", "replace")
        let name = String::from_utf8_lossy(&head[off..off + 64])
            .trim_end_matches('\0')
            .to_string();
        let so = u64::from_le_bytes(head[off + 64..off + 72].try_into().ok()?);
        let ss = u64::from_le_bytes(head[off + 72..off + 80].try_into().ok()?);
        sections.push((name, so, ss));
    }
    Some(BasaltHeader { total_size, sections })
}

// -------------------------------------------------------------  алиасы конфига

/// Подсказка для уникального алиаса: размер, bpw, формат кванта, тип IQ
/// (Python: `_alias_hint` + `_ALIAS_PATTERNS`). regex-крейтов в проекте нет —
/// поиск ручной, но семантика та же: левое совпадение по каждому паттерну,
/// паттерны по очереди.
fn alias_hint(name: &str) -> String {
    let low = name.to_lowercase();
    if let Some(g) = find_num_ws(&low, "gb", false) {
        return clean_group(&g);
    }
    if let Some(g) = find_num_ws(&low, "bpw", true) {
        return clean_group(&g);
    }
    if let Some(g) = find_format(&low) {
        return clean_group(&g);
    }
    if let Some(g) = find_iq(&low) {
        return clean_group(&g);
    }
    String::new()
}

/// Цифры (опционально «.цифры»), пробелы, затем `suffix` — левая позиция.
/// `(\d+(?:\.\d+)?)\s*gb` и `(\d+(?:\.\d+)?)\s*bpw` Python-версии.
fn find_num_ws(low: &str, suffix: &str, allow_frac: bool) -> Option<String> {
    let b = low.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() {
            let start = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            if allow_frac && i + 1 < b.len() && b[i] == b'.' && b[i + 1].is_ascii_digit() {
                i += 1;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let mut j = i;
            while j < b.len() && (b[j] == b' ' || b[j] == b'\t') {
                j += 1;
            }
            if low[j..].starts_with(suffix) {
                return Some(low[start..i].to_string());
            }
            // не совпало: короче цифрового отрезка совпадать не может
            // (остаток начинался бы с цифры, а не с пробела/suffix)
        } else {
            i += 1;
        }
    }
    None
}

/// Формат кванта: `(nvfp4|mxfp8|mxfp4|quasar|f8)` — левое вхождение.
/// Сравнение побайтовое: паттерны ASCII, а срез `low[i..]` по байтовому
/// индексу может попасть внутрь многобайтового символа (кириллица в имени).
fn find_format(low: &str) -> Option<String> {
    const FORMATS: [&str; 5] = ["nvfp4", "mxfp8", "mxfp4", "quasar", "f8"];
    let b = low.as_bytes();
    let mut i = 0;
    while i < b.len() {
        for f in FORMATS {
            if b[i..].starts_with(f.as_bytes()) {
                return Some(f.to_string());
            }
        }
        i += 1;
    }
    None
}

/// `(iq\d[_-][a-z0-9]+)` — левое вхождение.
fn find_iq(low: &str) -> Option<String> {
    let b = low.as_bytes();
    let mut i = 0;
    while i + 4 < b.len() {
        if b[i] == b'i' && b[i + 1] == b'q' && b[i + 2].is_ascii_digit()
            && (b[i + 3] == b'_' || b[i + 3] == b'-')
        {
            let mut j = i + 4;
            while j < b.len() && b[j].is_ascii_alphanumeric() {
                j += 1;
            }
            if j > i + 4 {
                return Some(low[i..j].to_string());
            }
        }
        i += 1;
    }
    None
}

/// `re.sub(r"[^a-z0-9]+", "-", g).strip("-")`.
fn clean_group(g: &str) -> String {
    let mut out = String::with_capacity(g.len());
    let mut prev_dash = false;
    for ch in g.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

/// Уникальный алиас: сервер запрещает одинаковые алиасы в конфиге
/// (Python: `_unique_alias`).
fn unique_alias(name: &str, family: &str, taken: &HashSet<String>) -> String {
    if !taken.contains(family) {
        return family.to_string();
    }
    let hint = alias_hint(name);
    let mut cand = if hint.is_empty() {
        family.to_string()
    } else {
        format!("{family}-{hint}")
    };
    let mut i = 2;
    while taken.contains(&cand) {
        cand = if hint.is_empty() {
            format!("{family}-{i}")
        } else {
            format!("{family}-{hint}-{i}")
        };
        i += 1;
    }
    cand.chars().take(40).collect()
}

/// Привести алиасы списка моделей к уникальным (пустые — заменить на алиас
/// семьи/«basalt»). Движок отвергает конфиг, где две модели носят одно имя:
/// `--config: 'qwen4' names two models: give each its own alias`.
/// Порядок записей и все остальные поля не меняются; None — чинить нечего.
fn dedup_model_aliases(list: &[Value]) -> Option<Vec<Value>> {
    let mut taken: HashSet<String> = HashSet::new();
    let mut out: Vec<Value> = Vec::with_capacity(list.len());
    let mut changed = false;
    for e in list {
        let mref = e.get("model").and_then(|v| v.as_str()).unwrap_or("");
        let name = Path::new(mref)
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default();
        let raw: String = e
            .get("alias")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .chars()
            .take(40)
            .collect();
        let alias = if raw.is_empty() {
            let fam = models::model_alias(&name);
            unique_alias(&name, if fam.is_empty() { "basalt" } else { &fam }, &taken)
        } else if taken.contains(&raw) {
            unique_alias(&name, &raw, &taken)
        } else {
            raw
        };
        if Some(alias.as_str()) != e.get("alias").and_then(|v| v.as_str()) {
            let mut e = e.clone();
            e["alias"] = json!(alias);
            changed = true;
            out.push(e);
        } else {
            out.push(e.clone());
        }
        taken.insert(alias);
    }
    if changed {
        Some(out)
    } else {
        None
    }
}

/// Починить уже записанный basalt_config.json (дубли алиасов после обновления
/// менеджера или ручной правки). Вызывается при старте панели и перед запуском
/// сервера; возвращает true, если конфиг был переписан.
pub fn ensure_unique_aliases(p: &paths::Paths) -> bool {
    let mut cfg = paths::read_json(&p.config);
    let Some(list) = cfg.get("models").and_then(|v| v.as_array()) else {
        return false;
    };
    let Some(fixed) = dedup_model_aliases(list) else {
        return false;
    };
    cfg["models"] = json!(fixed);
    if paths::write_json(&p.config, &cfg).is_err() {
        return false;
    }
    let _ = crate::clients::auto_refresh(p);
    true
}

/// Путь модели для basalt_config.json: относительный, если модели лежат внутри
/// папки движка, абсолютный — если на другом диске/разделе (models_dir).
/// Python: `_model_cfg_path`.
fn model_cfg_path(models_dir: &Path, engine: &Path, name: &str) -> String {
    match models_dir.strip_prefix(engine) {
        Ok(rel) => {
            let rs = rel.to_string_lossy();
            if rs.is_empty() || rs == "." {
                name.to_string()
            } else {
                format!("{rs}/{name}")
            }
        }
        Err(_) => models_dir.join(name).to_string_lossy().into_owned(),
    }
}

// -------------------------------------------------------------  конфиг сервера

/// Контекст по умолчанию для НОВОЙ записи конфига: рекомендация
/// state::ctx_advice — то же число, что карточка «Запуск» показывает как
/// «рекомендуется под это железо» (оценка по KV fp16 — дефолту движка для
/// большинства моделей). Фолбэк — физический предел пакета, затем 8192
/// (дефолт самого движка).
fn default_max_context(p: &paths::Paths, name: &str, reserve_mib: i64) -> i64 {
    let mi = model_probe_cached(&p.models.join(name));
    let mmax = mi.get("max_context").and_then(|v| v.as_i64());
    let gpu = hw::gpu_info();
    let vram_mib = gpu.mem_total.map(|b| (b >> 20) as i64);
    let (_, ram_free) = hw::read_meminfo();
    let adv = state::ctx_advice(
        &mi,
        vram_mib,
        (ram_free >> 20) as i64,
        reserve_mib,
        "fp16",
        0,
        false,
        None,
    );
    adv.get("recommend")
        .and_then(|v| v.as_i64())
        .or(mmax)
        .unwrap_or(8192)
}

/// Python: `sync_basalt_config` — конфиг со ВСЕМИ полностью скачанными моделями:
/// сервер Basalt отдаёт их все (роутер — запрос выбирает модель полем model),
/// поэтому переключение модели в приложении не требует перегенерации конфигов.
/// Существующие записи сохраняются (алиас, контекст, kv — правки пользователя),
/// новые файлы добавляются в конец; порядок записей стабилен (понятия
/// «основной модели» больше нет). Возвращает алиас первой записи (или None,
/// если моделей не осталось); Err — конфиг записать не удалось.
pub fn sync_basalt_config(app: &state::App, p: &paths::Paths) -> Result<Option<String>, String> {
    let st = settings::load(&p.settings);
    let old = paths::read_json(&p.config);

    // записи уже в конфиге — порядок сохраняем (dict Python: дубликат имени
    // обновляет значение на месте)
    let mut by_file: Vec<(String, Value)> = Vec::new();
    if let Some(list) = old.get("models").and_then(|v| v.as_array()) {
        for e in list {
            let Some(m) = e.get("model").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) else {
                continue;
            };
            let name = Path::new(m)
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_default();
            match by_file.iter_mut().find(|(n, _)| *n == name) {
                Some(slot) => slot.1 = e.clone(),
                None => by_file.push((name, e.clone())),
            }
        }
    }

    // host/port — из карточки API (единый источник истины), прочие ключи
    // секции server (web-host и т.п.) сохраняем
    let net = settings::net_settings(&st, &p.key);
    let mut srv = old
        .get("server")
        .and_then(|v| v.as_object())
        .cloned()
        .unwrap_or_default();
    srv.insert(
        "host".to_string(),
        json!(if net.mode == "lan" { "0.0.0.0" } else { "127.0.0.1" }),
    );
    srv.insert("port".to_string(), json!(net.port));

    let mut have: Vec<String> = Vec::new();
    if let Ok(rd) = fs::read_dir(&p.models) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.ends_with(".basalt") && model_file_ok(app, &p.models, &name) {
                have.push(name);
            }
        }
    }
    have.sort();

    // порядок записей стабилен: уже в конфиге — порядок сохраняем, новые — в конец
    let mut order: Vec<String> = Vec::new();
    for (n, _) in &by_file {
        if have.contains(n) && !order.contains(n) {
            order.push(n.clone());
        }
    }
    for n in &have {
        if !order.contains(n) {
            order.push(n.clone());
        }
    }

    // резерв VRAM из секции engine (тот же дефолт, что и при создании секции) —
    // для расчёта контекста по умолчанию новых записей
    let reserve_mib = old
        .get("engine")
        .and_then(|e| e.get("vram-reserve-mib"))
        .and_then(|v| v.as_i64())
        .unwrap_or(1024);

    let mut entries: Vec<Value> = Vec::new();
    let mut taken: HashSet<String> = HashSet::new();
    for name in &order {
        let existing = by_file.iter().find(|(n, _)| n == name).map(|(_, e)| e.clone());
        let mut e = match existing {
            Some(mut e) => {
                let alias = e.get("alias").and_then(|v| v.as_str()).unwrap_or("").to_string();
                if alias.is_empty() || taken.contains(&alias) {
                    let fam = models::model_alias(name);
                    let a = unique_alias(name, &fam, &taken);
                    e["alias"] = json!(a);
                }
                // легаси-контекст 8192: карточка «Запуск» такой контекст не
                // предлагает (минимальный шаг 32K), значит это старый дефолт
                // синхронизации, а не выбор пользователя. Поднимаем до
                // рекомендации, если физический предел модели выше — иначе
                // клиенты (OpenCode и другие) и дальше видят у модели 8K.
                if e.get("max-context").and_then(|v| v.as_i64()) == Some(8192) {
                    let phys = model_probe_cached(&p.models.join(name))
                        .get("max_context")
                        .and_then(|v| v.as_i64());
                    if phys.unwrap_or(0) > 8192 {
                        e["max-context"] = json!(default_max_context(p, name, reserve_mib));
                    }
                }
                e
            }
            None => {
                let fam = models::model_alias(name);
                let a = unique_alias(name, &fam, &taken);
                let mut e = json!({"model": "", "alias": a, "gpu": "0"});
                if name.to_lowercase().contains("qwen4") {
                    e["kv"] = json!("nvfp4");
                    e["max-context"] = json!(131072);
                    e["ple-io"] = json!("direct");
                    // видение включаем только пакам с секцией vision/mmproj —
                    // движок без неё при vision не стартует (тот же guard, что
                    // в launch_config; заголовок .basalt уже прочитан проверкой
                    // целостности, чтение дешёвое)
                    if models::vision_file(&p.models.join(name)) != Some(false) {
                        e["vision"] = json!("dynamic");
                    }
                } else {
                    // контекст по умолчанию — та же рекомендация, что показывает
                    // карточка «Запуск» (state::ctx_advice): самый большой шаг
                    // KV-кэша, который помещается в бюджет этого ПК, не выше
                    // физического предела модели. Раньше здесь всегда было
                    // 8192 — и клиенты (OpenCode и другие) видели у модели 8K
                    // вместо реальных сотен тысяч токенов.
                    e["max-context"] = json!(default_max_context(p, name, reserve_mib));
                }
                e
            }
        };
        let final_alias = e.get("alias").and_then(|v| v.as_str()).unwrap_or("").to_string();
        e["model"] = json!(model_cfg_path(&p.models, &p.engine, name));
        taken.insert(final_alias);
        entries.push(e);
    }

    let engine_sec = old
        .get("engine")
        .cloned()
        .unwrap_or_else(|| json!({"vram-reserve-mib": 1024}));
    let first_alias = entries
        .first()
        .and_then(|e| e.get("alias"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let new = json!({"version": 2, "models": entries, "engine": engine_sec, "server": srv});

    // Нет изменений — не пишем: каждая запись трогает mtime и зря будит
    // наблюдающее за файлом (та же идея, что skip-if-unchanged у opencode.json
    // в clients.rs). Сравнение по значению — равенство Value от порядка
    // ключей не зависит.
    if new != old {
        paths::write_json(&p.config, &new)
            .map_err(|e| format!("не удалось записать конфиг сервера: {e}"))?;
    }

    Ok(first_alias)
}

// -------------------------------------------------------------  карточка «Запуск»

/// Целое из значения тела запроса: Python `int(x)` — числа (float усекается),
/// строки с пробелами, None/мусор → None (тогда срабатывает фолбэк).
fn int_of(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

/// Python: `launch_config` — сохранить параметры запуска (модель/контекст/kv/
/// резерв VRAM/видение) в конфиг сервера и перегенерировать конфиги клиентов.
/// Вызывается с карточки «Запуск» на главной. При ошибке — человекочитаемое
/// сообщение. Параметры сохраняются для ВЫБРАННОЙ модели; порядок моделей в
/// конфиге не меняется (понятия «основной модели» больше нет).
pub fn launch_config(app: &state::App, p: &paths::Paths, body: &Value) -> (bool, String) {
    let file_raw = body.get("file").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    // Имя приходит из тела запроса — санитизируем так же, как delete_model:
    // «../» не должен выводить нас за пределы папки моделей (finding M2)
    let file = if file_raw.is_empty() {
        String::new()
    } else {
        match fmt::safe_file_name(&file_raw) {
            Some(n) => n,
            None => return (false, "Некорректное имя модели".into()),
        }
    };
    if !file.is_empty() {
        if !p.models.join(&file).exists() {
            return (false, format!("Модель {file} не найдена в папке моделей"));
        }
        let integ = model_integrity(app, &p.models, &file);
        if !integ.ok {
            // причина — из _model_integrity: «скачка прервана: X из Y» и т.п.
            return (
                false,
                format!(
                    "Модель {file} — {}",
                    integ.reason.as_deref().unwrap_or("докачана не полностью")
                ),
            );
        }
        let _ = sync_basalt_config(app, p);
    }
    let cfg = paths::read_json(&p.config);
    let list = cfg.get("models").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    if list.is_empty() {
        return (
            false,
            "В конфиге сервера нет моделей — сначала скачайте модель (раздел «Модели»)".into(),
        );
    }
    // выбранная модель — её запись в конфиге (поиск по имени файла); если
    // файла нет в конфиге, Python остаётся на первой записи
    let mut idx = 0usize;
    if !file.is_empty() {
        if let Some(i) = list.iter().position(|e| {
            Path::new(e.get("model").and_then(|v| v.as_str()).unwrap_or(""))
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
                .as_deref()
                == Some(file.as_str())
        }) {
            idx = i;
        }
    }
    let mut m = list[idx].clone();

    // UI шлёт alias из cards.models.installed; если он устарел и совпадает с
    // алиасом другой модели, движок не примет конфиг — сделаем его уникальным
    let sel_name = Path::new(m.get("model").and_then(|v| v.as_str()).unwrap_or(""))
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_default();
    let taken: HashSet<String> = list
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != idx)
        .filter_map(|(_, e)| e.get("alias").and_then(|v| v.as_str()))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let alias = {
        let raw = body
            .get("alias")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| m.get("alias").and_then(|v| v.as_str()).filter(|s| !s.is_empty()))
            .unwrap_or("basalt");
        let a: String = raw.trim().chars().take(32).collect();
        let a = if a.is_empty() { "basalt".to_string() } else { a };
        if taken.contains(&a) {
            unique_alias(&sel_name, &a, &taken)
        } else {
            a
        }
    };

    let ctx = int_of(body.get("max_context"))
        .or_else(|| int_of(m.get("max-context")).filter(|v| *v != 0))
        .unwrap_or(8192);
    if ctx <= 0 || ctx > 1_048_576 {
        return (false, "Некорректный размер контекста".into());
    }

    // физический потолок контекста — у выбранной модели (её заголовок читаем
    // дёшево; model_info() смотрит на первую в конфиге — не она)
    let sel_path = model_path(p, m.get("model").and_then(|v| v.as_str()).unwrap_or(""));
    if sel_path.exists() {
        let mmax = model_probe(&sel_path)
            .get("max_context")
            .and_then(|v| v.as_i64());
        if let Some(mm) = mmax {
            if ctx > mm {
                return (
                    false,
                    format!(
                        "Модель физически поддерживает максимум {} токенов ({}) \
                         — с большим контекстом сервер не запустится",
                        fmt_ctx(mm),
                        mm
                    ),
                );
            }
        }
    }

    let kv = body
        .get("kv")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| m.get("kv").and_then(|v| v.as_str()).filter(|s| !s.is_empty()))
        .unwrap_or("nvfp4")
        .to_string();
    if !is_kv(&kv) {
        return (false, format!("Неизвестное значение kv: {kv}"));
    }
    // движок строги к KV по семействам: чужое значение он отвергнет при
    // старте — ловим здесь, с перечнем принятых форматов
    if let Some(supported) = kv_supported(&sel_name) {
        if !supported.contains(&kv.as_str()) {
            return (
                false,
                format!(
                    "Модель {sel_name} не поддерживает kv {kv} (принимает: {})",
                    supported.join(", ")
                ),
            );
        }
    }

    let reserve = int_of(body.get("vram_reserve_mib"))
        .or_else(|| {
            int_of(cfg.get("engine").and_then(|e| e.get("vram-reserve-mib"))).filter(|v| *v != 0)
        })
        .unwrap_or(1024);
    if reserve < 0 || reserve > 16_384 {
        return (false, "Некорректный резерв VRAM (0–16384 MiB)".into());
    }
    // резерв ОЗУ и число потоков — как headroom у Strata (режимы shared/full)
    let ram_reserve = int_of(body.get("ram_reserve_mib"))
        .or_else(|| int_of(cfg.get("engine").and_then(|e| e.get("ram-reserve-mib"))))
        .unwrap_or(0);
    if ram_reserve < 0 || ram_reserve > 65_536 {
        return (false, "Некорректный резерв ОЗУ (0–65536 MiB)".into());
    }
    let pool_workers = int_of(body.get("pool_workers"))
        .or_else(|| int_of(cfg.get("engine").and_then(|e| e.get("pool-workers"))))
        .unwrap_or(0);
    if pool_workers < 0 || pool_workers > 4096 {
        return (false, "Некорректное число потоков (0–4096)".into());
    }

    // видение: ключ есть в теле только если карточка «Запуск» его отдала;
    // включать можно лишь модели с секцией vision/mmproj — движок иначе не стартует
    let mut vision: Option<String> = None;
    if body.get("vision").is_some() {
        let want = body.get("vision").and_then(|v| v.as_bool()).unwrap_or(false);
        let vfile = model_path(p, m.get("model").and_then(|v| v.as_str()).unwrap_or(""));
        if want && models::vision_file(&vfile) == Some(false) {
            let name = vfile
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_default();
            return (
                false,
                format!("Модель {name} не поддерживает изображения — видение для неё не включается"),
            );
        }
        vision = Some(if want { "dynamic" } else { "off" }.to_string());
    }

    m["alias"] = json!(alias);
    m["max-context"] = json!(ctx);
    m["kv"] = json!(kv);
    if let Some(v) = &vision {
        m["vision"] = json!(v);
    }
    let mut cfg2 = cfg;
    let mut engine = cfg2
        .get("engine")
        .and_then(|v| v.as_object())
        .cloned()
        .unwrap_or_default();
    engine.insert("vram-reserve-mib".to_string(), json!(reserve));
    if ram_reserve > 0 {
        engine.insert("ram-reserve-mib".to_string(), json!(ram_reserve));
    }
    if pool_workers > 0 {
        engine.insert("pool-workers".to_string(), json!(pool_workers));
    }
    cfg2["engine"] = Value::Object(engine);
    // Выбранную запись ставим первой: `basalt serve` при старте предзагружает
    // ПЕРВУЮ модель конфига (serve/server.py: router.preload(first)), и раньше
    // запуск «четвёрки» поднимал «тройку-восемь» — модель из начала списка
    // (обращение пользователя 25.12). Порядок остальных записей не меняем.
    let mut new_models = list;
    new_models[idx] = m;
    if idx > 0 {
        new_models.swap(0, idx);
    }
    cfg2["models"] = json!(new_models);
    let _ = paths::write_json(&p.config, &cfg2);
    // Запоминаем последнюю запущенную модель: вкладка «Главная» подставит её
    // по умолчанию при следующем запуске панели (state.rs читает из settings.json)
    if !file.is_empty() {
        let _ = settings::save(&p.settings, &[("last_model", json!(file))]);
    }
    // конфиги клиентов: автоперегенерация, если включена (в Python — try/except
    // и к ответу не ведёт)
    let _ = crate::clients::auto_refresh(&p);

    let mut msg = format!(
        "Сохранено: {alias}, контекст {}, kv {kv}, резерв VRAM {reserve} MiB",
        fmt_ctx(ctx)
    );
    if ram_reserve > 0 {
        msg.push_str(format!(", резерв ОЗУ {ram_reserve} MiB").as_str());
    }
    if pool_workers > 0 {
        msg.push_str(format!(", потоков {pool_workers}").as_str());
    }
    if let Some(v) = &vision {
        msg.push_str(if v == "dynamic" { ", видение включено" } else { ", видение выключено" });
    }
    (true, msg + ". Перезапустите сервер, чтобы применить")
}

/// Путь модели из записи конфига: абсолютный — как есть, относительный —
/// внутри папки движка (Python: `Path(mref).is_absolute()` / `BASALT / mref`;
/// на Windows абсолютными считаются и «C:\…», и UNC).
fn model_path(p: &paths::Paths, rel: &str) -> PathBuf {
    if Path::new(rel).is_absolute() {
        PathBuf::from(rel)
    } else {
        p.engine.join(rel)
    }
}

// -------------------------------------------------------------  удаление модели

/// Python: `delete_model` — удаляет файл модели. Запущенную сейчас модель
/// (её держит движок) удалить нельзя: сначала остановите сервер или запустите
/// другую модель. Файл, который сейчас скачивается, тоже защищён.
pub fn delete_model(app: &state::App, p: &paths::Paths, name: &str) -> (bool, String) {
    // имя приходит из тела запроса: оставляем только последнюю компоненту,
    // чтобы «../» не вывело нас за пределы папки моделей
    let safe_name = match fmt::safe_file_name(name) {
        Some(n) => n,
        None => return (false, "Некорректное имя модели".into()),
    };
    let name = safe_name.as_str();
    let path = p.models.join(name);
    if models::running_model_file(p).as_deref() == Some(name) {
        return (
            false,
            format!(
                "Модель {name} сейчас запущена — остановите сервер Basalt \
                 (или запустите другую модель), потом удаляйте"
            ),
        );
    }
    // во время закачки сначала отменяем задачу и ждём её выхода: воркер
    // удалит недокачанный файл сам — иначе полоса останется в каталоге и
    // «Продолжить» начнёт закачку с нуля
    let mut cancelled = false;
    if dl::live_for(app, name) {
        let _ = dl::stop_download(app, Some(name));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while dl::live_for(app, name) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        cancelled = !dl::live_for(app, name);
    }
    if dl::live_for(app, name) {
        return (false, "Файл сейчас скачивается — сначала остановите загрузку".into());
    }
    if cancelled {
        // полоса в каталоге исчезает сразу, не дожидаясь DL_SHOW_DONE
        dl::drop_row(app, name);
    }
    let existed = path.exists();
    if !existed && !cancelled {
        return (false, "Файл не найден".into());
    }
    let size = if existed {
        path.metadata().map(|m| m.len()).unwrap_or(0)
    } else {
        0
    };
    if existed {
        if let Err(e) = fs::remove_file(&path) {
            // Windows: файл занят процессом — unlink бросает ошибку; говорим честно
            return (false, format!("Не удалось удалить {name}: {e}"));
        }
    }
    let mut msg = if cancelled && !existed {
        format!("Удалён {name} — закачка отменена, недокачанный файл удалён")
    } else {
        format!("Удалён {name} ({})", fmt::human(size as i64, "ru"))
    };
    match sync_basalt_config(app, p) {
        Ok(Some(_)) => {
            // Как и все остальные мутации (dl.rs, paths.rs, карточки): sync + auto_refresh
            // парой. Без auto_refresh сообщение врёт («конфиги клиентов обновлены»), а
            // удалённая модель останется в opencode.json и других записанных конфигах
            // до следующего события.
            let _ = crate::clients::auto_refresh(p);
            msg.push_str(". Конфиг сервера и конфиги клиентов обновлены под оставшиеся модели");
        }
        Ok(None) => {}
        Err(e) => msg.push_str(&format!(". ВНИМАНИЕ: {e} — файл модели уже удалён с диска")),
    }
    (true, msg)
}

// -------------------------------------------------------------  карточка API

/// Python: `_net_action` — режим («local»/«lan»), порт и вкл/выкл ключа.
/// Ответ может содержать новый `key` (для поля ввода UI).
pub fn net_action(app: &state::App, p: &paths::Paths, body: &Value) -> Value {
    let st = settings::load(&p.settings);
    let ns = settings::net_settings(&st, &p.key);
    let mode = body
        .get("mode")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(ns.mode.as_str())
        .to_string();
    if mode != "local" && mode != "lan" {
        return json!({"ok": false, "message": "Неизвестный режим доступа"});
    }

    // Python: int(body.get("port") or ns["port"]) — пустые/нулевые значения
    // считаются «не задано», нечитаемая строка — ошибка
    let port: i64 = match body.get("port") {
        None => ns.port as i64,
        Some(v) => {
            let empty = match v {
                Value::Null => true,
                Value::Bool(b) => !*b,
                Value::Number(n) => n.as_f64() == Some(0.0),
                Value::String(s) => s.trim().is_empty(),
                _ => true,
            };
            if empty {
                ns.port as i64
            } else {
                match int_of(Some(v)) {
                    Some(pt) => pt,
                    None => return json!({"ok": false, "message": "Некорректный порт"}),
                }
            }
        }
    };
    if !(1024..=65535).contains(&port) {
        return json!({"ok": false, "message": "Порт должен быть в диапазоне 1024–65535"});
    }

    let key_action = body.get("key").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let mut key = ns.key.clone();
    let mut fresh = false;
    match key_action.as_str() {
        "on" if key.is_empty() => {
            key = gen_key();
            fresh = true;
        }
        "regen" => {
            key = gen_key();
            fresh = true;
        }
        "set" => {
            key = body
                .get("key_value")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .chars()
                .take(128)
                .collect();
            if key.is_empty() {
                return json!({
                    "ok": false,
                    "message": "Пустой ключ — включите ключ-переключатель или сгенерируйте"
                });
            }
        }
        "off" => key = String::new(),
        _ => {}
    }

    settings::save(&p.settings, &[("net_host", json!(mode)), ("net_port", json!(port))]);
    // Файл ключа — источник истины, поэтому пишем его при любом действии с ключом
    if key_action == "off" {
        let _ = fs::remove_file(&p.key);
    } else if matches!(key_action.as_str(), "on" | "set" | "regen") && !key.is_empty() {
        write_key_file(&p.key, &key);
    }

    // host/port сервера зависят от этих настроек — обновляем конфиг сервера;
    // конфиги клиентов — автоперегенерация, если включена (в Python обёрнуты
    // в try/except)
    let _ = sync_basalt_config(app, p);
    let _ = crate::clients::auto_refresh(p);

    let where_ = if mode == "lan" {
        match hw::lan_ip() {
            Some(ip) => format!("http://{ip}:{port}"),
            None => format!("http://{}:{port}", crate::state::NET_HOST_LOCAL),
        }
    } else {
        format!("http://{}:{port}", crate::state::NET_HOST_LOCAL)
    };
    let mut out = json!({
        "ok": true,
        "message": format!("Сервер: {where_}{}", if key.is_empty() { ", без ключа" } else { ", ключ включён" }),
    });
    if fresh && !key.is_empty() {
        out["key"] = json!(key);
    }
    out
}

/// Ключ формата макета: «basalt-» + 12 hex (Python: `secrets.token_hex(6)`).
/// Unix — /dev/urandom (os.urandom); Windows — BCryptGenRandom (системный
/// ДСЧ), при отказе — время+pid (лучше нулей, но это уже расхождение с
/// Python, который на Windows просто не сломался бы).
fn gen_key() -> String {
    let mut b = [0u8; 6];
    #[cfg(unix)]
    {
        if let Ok(mut f) = fs::File::open("/dev/urandom") {
            let _ = f.read_exact(&mut b);
        }
    }
    #[cfg(windows)]
    {
        // BCRYPT_USE_SYSTEM_PREFERRED_RNG = 0x2; hAlgorithm = NULL — системный
        // алгоритм (аналог os.urandom у Python)
        let rc = unsafe { BCryptGenRandom(std::ptr::null_mut(), b.as_mut_ptr(), 6, 0x2) };
        if rc != 0 {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0);
            let mix = (nanos ^ ((std::process::id() as u64) << 32)) .to_le_bytes();
            b.copy_from_slice(&mix[..6]);
        }
    }
    format!("basalt-{}", sha::hex(&b))
}

#[cfg(windows)]
unsafe extern "system" {
    fn BCryptGenRandom(
        h_algorithm: *mut std::ffi::c_void,
        pb_buffer: *mut u8,
        cb_buffer: u32,
        ul_flags: u32,
    ) -> i32;
}

/// Python: `_write_key_file` — файл ключа с правами 0600.
/// На Windows chmod почти no-op (Python: «не страшно») — пишем без мод.
fn write_key_file(path: &Path, key: &str) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        if let Ok(mut f) = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
        {
            let _ = f.write_all(format!("{key}\n").as_bytes());
        }
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    #[cfg(windows)]
    {
        if let Ok(mut f) = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)
        {
            let _ = f.write_all(format!("{key}\n").as_bytes());
        }
    }
}

// -------------------------------------------------------------  свойства модели

/// Python: `model_info` — свойства основной модели (первая в конфиге); кэш по
/// пути+размеру+mtime — заголовок читается мгновенно, но на каждый опрос
/// состояния это не нужно.
pub(crate) fn model_info(p: &paths::Paths, config: &Value) -> Option<Value> {
    let rel = config
        .get("models")
        .and_then(|v| v.as_array())?
        .first()
        .and_then(|e| e.get("model"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if rel.is_empty() {
        return None;
    }
    let path = if rel.starts_with('/') {
        PathBuf::from(rel)
    } else {
        p.engine.join(rel)
    };
    if !path.exists() {
        return None;
    }
    let st = path.metadata().ok()?;
    let size = st.len() as i64;
    let mtime = st.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs_f64();
    let cache = paths::read_json(&p.model_info);
    let cache_ok = cache.get("path").and_then(|v| v.as_str()) == Some(path.to_string_lossy().as_ref())
        && cache.get("size").and_then(|v| v.as_i64()) == Some(size)
        && cache.get("mtime").and_then(|v| v.as_f64()).map(|f| f as i64) == Some(mtime as i64)
        && cache.get("info").map(|i| !i.is_null()).unwrap_or(false);
    if cache_ok {
        return cache.get("info").cloned();
    }
    let info = model_probe(&path);
    let _ = paths::write_json(
        &p.model_info,
        &json!({"path": path.to_string_lossy(), "size": size, "mtime": mtime, "info": info}),
    );
    Some(info)
}

/// Кэш проб модели в памяти: путь → (размер, mtime, характеристики).
fn probe_cache() -> &'static Mutex<HashMap<String, (i64, i64, Value)>> {
    static C: OnceLock<Mutex<HashMap<String, (i64, i64, Value)>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// [`model_probe`] с кэшем в памяти (ключ — путь, инвалидация — размер и mtime).
/// Нужен для совета контекста по КАЖДОЙ установленной модели: без кэша каждый
/// снимок состояния (раз в секунду) читал бы заголовки всех паков. Для
/// отсутствующего/нечитаемого файла — `{"max_context": null, "kv_bpt": {}}`.
pub(crate) fn model_probe_cached(path: &Path) -> Value {
    let Ok(md) = fs::metadata(path) else {
        return json!({"max_context": Value::Null, "kv_bpt": {}});
    };
    let size = md.len() as i64;
    let mtime = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let key = path.to_string_lossy().into_owned();
    {
        let c = probe_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some((s, mt, info)) = c.get(&key) {
            if *s == size && *mt == mtime {
                return info.clone();
            }
        }
    }
    let info = model_probe(path);
    if let Ok(mut c) = probe_cache().lock() {
        c.insert(key, (size, mtime, info.clone()));
    }
    info
}

/// Из секции `meta` контейнера читаем JSON-метаданные (Python: `_basalt_meta`
/// поверх `_basalt_sections`). Ограничение размера секции — наша защита:
/// у Python его нет, но meta у настоящих паков Kilobyты.
fn basalt_meta(path: &Path) -> Value {
    let Some(h) = basalt_header(path) else {
        return json!({});
    };
    let Some((so, ss)) = h
        .sections
        .iter()
        .find(|(name, _, _)| name == "meta")
        .map(|(_, o, s)| (*o, *s))
    else {
        return json!({});
    };
    if ss == 0 || ss > (1 << 26) {
        return json!({});
    }
    let Ok(mut f) = fs::File::open(path) else {
        return json!({});
    };
    if f.seek(SeekFrom::Start(so)).is_err() {
        return json!({});
    }
    let mut buf = vec![0u8; ss as usize];
    if f.read_exact(&mut buf).is_err() {
        return json!({});
    }
    serde_json::from_slice::<Value>(&buf)
        .ok()
        .filter(|v| v.is_object())
        .unwrap_or(json!({}))
}

/// Python: `_model_probe` — физические свойства модели из GGUF-метаданных:
/// максимум контекста и размер KV на токен (сколько MiB добавит контекст).
pub fn model_probe(path: &Path) -> Value {
    let meta = basalt_meta(path);
    // в v2 gguf_kv — вложенный словарь; запасной вариант — плоские ключи gguf_kv.*
    let g: Vec<(String, Value)> = match meta.get("gguf_kv") {
        Some(Value::Object(map)) => map.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        _ => meta
            .as_object()
            .map(|obj| {
                obj.iter()
                    .filter(|(k, v)| {
                        k.starts_with("gguf_kv.") && (v.is_number())
                    })
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect()
            })
            .unwrap_or_default(),
    };
    let gval = |suffix: &str| -> Option<i64> {
        g.iter()
            .find(|(k, _)| k.ends_with(suffix))
            .and_then(|(_, v)| int_of(Some(v)))
    };

    let mut max_context: Option<i64> = None;
    for (k, v) in &g {
        if k.ends_with(".context_length") {
            if let Some(n) = int_of(Some(v)) {
                max_context = Some(max_context.unwrap_or(0).max(n));
            }
        }
    }

    let mut kv_bpt = Map::new();
    if let (Some(blocks), Some(interval), Some(hkv), Some(klen), Some(vlen)) = (
        gval(".block_count"),
        gval(".full_attention_interval"),
        gval(".attention.head_count_kv"),
        gval(".attention.key_length"),
        gval(".attention.value_length"),
    ) {
        if blocks != 0 && interval != 0 && hkv != 0 && klen != 0 && vlen != 0 {
            let attn = (blocks / interval).max(1); // слои полного внимания
            let vpt = attn as f64 * hkv as f64 * (klen as f64 + vlen as f64);
            for (name, bits) in KV_BITS {
                kv_bpt.insert(name.to_string(), json!(fmt::round1(vpt * bits / 8.0)));
            }
        }
    }

    let name = path
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut info = json!({"name": name, "max_context": max_context, "kv_bpt": Value::Object(kv_bpt)});
    if let Some(gib) = gb_from_name(&name) {
        info["vram_class_gib"] = json!(gib);
    }
    info
}

/// `re.search(r"(\d+(?:\.\d+)?)\s*GB", name, re.I)` — класс видеокарты из имени.
fn gb_from_name(name: &str) -> Option<f64> {
    let b = name.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() {
            let start = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            if i + 1 < b.len() && b[i] == b'.' && b[i + 1].is_ascii_digit() {
                i += 1;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let mut j = i;
            while j < b.len() && (b[j] == b' ' || b[j] == b'\t') {
                j += 1;
            }
            if name[j..].get(..2).map(|s| s.eq_ignore_ascii_case("GB")).unwrap_or(false) {
                return name[start..i].parse().ok();
            }
        } else {
            i += 1;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fmt_ctx_как_у_python() {
        assert_eq!(fmt_ctx(32768), "32K");
        assert_eq!(fmt_ctx(131072), "128K");
        assert_eq!(fmt_ctx(1048576), "1M");
        assert_eq!(fmt_ctx(1572864), "1M"); // 1.5M — Python целочисленно
    }

    #[test]
    fn подсказки_алиаса() {
        // _ALIAS_PATTERNS: gb, bpw, форматы, iq — левое совпадение по очереди.
        // Векторы сверены с самой Python-панелью (_alias_hint).
        assert_eq!(alias_hint("Qwen4-35B-A3B-STQ-2.750bpw-12GB.basalt"), "12");
        assert_eq!(alias_hint("Model-IQ4_XS.basalt"), "iq4-xs");
        assert_eq!(alias_hint("Model-NVFP4.basalt"), "nvfp4");
        assert_eq!(alias_hint("DeepSeek-V4.1-IQ2_XXS.basalt"), "iq2-xxs");
        assert_eq!(alias_hint("Plain-Model.basalt"), "");
        assert_eq!(alias_hint("2.500bpw-8GB.basalt"), "8"); // gb ищется раньше bpw
        assert_eq!(alias_hint("fp8-модель.basalt"), "", "«fp8» — не «f8»");
        assert_eq!(alias_hint("Model-F8.basalt"), "f8");
        assert_eq!(alias_hint("Gemma-4-31B-it-NVFP4-F8.basalt"), "nvfp4", "формат левее");
    }

    #[test]
    fn уникальный_алиас() {
        let mut taken = HashSet::new();
        assert_eq!(unique_alias("a.basalt", "qwen4", &taken), "qwen4");
        taken.insert("qwen4".to_string());
        assert_eq!(unique_alias("Qwen4-8GB.basalt", "qwen4", &taken), "qwen4-8");
        taken.insert("qwen4-8".to_string());
        assert_eq!(unique_alias("Qwen4-8GB.basalt", "qwen4", &taken), "qwen4-8-2");
    }

    /// Две модели Qwen4 с одинаковым алиасом: движок отказывается стартовать.
    /// Починка при старте/запуске делает алиасы уникальными, сохраняя порядок,
    /// настройки движка и уже уникальные алиасы.
    #[test]
    fn уникальные_алиасы_при_старте() {
        let _lock = paths::TEST_ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let list = json!([
            {"model": "models/Qwen4-35B-A3B-STQ-2.750bpw-12GB.basalt", "alias": "qwen4"},
            {"model": "models/Qwen4-35B-A3B-NVFP4.basalt", "alias": "qwen4"},
            {"model": "models/Qwen3.8-FN-UD-IQ3_XXS.basalt", "alias": "qwen38-fn"}
        ]);
        let arr = list.as_array().unwrap();
        let fixed = dedup_model_aliases(arr).expect("дубль должен чиниться");
        assert_eq!(fixed[0]["alias"], "qwen4");
        assert_eq!(fixed[1]["alias"], "qwen4-nvfp4");
        assert_eq!(fixed[2]["alias"], "qwen38-fn");
        assert!(dedup_model_aliases(&fixed).is_none(), "повторный вызов ничего не меняет");

        let dir = std::env::temp_dir().join("basalt-cfg-test-aliases");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut p = paths::Paths::new(&json!({}));
        p.root = dir.clone();
        p.engine = dir.clone();
        p.models = dir.join("models");
        p.config = dir.join("basalt_config.json");
        // settings — тоже в песочнице: ensure_unique_aliases зовёт auto_refresh,
        // и он не должен читать настоящий settings.json с client_auto.
        p.settings = dir.join("settings.json");
        paths::write_json(
            &p.config,
            &json!({
                "version": 2,
                "models": arr,
                "engine": {"vram-reserve-mib": 614, "ram-reserve-mib": 7879, "pool-workers": 24}
            }),
        )
        .unwrap();
        assert!(ensure_unique_aliases(&p));
        let cfg = paths::read_json(&p.config);
        assert_eq!(cfg["models"][1]["alias"], "qwen4-nvfp4");
        assert_eq!(cfg["engine"]["ram-reserve-mib"], 7879);
        assert!(!ensure_unique_aliases(&p));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn путь_модели_в_конфиге() {
        // Сравниваем пути, а не строки: на Windows разделитель — обратный слеш.
        let eng = Path::new("/home/u/Basalt");
        assert_eq!(model_cfg_path(&eng.join("models"), eng, "m.basalt"), "models/m.basalt");
        assert_eq!(model_cfg_path(eng, eng, "m.basalt"), "m.basalt");
        assert_eq!(
            Path::new(&model_cfg_path(Path::new("/data/models"), eng, "m.basalt")),
            Path::new("/data/models").join("m.basalt")
        );
    }

    #[test]
    fn gb_из_имени() {
        assert_eq!(gb_from_name("Qwen4-35B-A3B-STQ-2.500bpw-8GB.basalt"), Some(8.0));
        assert_eq!(gb_from_name("Model-2.75 GB.basalt"), Some(2.75));
        assert_eq!(gb_from_name("NoSize.basalt"), None);
    }

    /// Синтетический контейнер BASALTMF v2: магия 8 + версия u32 + число секций
    /// u32 + total_size u64 + 40 резерва (= 64 байта), затем таблица секций по
    /// 128 байт (имя 64, смещение u64, размер u64, 48 резерва) и тело файла.
    fn synth_basalt(total: u64, sections: &[(u64, u64)], body_len: usize) -> Vec<u8> {
        let mut v = Vec::with_capacity(64 + sections.len() * 128 + body_len);
        v.extend_from_slice(b"BASALTMF");
        v.extend_from_slice(&2u32.to_le_bytes());
        v.extend_from_slice(&(sections.len() as u32).to_le_bytes());
        v.extend_from_slice(&total.to_le_bytes());
        v.extend_from_slice(&[0u8; 40]);
        for (i, (off, sz)) in sections.iter().enumerate() {
            let name = format!("sec{i}");
            let mut rec = [0u8; 128];
            rec[..name.len()].copy_from_slice(name.as_bytes());
            rec[64..72].copy_from_slice(&off.to_le_bytes());
            rec[72..80].copy_from_slice(&sz.to_le_bytes());
            v.extend_from_slice(&rec);
        }
        v.extend(std::iter::repeat(0xABu8).take(body_len));
        v
    }

    /// Готовность пакета по заголовку — фикс бага «Qwen4 STQ не считается
    /// готовой»: каталожные байты устаревают при перевыкладке на HF, а
    /// заголовок самого файла — источник истины. Ядро `_model_integrity`
    /// (integrity_core) — без каталога и MU: want задаётся явно.
    #[test]
    fn готовность_по_заголовку_basaltmf() {
        let dir = std::env::temp_dir().join("basalt-cfg-test-header");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pack.basalt");
        let total = 192u64 + 1000; // заголовок 64 + таблица одной секции 128

        // целый пак: размер == total_size, секция внутри файла — готов
        fs::write(&path, synth_basalt(total, &[(192, 1000)], 1000)).unwrap();
        let h = basalt_header(&path).expect("заголовок должен читаться");
        assert_eq!(h.total_size, total);
        assert_eq!(h.sections[0].0, "sec0");
        let integ = integrity_core(&path, total, 0);
        assert!(integ.ok, "целый пак готов");
        assert_eq!(integ.expected, Some(total));
        assert_eq!(integ.reason, None);

        // секция выходит за конец файла — не готов
        fs::write(&path, synth_basalt(total, &[(192, 5000)], 1000)).unwrap();
        assert!(!integrity_core(&path, total, 0).ok, "секция за границей");

        // файл короче total_size — «скачка прервана» с процентом
        // (total = 1192; половина = 596 Б = «596 Б», итог = «1.2 КБ»)
        fs::write(&path, synth_basalt(total, &[(192, 1000)], 1000))
            .unwrap();
        let integ = integrity_core(&path, total / 2, 0);
        assert!(!integ.ok);
        assert_eq!(
            integ.reason.as_deref(),
            Some("скачка прервана: 596 Б из 1.2 КБ — «Скачать» продолжит с того же места")
        );
        assert_eq!(integ.percent, Some(50.0));

        // файл длиннее total_size — «файл повреждён»
        fs::write(&path, synth_basalt(total - 1, &[(192, 999)], 999)).unwrap();
        let integ = integrity_core(&path, total, 0);
        assert!(!integ.ok);
        assert!(integ.reason.as_deref().unwrap().starts_with("файл повреждён:"));

        // без внятного заголовка: не из каталога (want=0) — любой непустой готов
        fs::write(&path, b"any-bytes").unwrap();
        let integ = integrity_core(&path, 9, 0);
        assert!(integ.ok, "не из каталога, непустой");
        assert_eq!(integ.expected, None);
        let integ = integrity_core(&path, 0, 0);
        assert!(!integ.ok);
        assert_eq!(integ.reason.as_deref(), Some("файл пустой"));

        // из каталога (want>0) без читаемого заголовка: размер против want
        fs::write(&path, b"junk").unwrap();
        assert!(!integrity_core(&path, 4, 1000).ok, "короче каталога — не готов");
        assert!(integrity_core(&path, 1000, 1000).ok, "размер дорос до каталога");
        let integ = integrity_core(&path, 4, 1000);
        assert!(integ.reason.as_deref().unwrap().starts_with("файл повреждён или докачан не полностью"));

        let _ = fs::remove_dir_all(&dir);
    }

    /// Ожидаемый размер и процент — из заголовка первым делом; фолбэк на want.
    #[test]
    fn ожидаемый_размер_из_заголовка() {
        let dir = std::env::temp_dir().join("basalt-cfg-test-expected");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pack.basalt");
        let total = 192u64 + 500;
        fs::write(&path, synth_basalt(total, &[(192, 500)], 500)).unwrap();
        assert_eq!(integrity_core(&path, total, 999).expected, Some(total));
        // заголовок не читается — expected из want (каталог/HF)
        fs::write(&path, b"xx").unwrap();
        assert_eq!(integrity_core(&path, 2, 777).expected, Some(777));
        let _ = fs::remove_dir_all(&dir);
    }

    /// Число секций вне диапазона (0 или > 65536) — заголовок нечитаем
    /// (Python: `not (0 < n <= 65536)` → None).
    #[test]
    fn ноль_секций_заголовок_не_читается() {
        let dir = std::env::temp_dir().join("basalt-cfg-test-n0");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pack.basalt");
        // магия + версия + n=0 + total + резерв
        let mut v = Vec::new();
        v.extend_from_slice(b"BASALTMF");
        v.extend_from_slice(&2u32.to_le_bytes());
        v.extend_from_slice(&0u32.to_le_bytes());
        v.extend_from_slice(&500u64.to_le_bytes());
        v.extend_from_slice(&[0u8; 40]);
        fs::write(&path, v).unwrap();
        assert!(basalt_header(&path).is_none());
        let _ = fs::remove_dir_all(&dir);
    }
}