//! `settings.json`: язык интерфейса, пути, сеть. Ключи те же, что пишет Python
//! (`ui_lang`, `net_host`, `net_port`, `engine_dir`, `models_dir`, …) — Rust-
//! панель читает файл, созданный Python-панелью, и наоборот.
use std::path::Path;

use crate::paths;

/// Языки интерфейса (Python: `UI_LANGS`). Порядок важен: он совпадает с
/// выпадающим списком в UI и с именами ассетов.
pub const UI_LANGS: [&str; 7] = ["ru", "en", "es", "it", "ko", "tr", "zh"];

pub fn is_lang(lang: &str) -> bool {
    UI_LANGS.contains(&lang)
}

/// Python: `_LANG_OVERRIDE` → `ui_lang` → «ru».
pub(crate) fn current_lang(settings: &serde_json::Value, override_lang: Option<&str>) -> String {
    if let Some(l) = override_lang {
        if is_lang(l) {
            return l.to_string();
        }
    }
    match settings.get("ui_lang").and_then(|v| v.as_str()) {
        Some(l) if is_lang(l) => l.to_string(),
        _ => "ru".to_string(),
    }
}

pub fn load(path: &Path) -> serde_json::Value {
    paths::read_json(path)
}

/// Как Python `save_settings(dict)`: обновление по ключам, а не замена файла.
/// Формат как у Python: indent=2 и перевод строки на конце.
pub fn save(path: &Path, patch: &[(&str, serde_json::Value)]) -> serde_json::Value {
    let mut raw = paths::read_json(path);
    if !raw.is_object() {
        raw = serde_json::json!({});
    }
    let obj = raw.as_object_mut().expect("объект создан выше");
    for (k, v) in patch {
        obj.insert((*k).to_string(), v.clone());
    }
    // Атомарная запись (как save_paths): settings.json пишут из разных мест
    // (POST-тумблер и GET /?lang=) — fs::write оставлял окно «получителю»
    // прочитать недописанный файл и откатиться к дефолтам.
    let _ = paths::write_json(path, &raw);
    raw
}

/// Python: `net_settings()`.
pub struct Net {
    pub mode: String,
    pub port: u16,
    pub key: String,
}

pub const DEFAULT_PORT: u16 = 8080;

pub fn net_settings(settings: &serde_json::Value, key_file: &Path) -> Net {
    let mode = match settings.get("net_host").and_then(|v| v.as_str()) {
        Some("lan") => "lan".to_string(),
        _ => "local".to_string(),
    };
    let port = match settings.get("net_port") {
        Some(v) => {
            let n = v
                .as_str()
                .and_then(|s| s.trim().parse::<i64>().ok())
                .or_else(|| v.as_f64().map(|f| f as i64))
                .unwrap_or(DEFAULT_PORT as i64);
            if (1024..=65535).contains(&n) {
                n as u16
            } else {
                DEFAULT_PORT
            }
        }
        None => DEFAULT_PORT,
    };
    let key = std::fs::read_to_string(key_file)
        .ok()
        .map(|t| t.split('\n').next().unwrap_or("").trim().to_string())
        .unwrap_or_default();
    Net { mode, port, key }
}

/// Python: `server_port()` — порт из конфига сервера, его читает сам движок.
pub(crate) fn server_port(config: &serde_json::Value) -> u16 {
    let n = config
        .get("server")
        .and_then(|s| s.get("port"))
        .and_then(|v| {
            v.as_str()
                .and_then(|s| s.trim().parse::<i64>().ok())
                .or_else(|| v.as_f64().map(|f| f as i64))
        })
        .unwrap_or(DEFAULT_PORT as i64);
    if n > 0 && n <= 65535 {
        n as u16
    } else {
        DEFAULT_PORT
    }
}
