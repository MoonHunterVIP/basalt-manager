//! Модели на диске: имена, алиасы, размеры, признаки запущенности и видения.
//! Логика повторяет `installed_models()` и `model_alias()` Python-версии,
//! включая чтение заголовка `.basalt` и проверку «её сейчас держит движок»
//! (`_running_model_file`: алиас из `/metrics` ↔ конфиг сервера).
use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::{config, dl, fmt, paths, proc, settings, state};

fn chars24(s: &str) -> String {
    s.chars().take(24).collect()
}

/// Алиас модели: семейство из каталога, иначе узнаваемое семейство по имени,
/// иначе слаг (Python: `model_alias`). Каталог динамический: добавленные
/// пользователем community-паки дают своё семейство.
pub fn model_alias(name: &str) -> String {
    if let Some(f) = config::catalog_entry(name).and_then(|e| {
        e.get("family").and_then(|v| v.as_str()).map(|s| s.to_string())
    }) {
        if !f.is_empty() {
            return chars24(&f);
        }
    }
    let low = name.to_lowercase();
    if low.contains("qwen4") {
        return "qwen4".to_string();
    }
    if low.contains("qwen3.8-27b") || low.contains("qwen38-27b") {
        return "qwen38-27b".to_string();
    }
    if low.contains("qwen3.6") {
        return "qwen36".to_string();
    }
    chars24(&fmt::slug(name))
}

/// Есть ли в заголовке `.basalt` секция `vision/mmproj`.
/// True — есть, False — нет, None — заголовок не прочитан (не BASALTMF или ошибка).
/// Python: `_model_vision_file` поверх `_basalt_sections`.
pub fn vision_file(path: &Path) -> Option<bool> {
    let h = config::basalt_header(path)?;
    Some(h.sections.iter().any(|(name, _, _)| name == "vision/mmproj"))
}

/// Имя файла модели, которую сейчас держит движок, или None (Python:
/// `_running_model_file`). Движок в /metrics отдаёт алиас загруженной модели —
/// сопоставляем его с конфигом сервера (там алиас ↔ файл). Это живой признак
/// «модель запущена»: процесс сервера может работать, а конкретная модель уже
/// не держаться. Пока сервер не запущен вовсе, /metrics не дёргаем — модель
/// точно ничем не занята.
pub fn running_model_file(p: &paths::Paths) -> Option<String> {
    if proc::server_pid(p).is_none() {
        return None;
    }
    let st = settings::load(&p.settings);
    let m = proc::engine_metrics(p, &st)?;
    // «держит модель» = веса загружены и модель готова отвечать. Движок в
    // /metrics сам говорит фазу: generating|reading|loading|idle|asleep|
    // unloaded. Во время подгрузки («loading») и после выгрузки («unloaded»)
    // модель не готова — карточка в этот момент НЕ должна предлагать
    // «Выгрузить» (обращение пользователя 25.12: кнопка менялась слишком
    // рано). Если у движка этой фазы нет (старая версия) — старое поведение.
    let phase = m
        .get("live")
        .and_then(|o| o.get("state"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let alias = m
        .get("engine")
        .and_then(|e| e.get("model"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if alias.is_empty() {
        return None;
    }
    let cfg = paths::read_json(&p.config);
    let list = cfg.get("models").and_then(|v| v.as_array())?;
    for e in list {
        if e.get("alias").and_then(|v| v.as_str()).unwrap_or("") == alias {
            let model = e.get("model").and_then(|v| v.as_str()).unwrap_or("");
            let name = Path::new(model)
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_default();
            if name.is_empty() {
                return None;
            }
            if !phase.is_empty() && !matches!(phase, "generating" | "reading" | "idle") {
                return None;
            }
            return Some(name);
        }
    }
    None
}

/// Содержимое `models.installed`: отсортированные `.basalt` из папки моделей —
/// имя, алиас, размер, признак запущенной (её сейчас держит движок — удалить
/// нельзя), режим видения из конфига (ключ "vision"), поддержка видения
/// (секция vision/mmproj в заголовке файла; None — заголовок не прочитан) и
/// целостность (ok/reason/percent + can_dl — есть ли смысл предлагать
/// «Докачать»). Предупреждение «скачка прервана» и кнопка «Докачать»
/// показываются только для прерванных закачек: пока у модели есть живая задача
/// (идёт, в очереди или на паузе), строка в каталоге показывает состояние сама.
pub fn installed(app: &state::App, p: &paths::Paths, config_json: &Value, lang: &str) -> Vec<Value> {
    let mut by_file: Vec<(String, Value)> = Vec::new();
    if let Some(list) = config_json.get("models").and_then(|v| v.as_array()) {
        for e in list {
            if let Some(obj) = e.as_object() {
                if let Some(m) = obj.get("model").and_then(|v| v.as_str()) {
                    let name = Path::new(m)
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default();
                    by_file.push((name, e.clone()));
                }
            }
        }
    }
    let running = running_model_file(p);

    let mut paths_list: Vec<std::path::PathBuf> = match fs::read_dir(&p.models) {
        Ok(rd) => rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|path| {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.ends_with(".basalt"))
                    .unwrap_or(false)
            })
            .collect(),
        Err(_) => Vec::new(),
    };
    paths_list.sort();

    paths_list
        .iter()
        .filter_map(|path| {
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            // Python: stat с пропуском файла при OSError
            let size = fs::metadata(path).ok()?.len();
            let entry = by_file.iter().find(|(n, _)| *n == name).map(|(_, e)| e);
            // Alias из конфига: движок требует уникальный alias на каждую модель,
            // а model_alias(name) возвращает имя семьи (для двух Qwen4 — одинаковое).
            // UI передаёт этот alias обратно в /api/launch, поэтому отдавать нужно
            // именно реальный (уже различающийся) alias из basalt_config.json.
            let alias = entry
                .and_then(|e| e.get("alias").and_then(|v| v.as_str()))
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| model_alias(&name));
            // сохранённые параметры модели в конфиге (max-context/kv): карточка
            // «Запуск» сверяется с ними, чтобы плашка «параметры не применены»
            // не горела ложно, когда движок держит другую модель, чем первая
            // запись конфига
            let ctx = entry
                .and_then(|e| e.get("max-context"))
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            let kv = entry
                .and_then(|e| e.get("kv"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.to_string());
            let vision = entry.and_then(|e| e.get("vision").cloned()).unwrap_or(Value::Null);
            let vision_ok = match vision_file(path) {
                Some(true) => serde_json::json!(true),
                Some(false) => serde_json::json!(false),
                None => Value::Null,
            };
            let integ = config::model_integrity(app, &p.models, &name);
            // живая закачка (идёт/очередь/пауза) — карточка не рисует
            // «скачка прервана» и «Докачать»: состояние показывает строка
            // закачки в каталоге
            let broken = !integ.ok && !dl::live_for(app, &name);
            Some(serde_json::json!({
                "name": name,
                "alias": alias,
                "size": size,
                "human": fmt::human(size as i64, lang),
                "running": running.as_deref() == Some(name.as_str()),
                "ctx": ctx,
                "kv": kv,
                "vision": vision,
                "vision_ok": vision_ok,
                // целостность: ok/reason/percent — для карточки «Установленные
                // модели», can_dl — есть ли смысл предлагать «Докачать»
                "ok": integ.ok,
                "reason": if broken { integ.reason } else { None },
                "percent": if broken { integ.percent } else { None },
                "can_dl": broken && config::catalog_entry(&name).is_some(),
            }))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn алиас_по_известному_имени() {
        // каталог не поднят (юнит-тест): работает ветка узнаваемых семейств и слаг
        assert_eq!(model_alias("Qwen4-35B-A3B-STQ.basalt"), "qwen4");
        assert_eq!(model_alias("qwen3.6-35b-blank.basalt"), "qwen36");
        assert_eq!(model_alias("Zzz-Test-7B.basalt"), "zzz-test-7b");
    }
}