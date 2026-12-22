//! Пресеты запуска терминала: маленькие JSON-файлы в `launch-presets/` рядом
//! с state-каталогом менеджера (как `launch-presets/` у strata). Панель о них
//! не знает — это собственное хранилище терминала; пресет хранит параметры
//! запуска (модель, контекст, kv, видение, резерв VRAM, доступ, порт), но не
//! ключ: ключ живёт в файле ключа менеджера.

use crate::env::Env;
use basalt_manager_panel::{fmt, paths};
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;

fn dir(p: &paths::Paths) -> PathBuf {
    p.root.join("launch-presets")
}

fn file_for(p: &paths::Paths, name: &str) -> PathBuf {
    dir(p).join(format!("{}.json", fmt::slug(name)))
}

/// Сохранить пресет; возвращает путь файла.
pub fn save(env: &Env, name: &str, params: &Value) -> Result<PathBuf, String> {
    let d = dir(&env.p);
    fs::create_dir_all(&d).map_err(|e| format!("не создать {}: {e}", d.display()))?;
    let path = file_for(&env.p, name);
    let mut v = params.clone();
    v["name"] = json!(name);
    let text = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    fs::write(&path, format!("{text}\n")).map_err(|e| format!("не записать {}: {e}", path.display()))?;
    Ok(path)
}

/// Прочитать пресет; ошибка, если его нет или он битый.
pub fn load(env: &Env, name: &str) -> Result<Value, String> {
    let path = file_for(&env.p, name);
    let text = fs::read_to_string(&path)
        .map_err(|_| format!("пресет «{name}» не найден — `basalt launch --list-presets` покажет сохранённые"))?;
    serde_json::from_str(&text).map_err(|e| format!("пресет «{name}» повреждён: {e}"))
}

/// Все пресеты: (имя, параметры), отсортированы по имени.
pub fn list(env: &Env) -> Vec<(String, Value)> {
    let d = dir(&env.p);
    let Ok(rd) = fs::read_dir(&d) else { return Vec::new() };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let path = e.path();
        if path.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
        let name = v
            .get("name")
            .and_then(|x| x.as_str())
            .unwrap_or(path.file_stem().and_then(|x| x.to_str()).unwrap_or("?"))
            .to_string();
        out.push((name, v));
    }
    out.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    out
}

/// Удалить пресет.
pub fn delete(env: &Env, name: &str) -> Result<(), String> {
    let path = file_for(&env.p, name);
    fs::remove_file(&path)
        .map_err(|_| format!("пресет «{name}» не найден — `basalt launch --list-presets` покажет сохранённые"))
}