//! Community-паки: обнаружение, семьи, тексты и столбик памяти (партия W10-parity).
//!
//! Python: `EXTRA_REPOS`/`FAMILY_RU`/`_UNC_MARKERS`/`_ORIGINAL_PREFIXES`
//! (секция 1), `_infer_pack_family`/`_pack_is_original`/`_added_pack_texts`
//! (секция 7b), `_pack_memory` + `_MEM_NOTE`/`_KV_CLAUSE` (секция 10b),
//! строка каталога для добавленного пака в `catalog_list`.
//!
//! Все функции чистые: векторы юнит-тестов сняты запуском самой Python-панели.

use serde_json::{json, Map, Value};

use crate::fmt;

/// Community-репозитории для обнаружения («Обновить модели»). Порядок списка —
/// приоритет при дедупликации: самый каноничный пак идёт выше.
pub const EXTRA_REPOS: [&str; 11] = [
    "Shockem/Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S-Q8PLE-Basalt",
    "Shockem/Qwen3.8-Flash-Next-GSQ-RCO-abliterated-IQ3_S-Q8PLE-Basalt",
    "reitsu333/Qwen4-35B-A3B-GSQ-RCO-IQ3_S-Basalt",
    "reitsu333/Qwen4-35B-A3B-GSQ-RCO-Abliterated-IQ3_S-Q8PLE-Basalt",
    "willfalco/Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S-Basalt",
    "DarkKitsune/Swift-1.5-Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S_G8-PLEQ8_0",
    "bleachht/Huihui-Qwen3.8-Flash-Next-abliterated-v2-Swift-GSQ-RCO-IQ3_S-MLfix-Basalt",
    "roofkid/Qwen4-35B-A3B-GSQ-RCO-IQ3_S-Basalt",
    "knoopx/Swift-1.5-FN-GSQ-RCO-IQ3_S-Basalt",
    "jonathan-golden/Swift-1.5-FN-GSQ-RCO-IQ3_S-Basalt",
    "vincespeed/QFN-3.8-IQ3_S-MTP.basalt",
];

/// Русские названия БАЗОВЫХ семейств — заголовки аккордеонов каталога
/// (Python: `FAMILY_RU`).
const FAMILY_RU: [(&str, &str); 9] = [
    ("qwen4", "Qwen4 35B"),
    ("qwen38-27b", "Qwen3.8 27B"),
    ("qwen36", "Qwen3.6 35B"),
    ("qwen38-fn", "Qwen3.8 Flash-Next"),
    ("deepseek41", "DeepSeek V4.1 Flash"),
    ("hy4", "Hy4 flash"),
    ("inkling2", "Inkling 2 Mini"),
    ("ernie55", "ERNIE 5.5 Flash"),
    ("gemma4", "Gemma 4"),
];

/// Имя базовой семьи для заголовка аккордеона (Python: `FAMILY_RU.get(base, base)`).
pub fn family_ru(base: &str) -> String {
    FAMILY_RU
        .iter()
        .find(|(k, _)| *k == base)
        .map(|(_, v)| v.to_string())
        .unwrap_or_else(|| base.to_string())
}

/// Маркеры «без цензуры» в имени файла (Python: `_UNC_MARKERS`).
const UNC_MARKERS: [&str; 9] = [
    "abliterated",
    "-abl",
    "abl-",
    "uncensored",
    "unbound",
    "heretic",
    "huihui",
    "strata",
    "unc-",
];

/// Семья → имена, с которых начинается «оригинальный» пак базовой модели
/// (Python: `_ORIGINAL_PREFIXES`).
const ORIGINAL_PREFIXES: [(&str, &[&str]); 9] = [
    ("qwen4", &["qwen4-35b-a3b"]),
    ("qwen38-fn", &["qwen3.8-fn", "qwen3.8-flash-next"]),
    ("qwen38-27b", &["qwen3.8-27b"]),
    ("qwen36", &["qwen3.6-"]),
    ("deepseek41", &["deepseek-v4.1"]),
    ("hy4", &["hy4-"]),
    ("inkling2", &["inkling-2"]),
    ("ernie55", &["ernie-5.5"]),
    ("gemma4", &["gemma-4"]),
];

/// Семья обнаруженного пака по имени файла: (base, kind). kind — «unc»,
/// если в имени маркер снятия цензуры; неизвестная семья получает собственную
/// базу (слаг из имени) — свой раздел в каталоге.
/// Python: `_infer_pack_family`.
pub fn infer_pack_family(file: &str) -> (String, String) {
    // Python: file.lower()
    let low = file.to_lowercase().into_bytes();
    let kind = if UNC_MARKERS.iter().any(|m| contains_bytes(&low, m.as_bytes())) {
        "unc"
    } else {
        "original"
    };
    let has = |pat: &str| contains_bytes(&low, pat.as_bytes());
    let base = if has("qwen4") {
        "qwen4"
    } else if has("qwen3.8-flash-next") || fn_token(&low) {
        "qwen38-fn"
    } else if has("qwen3.8-27b") {
        "qwen38-27b"
    } else if has("qwen3.6") {
        "qwen36"
    } else if has("deepseek") {
        "deepseek41"
    } else if has("hy4") {
        "hy4"
    } else if has("inkling") {
        "inkling2"
    } else if has("ernie") {
        "ernie55"
    } else if has("gemma") {
        "gemma4"
    } else {
        // slug(file)[:24] — своя база: свой раздел в каталоге
        return (fmt::slug(file).chars().take(24).collect(), kind.to_string());
    };
    (base.to_string(), kind.to_string())
}

/// Подстрока в нижнем регистре (побайтово: паттерны ASCII).
fn contains_bytes(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// `(?:^|[^a-z0-9])(?:fn|qfn)(?:[^a-z0-9]|$)` — токен «fn»/«qfn» отдельно от
/// остальных букв и цифр. Работаем байтами: не-ASCII — разделитель, как и
/// [^a-z0-9] у Python.
fn fn_token(low: &[u8]) -> bool {
    let mut i = 0;
    while i < low.len() {
        let before_ok = i == 0 || !low[i - 1].is_ascii_alphanumeric();
        if before_ok {
            for pat in [&b"qfn"[..], &b"fn"[..]] {
                if low[i..].starts_with(pat) {
                    let j = i + pat.len();
                    let after_ok = j >= low.len() || !low[j].is_ascii_alphanumeric();
                    if after_ok {
                        return true;
                    }
                }
            }
        }
        i += 1;
    }
    false
}

/// Пак назван в честь базовой модели (оригинал), а не файнтюном/производным
/// (Swift-…, Huihui-…, QFN-…): при дедупликации оригинал выше.
/// Python: `_pack_is_original`.
pub(crate) fn pack_is_original(file: &str, base: &str) -> bool {
    let low = file.to_lowercase();
    let prefixes = ORIGINAL_PREFIXES
        .iter()
        .find(|(k, _)| *k == base)
        .map(|(_, v)| *v)
        .unwrap_or(&[][..]);
    prefixes.iter().any(|p| low.starts_with(p))
}

/// Квант из имени файла: `_QUANT_PAT.search(file)` (регистра не зависит).
/// Альтернативы в порядке перебора Python-регулярки; скан слева направо,
/// на каждой позиции — первая подошедшая альтернатива. Возвращает кусок
/// ИСХОДНОГО имени (как m.group(0)).
pub(crate) fn quant_from_name(file: &str) -> Option<String> {
    let b = file.as_bytes();
    let lb = file.to_lowercase();
    let lb = lb.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if let Some(end) = alt_iq(lb, i).or_else(|| alt_stq_bpw(lb, i)).or_else(|| {
            lit(lb, i, b"nvfp4")
                .or_else(|| lit(lb, i, b"mxfp8"))
                .or_else(|| lit(lb, i, b"q8ng"))
                .or_else(|| lit(lb, i, b"q8ple"))
                .or_else(|| lit(lb, i, b"q8_0"))
                .or_else(|| alt_q_k(lb, i))
                .or_else(|| lit(lb, i, b"f8"))
        }) {
            return Some(file[i..end].to_string());
        }
        i += 1;
    }
    None
}

/// `IQ\d[_-][A-Za-z0-9_]+` (lb уже в нижнем регистре — сравнение простое)
fn alt_iq(lb: &[u8], i: usize) -> Option<usize> {
    if i + 4 > lb.len() || lb[i] != b'i' || lb[i + 1] != b'q' || !lb[i + 2].is_ascii_digit()
        || (lb[i + 3] != b'_' && lb[i + 3] != b'-')
    {
        return None;
    }
    let mut j = i + 4;
    while j < lb.len() && (lb[j].is_ascii_alphanumeric() || lb[j] == b'_') {
        j += 1;
    }
    if j > i + 4 {
        Some(j)
    } else {
        None
    }
}

/// `STQ-[\d.]+BPW`
fn alt_stq_bpw(lb: &[u8], i: usize) -> Option<usize> {
    if !lit(lb, i, b"stq-").is_some() {
        return None;
    }
    let mut j = i + 4;
    let mut digits = 0;
    while j < lb.len() && (lb[j].is_ascii_digit() || lb[j] == b'.') {
        j += 1;
        digits += 1;
    }
    if digits == 0 || !lit_at(lb, j, b"bpw") {
        return None;
    }
    Some(j + 3)
}

/// `Q\d_K_[A-Za-z0-9_]+`
fn alt_q_k(lb: &[u8], i: usize) -> Option<usize> {
    if i + 5 > lb.len() || lb[i] != b'q' || !lb[i + 1].is_ascii_digit()
        || lb[i + 2] != b'_'
        || lb[i + 3] != b'k'
        || lb[i + 4] != b'_'
    {
        return None;
    }
    let mut j = i + 5;
    while j < lb.len() && (lb[j].is_ascii_alphanumeric() || lb[j] == b'_') {
        j += 1;
    }
    if j > i + 5 {
        Some(j)
    } else {
        None
    }
}

fn lit(lb: &[u8], i: usize, pat: &[u8]) -> Option<usize> {
    if lit_at(lb, i, pat) {
        Some(i + pat.len())
    } else {
        None
    }
}

fn lit_at(lb: &[u8], i: usize, pat: &[u8]) -> bool {
    i + pat.len() <= lb.len() && lb[i..i + pat.len()] == *pat
}

/// Описания добавленных пользователем паков (Python: `_ADDED_TPL`):
/// авторского описания у community-пака нет, текст собирается из имени файла
/// (квант) и семьи на языке панели. Размер файла не дублируем — он уже в
/// колонке «на диске»; про ОЗУ/SSD не рассказываем — об этом говорит колонка
/// «VRAM+RAM» (размер экспертов).
const ADDED_TPL: [(&str, [&str; 3]); 7] = [
    (
        "ru",
        [
            "Пак сообщества ({family}): квантование {quant}.",
            "",
            "На обычных ПК будет медленно.",
        ],
    ),
    (
        "en",
        [
            "Community pack ({family}): {quant} quantization.",
            "",
            "Will be slow on regular PCs.",
        ],
    ),
    (
        "es",
        [
            "Paquete comunitario ({family}): cuantización {quant}.",
            "",
            "Será lento en PCs normales.",
        ],
    ),
    (
        "it",
        [
            "Pacchetto della community ({family}): quantizzazione {quant}.",
            "",
            "Lento su PC comuni.",
        ],
    ),
    (
        "ko",
        [
            "커뮤니티 팩 ({family}): {quant} 양자화.",
            "",
            "일반 PC에서는 느립니다.",
        ],
    ),
    (
        "tr",
        [
            "Topluluk paketi ({family}): {quant} kuantlama.",
            "",
            "Normal PC'lerde yavaş.",
        ],
    ),
    (
        "zh",
        [
            "社区包（{family}）：{quant} 量化。",
            "",
            "普通电脑会慢。",
        ],
    ),
];

fn tpl(lang: &str) -> &'static [&'static str; 3] {
    ADDED_TPL
        .iter()
        .find(|(k, _)| *k == lang)
        .map(|(_, v)| v)
        .unwrap_or(&ADDED_TPL[0].1)
}

/// (desc, req, warn) для добавленного пака: квант — из имени файла,
/// предупреждение — только у файлов от 60 ГБ (как у больших официальных паков).
/// Python: `_added_pack_texts`. warn — None, если файл меньше 60 ГБ.
pub(crate) fn added_pack_texts(entry: &Value, lang: &str) -> (String, String, Option<String>) {
    let t = tpl(lang);
    let file = entry.get("file").and_then(|v| v.as_str()).unwrap_or("");
    let quant = quant_from_name(file).unwrap_or_else(|| "—".to_string());
    // Python: c.get("base") or c.get("family") or "" — пустая строка тоже «нет»
    let base = entry
        .get("base")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            entry
                .get("family")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("");
    let bytes = entry.get("bytes").and_then(|v| v.as_i64()).unwrap_or(0);
    let desc = t[0]
        .replace("{family}", &family_ru(base))
        .replace("{quant}", &quant);
    let req = t[1].replace("{size}", &fmt::human(bytes, lang));
    let warn = if bytes >= 60_000_000_000 {
        Some(t[2].to_string())
    } else {
        None
    };
    (desc, req, warn)
}

/// Сколько памяти нужно паку суммарно (VRAM+RAM) — универсально, для любого ПК
/// (Python: `_pack_memory`).
const KV_BPT_REF: [(&str, f64); 2] = [("qwen4", 5760.0), ("qwen38-fn", 6912.0)];
const REF_CTX: f64 = 131072.0;
const SERVICE_BYTES: i64 = 1_288_490_188; // int(1.2 * 2^30)

const MEM_NOTE: [(&str, &str); 7] = [
    (
        "ru",
        "Веса {w}{kv} + служебные {svc} = {total} памяти всего (VRAM+RAM). Движок сам распределит между видеопамятью и ОЗУ.",
    ),
    (
        "en",
        "Weights {w}{kv} + service {svc} = {total} memory total (VRAM+RAM). The engine splits it between VRAM and RAM itself.",
    ),
    (
        "es",
        "Pesos {w}{kv} + servicio {svc} = {total} de memoria en total (VRAM+RAM). El motor lo reparte entre VRAM y RAM.",
    ),
    (
        "it",
        "Pesi {w}{kv} + servizio {svc} = {total} di memoria in totale (VRAM+RAM). Il motore lo divide tra VRAM e RAM.",
    ),
    (
        "ko",
        "가중치 {w}{kv} + 서비스 {svc} = 메모리 총합 {total} (VRAM+RAM). 엔진이 VRAM과 RAM에 스스로 분배합니다.",
    ),
    (
        "tr",
        "Ağırlıklar {w}{kv} + hizmet {svc} = toplam bellek {total} (VRAM+RAM). Motor VRAM ile RAM arasında kendisi dağıtır.",
    ),
    (
        "zh",
        "权重 {w}{kv} + 服务 {svc} = 内存总计 {total}（VRAM+RAM）。引擎自行在显存与内存之间分配。",
    ),
];

const KV_CLAUSE: [(&str, &str); 7] = [
    ("ru", " + KV-кэш (128K, kv=nvfp4) {kv}"),
    ("en", " + KV cache (128K, kv=nvfp4) {kv}"),
    ("es", " + caché KV (128K, kv=nvfp4) {kv}"),
    ("it", " + cache KV (128K, kv=nvfp4) {kv}"),
    ("ko", " + KV 캐시 (128K, kv=nvfp4) {kv}"),
    ("tr", " + KV önbelleği (128K, kv=nvfp4) {kv}"),
    ("zh", " + KV 缓存（128K，kv=nvfp4）{kv}"),
];

fn pick<'a>(table: &'a [(&'a str, &'a str)], lang: &'a str) -> &'a str {
    table
        .iter()
        .find(|(k, _)| *k == lang)
        .map(|(_, v)| *v)
        .unwrap_or_else(|| table[0].1)
}

/// Составляющие памяти пака: байты KV-кэша, вес файла, итог (байты).
/// Публично: терминал `basalt models list` считает память пака, когда в
/// записи каталога нет готового mem_bytes.
pub fn pack_memory_parts(entry: &Value) -> (i64, i64, i64) {
    let base = entry.get("base").and_then(|v| v.as_str()).unwrap_or("");
    let bpt = KV_BPT_REF
        .iter()
        .find(|(k, _)| *k == base)
        .map(|(_, v)| *v)
        .unwrap_or(0.0);
    let kv_b = (bpt * REF_CTX) as i64;
    let bytes = entry.get("bytes").and_then(|v| v.as_i64()).unwrap_or(0);
    (kv_b, bytes, bytes + kv_b + SERVICE_BYTES)
}

/// {"total": …, "note": …} — строка каталога о памяти пака.
pub fn pack_memory(entry: &Value, lang: &str) -> Value {
    let (kv_b, bytes, total_b) = pack_memory_parts(entry);
    let kvpart = if kv_b != 0 {
        pick(&KV_CLAUSE, lang).replace("{kv}", &fmt::human(kv_b, lang))
    } else {
        String::new()
    };
    let note = pick(&MEM_NOTE, lang)
        .replace("{w}", &fmt::human(bytes, lang))
        .replace("{kv}", &kvpart)
        .replace("{svc}", &fmt::human(SERVICE_BYTES, lang))
        .replace("{total}", &fmt::human(total_b, lang));
    json!({"total": fmt::human(total_b, lang), "note": note})
}

/// Слаг владельца репозитория для save_as при совпадении имени
/// (Python: `re.sub(r"[^0-9A-Za-z]+", "-", repo.split("/")[0]).strip("-").lower() or "repo"`).
pub(crate) fn repo_owner_slug(repo: &str) -> String {
    let owner = repo.split('/').next().unwrap_or("");
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in owner.chars() {
        if ch.is_ascii_alphanumeric() {
            out.extend(ch.to_lowercase());
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    let s = out.trim_matches('-').to_string();
    if s.is_empty() {
        "repo".to_string()
    } else {
        s
    }
}

/// Строка каталога для добавленного пака (Python: `catalog_list` ветки
/// `c.get("added")`): описание собирается из имени и семьи на языке панели.
pub(crate) fn catalog_row(entry: &Value, lang: &str) -> Value {
    let (desc, req, warn) = added_pack_texts(entry, lang);
    let file = entry.get("file").and_then(|v| v.as_str()).unwrap_or("");
    let save_as = entry
        .get("save_as")
        .and_then(|v| v.as_str())
        .unwrap_or(file);
    let base = entry.get("base").and_then(|v| v.as_str()).unwrap_or("");
    let bytes = entry.get("bytes").and_then(|v| v.as_i64()).unwrap_or(0);
    let mut m = Map::new();
    m.insert("repo".into(), entry.get("repo").cloned().unwrap_or(Value::Null));
    m.insert("file".into(), json!(save_as));
    m.insert("src".into(), json!(file));
    m.insert("bytes".into(), json!(bytes));
    m.insert(
        "family".into(),
        entry.get("family").cloned().unwrap_or(Value::Null),
    );
    m.insert("base".into(), json!(base));
    m.insert(
        "kind".into(),
        entry.get("kind").cloned().unwrap_or(Value::Null),
    );
    m.insert("desc".into(), json!(desc));
    m.insert("req".into(), json!(req));
    m.insert("warn".into(), warn.map(Value::String).unwrap_or(Value::Null));
    m.insert("rec".into(), json!(false));
    m.insert("family_ru".into(), json!(family_ru(base)));
    m.insert("human".into(), json!(fmt::human(bytes, lang)));
    m.insert("mem".into(), pack_memory(entry, lang));
    // число байт памяти пака — UI по нему рисует плашку «рекомендуется»:
    // самый мощный пак семейства, помещающийся в VRAM+RAM с запасом
    // (паритет mem_bytes в catalog-*.json)
    m.insert("mem_bytes".into(), json!(pack_memory_parts(entry).2));
    Value::Object(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Векторы сняты запуском Python-панели (песочница HOME/состояние):
    // _infer_pack_family / _pack_is_original для.sample имён.
    #[test]
    fn семьи_как_у_python() {
        let cases = [
            ("Qwen4-35B-A3B-GSQ-RCO-IQ3_S-Basalt", "qwen4", "original", true),
            (
                "Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S-Q8PLE-Basalt",
                "qwen38-fn",
                "original",
                true,
            ),
            (
                "Swift-1.5-Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S_G8-PLEQ8_0",
                "qwen38-fn",
                "original",
                false,
            ),
            ("QFN-3.8-IQ3_S-MTP.basalt", "qwen38-fn", "original", false),
            (
                "huihui-qwen3.8-fn-abliterated.basalt",
                "qwen38-fn",
                "unc",
                false,
            ),
            (
                "Huihui-Qwen4-35B-A3B-abliterated.basalt",
                "qwen4",
                "unc",
                false,
            ),
            ("deepseek-v4.1-iq2.basalt", "deepseek41", "original", true),
            ("Hy4-flash-IQ3_S.basalt", "hy4", "original", true),
            ("Inkling-2-Mini-NVFP4.basalt", "inkling2", "original", true),
            ("ERNIE-5.5-Flash-IQ3_S.basalt", "ernie55", "original", true),
            ("Gemma-4-12B-it-IQ3_S.basalt", "gemma4", "original", true),
            ("Mystery-Model-7B.basalt", "mystery-model-7b", "original", false),
            ("fn-model.basalt", "qwen38-fn", "original", false),
            ("QWEN4-x.basalt", "qwen4", "original", false),
            ("qwen3.8-27b-iq3.basalt", "qwen38-27b", "original", true),
            ("Qwen3.6-35B-IQ3_S.basalt", "qwen36", "original", true),
        ];
        for (name, base, kind, orig) in cases {
            let (b, k) = infer_pack_family(name);
            assert_eq!((b.as_str(), k.as_str()), (base, kind), "{name}");
            assert_eq!(pack_is_original(name, base), orig, "{name}");
        }
    }

    #[test]
    fn квант_из_имени() {
        let cases = [
            ("IQ3_S-Q8PLE", Some("IQ3_S")),
            ("STQ-2.500BPW", Some("STQ-2.500BPW")),
            ("stq-2.750bpw", Some("stq-2.750bpw")),
            ("Q8_0", Some("Q8_0")),
            ("Q4_K_XL", Some("Q4_K_XL")),
            ("NVFP4", Some("NVFP4")),
            ("MXFP8", Some("MXFP8")),
            ("F8", Some("F8")),
            ("f8", Some("f8")),
            ("Q8NG", Some("Q8NG")),
            ("plain", None),
            ("IQ1_M.basalt", Some("IQ1_M")),
            ("xQ8PLEy", Some("Q8PLE")),
        ];
        for (s, want) in cases {
            assert_eq!(quant_from_name(s).as_deref(), want, "{s}");
        }
    }

    #[test]
    fn тексты_добавленного_пака() {
        let c = json!({"file": "Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S-Q8PLE-Basalt",
                       "base": "qwen38-fn", "family": "qwen38-fn", "bytes": 25_000_000_000i64});
        let (desc, req, warn) = added_pack_texts(&c, "ru");
        assert_eq!(desc, "Пак сообщества (Qwen3.8 Flash-Next): квантование IQ3_S.");
        // размер файла не дублируем — он в колонке «на диске»
        assert_eq!(req, "");
        assert_eq!(warn, None);
        let (desc, _, _) = added_pack_texts(&c, "zh");
        assert_eq!(desc, "社区包（Qwen3.8 Flash-Next）：IQ3_S 量化。");
        // от 60 ГБ — предупреждение (без механики ОЗУ/SSD — о ней колонка VRAM+RAM)
        let big = json!({"file": "x-IQ3_S.basalt", "base": "qwen4", "bytes": 65_000_000_000i64});
        let (_, _, warn) = added_pack_texts(&big, "ru");
        assert_eq!(warn.as_deref(), Some("На обычных ПК будет медленно."));
        // без кванта в имени — «—»
        let plain = json!({"file": "Plain-Model.basalt", "base": "plain-model", "bytes": 1000});
        let (desc, _, _) = added_pack_texts(&plain, "ru");
        assert_eq!(desc, "Пак сообщества (plain-model): квантование —.");
    }

    #[test]
    fn столбик_памяти() {
        let c = json!({"bytes": 26_500_000_000i64, "base": "qwen4"});
        let m = pack_memory(&c, "ru");
        assert_eq!(m["total"].as_str(), Some("28.5 ГБ"));
        assert_eq!(
            m["note"].as_str(),
            Some("Веса 26.5 ГБ + KV-кэш (128K, kv=nvfp4) 755.0 МБ + служебные 1.3 ГБ = 28.5 ГБ памяти всего (VRAM+RAM). Движок сам распределит между видеопамятью и ОЗУ.")
        );
        let c2 = json!({"bytes": 70_000_000_000i64, "base": "qwen38-fn"});
        let m2 = pack_memory(&c2, "en");
        assert_eq!(m2["total"].as_str(), Some("72.2 GB"));
        // семья без измеренного KV — без KV-слага
        let c3 = json!({"bytes": 5_000_000_000i64, "base": "other"});
        let m3 = pack_memory(&c3, "zh");
        assert_eq!(m3["total"].as_str(), Some("6.3 GB"));
        assert_eq!(
            m3["note"].as_str(),
            Some("权重 5.0 GB + 服务 1.3 GB = 内存总计 6.3 GB（VRAM+RAM）。引擎自行在显存与内存之间分配。")
        );
    }

    #[test]
    fn слаг_владельца() {
        assert_eq!(repo_owner_slug("Shockem/Qwen4-35B-A3B-GSQ-RCO-IQ3_S-Basalt"), "shockem");
        assert_eq!(repo_owner_slug("willfalco/repo"), "willfalco");
        assert_eq!(repo_owner_slug("+++"), "repo");
    }

    #[test]
    fn строка_каталога_добавленного() {
        let e = json!({"repo": "r/o", "file": "QFN-3.8-IQ3_S-MTP.basalt",
                       "save_as": "QFN-3.8-IQ3_S-MTP.basalt", "bytes": 20_000_000_000i64,
                       "family": "qwen38-fn", "base": "qwen38-fn", "kind": "original"});
        let row = catalog_row(&e, "ru");
        assert_eq!(row["file"].as_str(), Some("QFN-3.8-IQ3_S-MTP.basalt"));
        assert_eq!(row["desc"].as_str(), Some("Пак сообщества (Qwen3.8 Flash-Next): квантование IQ3_S."));
        assert_eq!(row["family_ru"].as_str(), Some("Qwen3.8 Flash-Next"));
        assert_eq!(row["rec"], json!(false));
        assert!(row["mem"]["total"].is_string());
    }
}