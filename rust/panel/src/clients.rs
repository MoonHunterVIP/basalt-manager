//! Конфиги клиентских приложений: 10 приложений (Python: раздел 10 —
//! `write_client_configs` и удаление/состояние карточки «Приложения»).
//!
//! `write` генерирует конфиг конкретного приложения (`app=<имя>`); куда
//! писать выбирает target: «local» — в настройки приложения на этом ПК,
//! «remote» — файл в «Загрузки/basalt-clients» для другого ПК (нужен режим
//! «Домашняя сеть»). `auto_refresh` — автоперегенерация уже записанных
//! конфигов на события, меняющие состояние сервера (настройка «client_auto»).
//!
//! Удаление разбирается аккуратно: файлы, которые менеджер пишет целиком
//! (Goose, Continue, Aider, dsh), стираются только по его отметке в тексте;
//! общие конфиги (Zed, OpenCode, Cline, Crush, OpenClaw, OpenClaude) — из них
//! убирается лишь блок Basalt, чужие настройки остаются.

use crate::{config, hw, models, paths, settings, state};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// Python: `CLIENTS` — порядок алфавитный по отображаемому имени
/// (список в карточке API и README).
pub const CLIENTS: [(&str, &str); 10] = [
    ("aider", "Aider"),
    ("cline", "Cline"),
    ("continue", "Continue"),
    ("crush", "Crush"),
    ("dsh", "DeepSeek Harness"),
    ("goose", "Goose"),
    ("openclaude", "OpenClaude"),
    ("openclaw", "OpenClaw"),
    ("opencode", "OpenCode"),
    ("zed", "Zed"),
];

/// Python: `_CLIENT_REMOTE` — имена файлов для «другого ПК» (target remote).
const CLIENT_REMOTE: [(&str, &str); 10] = [
    ("opencode", "opencode.json"),
    ("continue", "continue-config.yaml"),
    ("zed", "zed-settings.json"),
    ("goose", "goose-basalt.json"),
    ("aider", "aider.conf.yml"),
    ("cline", "cline-providers.json"),
    ("crush", "crush-basalt.json"),
    ("dsh", "dsh-cordis-patch.yml"),
    ("openclaw", "openclaw-basalt.json"),
    ("openclaude", "openclaude-env.json"),
];

/// Python: `_OPENCLAUDE_ENV_KEYS` — ключи блока env конфига OpenClaude,
/// которые пишет менеджер.
const OPENCLAUDE_ENV_KEYS: [&str; 6] = [
    "OPENCLAUDE_USE_OPENAI",
    "OPENAI_BASE_URL",
    "OPENAI_MODEL",
    "OPENAI_API_KEY",
    "OPENCLAUDE_OPENAI_CONTEXT_WINDOWS",
    "OPENCLAUDE_OPENAI_MAX_OUTPUT_TOKENS",
];

/// Python: `_OWNED_CLIENT_APPS` — конфиги, которые менеджер пишет целиком.
const OWNED_CLIENT_APPS: [&str; 4] = ["goose", "continue", "aider", "dsh"];

/// Python: `_OWN_MARK` — отметка в текстовых конфигах, которые менеджер
/// генерирует от начала до конца.
const OWN_MARK: &str = "Basalt Manager";

/// Python: `_clients_readme` — содержимое README.txt в папке basalt-clients.
/// Python: `_clients_readme` — содержимое README.txt в папке
/// basalt-clients (байт в байт: пути установки каждого клиента).
const CLIENTS_README: &str = "Конфиги клиентов Basalt — сгенерировано Basalt Manager.\nВНИМАНИЕ: файлы содержат API-ключ этого сервера — не публикуйте их.\n\nКуда класть на ДРУГОМ ПК:\n  Aider     aider.conf.yml        — в корень проекта или домашнюю папку (~/.aider.conf.yml)\n  Cline     cline-providers.json  — ~/.cline/data/settings/providers.json\n                                    (Windows: %USERPROFILE%\\.cline\\data\\settings\\providers.json):\n                                    влейте запись openai-compatible в секцию providers\n                                    и перезапустите Cline. Если формат изменился — задайте\n                                    в панели Cline: шестерёнка → API Provider →\n                                    OpenAI Compatible → Base URL / API Key / Model ID\n  Continue  continue-config.yaml  — ~/.continue/config.yaml\n                                    (Windows: %USERPROFILE%\\.continue\\config.yaml;\n                                     если есть config.json — удалите/переименуйте его,\n                                     config.yaml важнее)\n  Crush    crush-basalt.json      — провайдер basalt: влейте в секцию providers файла\n                                    ~/.config/crush/crush.json\n                                    (Windows: %USERPROFILE%\\.config\\crush\\crush.json)\n  DSH       dsh-cordis-patch.yml  — home-патч DeepSeek Harness: ~/.dsh/cordis.patch.yml\n                                    (или $DSH_HOME/cordis.patch.yml). Если файл уже есть —\n                                    допишите строку «- insert:» в конец (YAML менеджер\n                                    сам не смешивает). Провайдер действует на все профили\n                                    (web и CLI). Ключ: задайте переменную среды\n                                    BASALT_API_KEY (значение — из карточки API;\n                                    если ключ не задан, подойдёт любое).\n                                    Если гарнес отклоняет запросы, добавьте в провайдер\n                                    «compat: {maxTokensField: max_tokens}»\n  Goose     goose-basalt.json     — ~/.config/goose/custom_providers/basalt.json\n                                    (Windows: %APPDATA%\\Block\\goose\\config\\custom_providers\\);\n                                    затем goose configure → провайдер Basalt, или строка\n                                    active_provider: basalt в ~/.config/goose/config.yaml;\n                                    ключ: export BASALT_API_KEY=<ключ>\n  OpenClaude openclaude-env.json  — блок env из файла объедините с глобальным\n                                    ~/.openclaude.json\n                                    (Windows: %USERPROFILE%\\.openclaude.json),\n                                    затем перезапустите openclaude\n  OpenClaw  openclaw-basalt.json  — на другом ПК влейте блоки models.providers.basalt\n                                    и agents.defaults в ~/.openclaw/openclaw.json\n                                    (Windows: %USERPROFILE%\\.openclaw\\openclaw.json;\n                                    файл в формате json5 — комментарии допустимы),\n                                    затем перезапустите шлюз: openclaw gateway restart\n  OpenCode  opencode.json         — глобальный конфиг ~/.config/opencode/opencode.json\n                                    (Windows: %USERPROFILE%\\.config\\opencode\\).\n                                    Если там уже есть конфиг — влейте блок providers.basalt,\n                                    не затирайте файл целиком\n  Zed       zed-settings.json     — сниппет: влейте блок language_models в settings.json\n                                    (~/.config/zed/settings.json; Windows: %APPDATA%\\Zed\\).\n                                    Ключ в файл НЕ кладётся (так устроен Zed): введите его\n                                    в Agent Settings → LLM Providers → Basalt или задайте\n                                    переменную среды BASALT_API_KEY\n";

// -------------------------------------------------------------  папки и пути

/// Папка загрузок без побочных эффектов: то из имён, что уже есть на диске
/// (на русской локали Linux — `Загрузки`), иначе `Downloads`.
fn downloads_path() -> PathBuf {
    ["Downloads", "Загрузки"]
        .iter()
        .map(|n| paths::home().join(n))
        .find(|p| p.is_dir())
        .unwrap_or_else(|| paths::home().join("Downloads"))
}

/// Python: `downloads_dir` — папка «Загрузки» (учитываем локализованное имя
/// на русском Linux); если нет ни одной — создаём Downloads.
pub(crate) fn downloads_dir() -> PathBuf {
    let p = downloads_path();
    let _ = fs::create_dir_all(&p);
    p
}

/// Python: `_clients_dir` — ~/Загрузки/basalt-clients: папка конфигов
/// «для другого ПК» + README.
pub(crate) fn clients_dir() -> PathBuf {
    let d = downloads_dir().join("basalt-clients");
    let _ = fs::create_dir_all(&d);
    d
}

/// Существующая папка basalt-clients (Downloads/Загрузки) — `None`, если её
/// нет. В отличие от `clients_dir` папку не создаёт: автоперегенерация и
/// карточка работают только с тем, что уже есть.
fn find_clients_dir() -> Option<PathBuf> {
    for name in ["Downloads", "Загрузки"] {
        let cand = paths::home().join(name).join("basalt-clients");
        if cand.is_dir() {
            return Some(cand);
        }
    }
    None
}

/// Python: `_clients_readme` — пишет README.txt (текст байт в байт из Python).
/// На Windows Python пишет в текстовом режиме — \n превращаются в \r\n;
/// повторяем (файл пользовательский, его открывают в блокноте).
fn clients_readme() {
    #[cfg(windows)]
    let text: Vec<u8> = CLIENTS_README.replace('\n', "\r\n").into_bytes();
    #[cfg(unix)]
    let text: Vec<u8> = CLIENTS_README.as_bytes().to_vec();
    let _ = fs::write(clients_dir().join("README.txt"), &text);
}

/// Python: `_zed_settings_path`. Windows: %APPDATA%\Zed\settings.json
/// (фолбэк — домашняя папка).
fn zed_settings_path() -> PathBuf {
    #[cfg(windows)]
    {
        let base = std::env::var("APPDATA")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| paths::home().display().to_string());
        return PathBuf::from(base).join("Zed").join("settings.json");
    }
    #[cfg(unix)]
    {
        paths::home().join(".config").join("zed").join("settings.json")
    }
}

/// Python: `_goose_dir`. Windows: %APPDATA%\Block\goose\config
/// (фолбэк — домашняя папка).
fn goose_dir() -> PathBuf {
    #[cfg(windows)]
    {
        let base = std::env::var("APPDATA")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| paths::home().display().to_string());
        return PathBuf::from(base).join("Block").join("goose").join("config");
    }
    #[cfg(unix)]
    {
        paths::home().join(".config").join("goose")
    }
}

/// Python: `_cline_providers_path` — общий для расширения VS Code, CLI и SDK.
fn cline_providers_path() -> PathBuf {
    paths::home()
        .join(".cline")
        .join("data")
        .join("settings")
        .join("providers.json")
}

/// Python: `_crush_config_path` — legacy JSON всё ещё обнаруживается;
/// %LOCALAPPDATA%\crush\crush.json — файл состояния, в него писать нельзя.
fn crush_config_path() -> PathBuf {
    paths::home().join(".config").join("crush").join("crush.json")
}

/// Python: `_opencode_file` — глобальный конфиг OpenCode на всех платформах.
fn opencode_file() -> PathBuf {
    paths::home()
        .join(".config")
        .join("opencode")
        .join("opencode.json")
}

/// Python: `_dsh_home` — $DSH_HOME или ~/.dsh.
fn dsh_home() -> PathBuf {
    let env = std::env::var("DSH_HOME").unwrap_or_default();
    let env = env.trim();
    if !env.is_empty() {
        return paths::expanduser(env);
    }
    paths::home().join(".dsh")
}

/// Python: `_openclaw_config_path` — json5; чистый JSON — его подмножество,
/// поэтому слияние возможно, только если файл без комментариев.
fn openclaw_config_path() -> PathBuf {
    paths::home().join(".openclaw").join("openclaw.json")
}

/// Python: `_client_local_path` — куда лёг бы конфиг приложения на этом ПК
/// (target «local»).
fn client_local_path(app: &str) -> PathBuf {
    match app {
        "opencode" => opencode_file(),
        "continue" => paths::home().join(".continue").join("config.yaml"),
        "zed" => zed_settings_path(),
        "goose" => goose_dir().join("custom_providers").join("basalt.json"),
        "aider" => paths::home().join(".aider.conf.yml"),
        "cline" => cline_providers_path(),
        "crush" => crush_config_path(),
        "dsh" => dsh_home().join("cordis.patch.yml"),
        "openclaw" => openclaw_config_path(),
        _ => paths::home().join(".openclaude.json"), // openclaude
    }
}

fn remote_name(app: &str) -> &'static str {
    CLIENT_REMOTE
        .iter()
        .find(|(k, _)| *k == app)
        .map(|(_, v)| *v)
        .unwrap_or("")
}

/// Python: `read_settings_target` — куда писать конфиги клиентов: «local»
/// (на этом ПК) или «remote» (другой ПК), ключ settings.json «client-target».
fn read_settings_target(st: &Value) -> String {
    match st.get("client-target").and_then(|v| v.as_str()) {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => "local".to_string(),
    }
}

// -------------------------------------------------------------  модели и записи

/// Python: `_client_models` — (alias, контекст) ВСЕХ моделей из
/// basalt_config.json: в конфиги клиентов попадают все скачанные модели,
/// поэтому переключение модели в приложении не требует перегенерации.
///
/// Контекст: значение `max-context` из конфига сервера (то, что реально
/// будет крутить движок), но не выше физического предела модели из .basalt
/// (движок конфиг выше предела отвергает при старте). Если в записи нет
/// осмысленного max-context — берём физический предел пакета, и только если
/// его не удалось прочитать — 8192 (дефолт движка). Раньше здесь всегда
/// fallback'ился 8192: клиенты (OpenCode и другие) видели у модели 8K
/// вместо её настоящего потолка.
fn client_models(p: &paths::Paths) -> Vec<(String, i64)> {
    let cfg = paths::read_json(&p.config);
    let mut out: Vec<(String, i64)> = Vec::new();
    let Some(list) = cfg.get("models").and_then(|v| v.as_array()) else {
        return out;
    };
    let mut seen: std::collections::HashSet<String> = Default::default();
    for m in list {
        let Some(obj) = m.as_object() else { continue };
        let model = obj.get("model").and_then(|v| v.as_str()).unwrap_or("");
        // Python: str(m.get("alias") or model_alias(...)) — пустой alias
        // тоже «нет»
        let alias = match obj.get("alias").and_then(|v| v.as_str()) {
            Some(a) if !a.is_empty() => a.to_string(),
            _ => models::model_alias(model),
        };
        // физический предел модели из заголовка .basalt (кэш по size+mtime)
        let phys = std::path::Path::new(model)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .map(|n| config::model_probe_cached(&p.models.join(n)).get("max_context").and_then(|v| v.as_i64()))
            .flatten();
        let ctx_cfg = match obj.get("max-context") {
            Some(Value::Number(n)) => n.as_i64().filter(|x| *x > 0),
            Some(Value::String(s)) => s.trim().parse::<i64>().ok().filter(|x| *x > 0),
            _ => None,
        };
        let ctx = match (ctx_cfg, phys) {
            (Some(c), Some(mmax)) => c.min(mmax),
            (Some(c), None) => c,
            (None, Some(mmax)) => mmax,
            (None, None) => 8192,
        };
        // A17: дедуп по всем записям (не только соседним): первый алиас выигрывает
        if !alias.is_empty() && seen.insert(alias.clone()) {
            out.push((alias, ctx));
        }
    }
    out
}

/// Python: `_models_note` — «модель qwen4» при одной модели или
/// «модели: qwen4, gemma4» при нескольких.
fn models_note(mes: &[(String, i64)]) -> String {
    let names: Vec<&str> = mes.iter().map(|(a, _)| a.as_str()).collect();
    if names.len() == 1 {
        format!("модель {}", names[0])
    } else {
        format!("модели: {}", names.join(", "))
    }
}

/// Запись providers.basalt для конфига OpenCode (opencode.ai/docs/config).
///
/// Список моделей и их контекст записываются ЯВНО: в V2-схеме OpenCode есть
/// `discovery` (автообнаружение через /v1/models), но явный список надёжнее:
/// контекст берётся из basalt_config.json (`max-context`, см. client_models),
/// а не из того, что движок объявит в момент опроса; при смене контекста
/// конфиг перегенерируется менеджером (client_auto) или кнопкой «Записать».
/// Предел вывода одной модели для OpenCode: четверть контекста, не меньше
/// 1024 и не больше 32768 токенов. `limit.output` OpenCode считает потолком
/// ответа и компакции: значение больше контекста (как было с 32768 при
/// контексте 8192) ломает авто-компакцию — её запрос ужимается в остаток
/// контекста и обрывается по `finish_reason=length`.
fn opencode_output_limit(ctx: i64) -> i64 {
    let quarter = (ctx / 4).clamp(1024, 32768);
    quarter.min(ctx.saturating_sub(1).max(1))
}

fn opencode_provider(base: &str, mes: &[(String, i64)], key: &str, label: &str) -> Value {
    let mut models = Map::new();
    for (alias, ctx) in mes {
        models.insert(
            alias.clone(),
            json!({
                "name": format!("{alias} ({label})"),
                "limit": {"context": ctx, "output": opencode_output_limit(*ctx)},
                "capabilities": {"tools": true},
            }),
        );
    }
    json!({
        "name": label,
        "package": "@opencode/ai/providers/openai-compatible",
        "settings": {
            "baseURL": format!("{base}/v1"),
            "apiKey": key,
            "headerTimeout": 600000,
            "chunkTimeout": false,
        },
        "models": models,
    })
}

/// Python: `_write_opencode_local` — пишет провайдера basalt в ГЛОБАЛЬНЫЙ
/// конфиг OpenCode (~/.config/opencode/). Существующий файл, если он
/// разборный как строгий JSON, сливается (чужие провайдеры и настройки
/// сохраняются). Неразборный файл (jsonc с комментариями) не трогаем —
/// отдаём сниппет на ручное слияние, как это делает builder Zed.
fn write_opencode_local(base: &str, mes: &[(String, i64)], key: &str, label: &str) -> (bool, String) {
    let pt = opencode_file();
    let pt_s = pt.display().to_string();
    let names: Vec<&str> = mes.iter().map(|(a, _)| a.as_str()).collect();
    let provider = opencode_provider(base, mes, key, label);
    if pt.exists() {
        let old = read_json_object(&pt);
        if let Some(mut old) = old {
            // Если наш блок уже совпадает с тем, что собираемся писать — файл
            // НЕ трогаем. Каждая перезапись — это «config.updated»-reload для
            // OpenCode, а во время reload у живой сессии есть риск потерять
            // лимиты модели (context падает в дефолт 8192, окно компакции
            // сжимается до остатка → «Compaction summary reached the output
            // token limit», апстрим #57187/#56862). Нет изменений — нет reload.
            let same = old
                .get("providers")
                .and_then(|v| v.get("basalt"))
                .map(|cur| cur == &provider)
                .unwrap_or(false);
            if same {
                return (
                    true,
                    format!("{pt_s} — уже актуален, файл не перезаписан (без reload для OpenCode)"),
                );
            }
            let obj = old.as_object_mut().unwrap();
            // Python: {**prov, "basalt": provider} — чужие ключи сохраняются,
            // наш добавляется в конец (или заменяется на месте)
            let mut prov_new = match obj.get("providers").and_then(|v| v.as_object()) {
                Some(prov) => prov.clone(),
                None => Map::new(),
            };
            prov_new.insert("basalt".to_string(), provider);
            obj.insert("providers".to_string(), json!(prov_new));
            // Честный результат: «Записан» только если действительно записали
            if let Err(e) = paths::write_json(&pt, &old) {
                return (false, format!("Не удалось записать {pt_s}: {e}"));
            }
            return (true, format!("Записан {pt_s} (глобальный конфиг; модели записаны в конфиг: {})", names.join(", ")));
        }
        let p2 = clients_dir().join("opencode-basalt.json");
        let p2_s = p2.display().to_string();
        if let Err(e) = paths::write_json(&p2, &json!({"providers": {"basalt": provider}})) {
            return (false, format!("Не удалось записать сниппет {p2_s}: {e}"));
        }
        return (
            true,
            format!(
                "Существующий {pt_s} не удалось разобрать как JSON (jsonc с комментариями?) — готов сниппет {p2_s}; объедините блок providers.basalt вручную. Адрес: {base}"
            ),
        );
    }
    let data = json!({
        "$schema": "https://opencode.ai/config.json",
        "providers": {"basalt": provider},
    });
    if let Some(parent) = pt.parent() {
        let _ = fs::create_dir_all(parent);
    }
    // Честный результат: «Записан» только если действительно записали
    if let Err(e) = paths::write_json(&pt, &data) {
        return (false, format!("Не удалось записать {pt_s}: {e}"));
    }
    (true, format!("Записан {pt_s} (глобальный конфиг; модели записаны в конфиг: {})", names.join(", ")))
}

/// Читает чужой JSON-конфиг как объект: нет файла/битый/не-объект — None.
/// UTF-8 BOM в начале прощаем (его оставляют редакторы и PowerShell).
fn read_json_object(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    serde_json::from_str::<Value>(text).ok().filter(|v| v.is_object())
}

/// A12: секция «нашей» записи в чужом JSON-конфиге: создаёт путь из объектов,
/// а если по пути лежит не объект (испорченный/чужой конфиг) — заменяет его
/// пустым объектом вместо паники. Возвращает мутабельную карту секции.
fn section<'a>(obj: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    let v = obj.entry(key.to_string()).or_insert_with(|| json!({}));
    if !v.is_object() {
        *v = json!({});
    }
    v.as_object_mut().unwrap()
}

/// Запись текстового конфига, который менеджер владеет целиком (A4): если
/// содержимое уже ровно такое — файл не перезаписывается (меньше событий
/// reload у наблюдающих приложений). Возвращает Ok(true), если записали.
fn write_text_if_changed(p: &Path, text: &str) -> std::io::Result<bool> {
    if let Ok(cur) = fs::read_to_string(p) {
        if cur == text {
            return Ok(false);
        }
    }
    if let Some(parent) = p.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(p, text.as_bytes())?;
    Ok(true)
}

// -------------------------------------------------------------  генерация

/// Python: `write_client_configs` — генерация конфигов клиентов.
///
/// Конфиг приложения `app`; без target берётся значение из settings.json
/// («client-target»). Автоперегенерация на события, меняющие состояние
/// сервера, — `auto_refresh` ниже.
pub fn write(app: &str, target: Option<&str>, p: &paths::Paths) -> (bool, String) {
    let st = settings::load(&p.settings);
    let mes = client_models(p);
    if mes.is_empty() {
        return (
            false,
            "В конфиге сервера нет моделей — сначала скачайте модель (раздел «Модели»)"
                .to_string(),
        );
    }
    let app = app.trim().to_lowercase();
    if !CLIENTS.iter().any(|(k, _)| *k == app) {
        return (false, "Неизвестное приложение".to_string());
    }
    // Python: target = str(target or read_settings_target()).lower()
    let target = {
        let raw = target.filter(|t| !t.is_empty());
        let t = match raw {
            Some(t) => t.to_lowercase(),
            None => read_settings_target(&st),
        };
        if t == "local" || t == "remote" { t } else { "local".to_string() }
    };
    let (alias, _ctx) = &mes[0]; // основная модель — для форматов с одним значением
    let alias = alias.clone();
    let ns = settings::net_settings(&st, &p.key);
    let key = if ns.key.is_empty() { "local-no-key".to_string() } else { ns.key.clone() };
    let port = ns.port;
    let host = if target == "local" {
        state::NET_HOST_LOCAL.to_string()
    } else {
        if ns.mode != "lan" {
            return (
                false,
                "Сервер слушает только этот ПК — включите «Домашняя сеть» в карточке API и повторите"
                    .to_string(),
            );
        }
        match hw::lan_ip() {
            None => {
                return (
                    false,
                    "Не удалось определить IP этого ПК — проверьте сетевые подключения".to_string(),
                )
            }
            Some(ip) => {
                if ns.key.is_empty() {
                    return (
                        false,
                        "Для доступа из домашней сети нужен API-ключ — включите его в карточке API"
                            .to_string(),
                    );
                }
                ip
            }
        }
    };
    let base = format!("http://{host}:{port}");
    match app.as_str() {
        "opencode" => opencode_branch(&base, &mes, &key, &target),
        "continue" => continue_branch(&base, &mes, &key, &target),
        "zed" => zed_branch(&base, &mes, &key, &target, ns.key.is_empty()),
        "goose" => goose_branch(&base, &mes, &target, ns.key.is_empty()),
        "cline" => cline_branch(&base, &mes, &key, &target),
        "crush" => crush_branch(&base, &mes, &key, &target),
        "dsh" => dsh_branch(&base, &mes, &target, ns.key.is_empty(), &key),
        "openclaw" => openclaw_branch(&base, &mes, &key, &alias, &target, ns.key.is_empty()),
        "openclaude" => openclaude_branch(&base, &mes, &key, &alias, &target, ns.key.is_empty()),
        _ => aider_branch(&base, &mes, &key, &alias, &target),
    }
}

/// Предпросмотр того, что будет записано в конфиг клиента — НИЧЕГО не пишет
/// (в отличие от `write`). Для карточки «Конфиги клиентов»: адрес, наличие
/// ключа, список моделей с контекстом (у OpenCode — ещё и предел вывода).
/// Пользователь видит результат до нажатия «Записать».
pub(crate) fn preview(app_name: &str, target: Option<&str>, p: &paths::Paths) -> Value {
    let st = settings::load(&p.settings);
    let app = app_name.trim().to_lowercase();
    if !CLIENTS.iter().any(|(k, _)| *k == app) {
        return json!({"ok": false, "message": "Неизвестное приложение"});
    }
    let tgt = {
        let raw = target.filter(|t| !t.is_empty());
        let t = match raw {
            Some(t) => t.to_lowercase(),
            None => read_settings_target(&st),
        };
        if t == "local" || t == "remote" {
            t
        } else {
            "local".to_string()
        }
    };
    let ns = settings::net_settings(&st, &p.key);
    let host = if tgt == "remote" {
        if ns.mode != "lan" {
            return json!({
                "ok": false,
                "message": "Сервер слушает только этот ПК — включите «Домашняя сеть» в карточке API и повторите"
            });
        }
        match hw::lan_ip() {
            None => {
                return json!({
                    "ok": false,
                    "message": "Не удалось определить IP этого ПК — проверьте сетевые подключения"
                })
            }
            Some(ip) => ip,
        }
    } else {
        state::NET_HOST_LOCAL.to_string()
    };
    let mes = client_models(p);
    if mes.is_empty() {
        return json!({
            "ok": false,
            "message": "В конфиге сервера нет моделей — сначала скачайте модель (раздел «Модели»)"
        });
    }
    json!({
        "ok": true,
        "app": app,
        "target": tgt,
        "base_url": format!("http://{host}:{}", ns.port),
        "key_set": !ns.key.is_empty(),
        "models": mes.iter().map(|(alias, ctx)| {
            let mut m = json!({"alias": alias, "context": ctx});
            if app == "opencode" {
                m["output"] = json!(opencode_output_limit(*ctx));
            }
            m
        }).collect::<Vec<_>>(),
    })
}

/// Автоперегенерация конфигов клиентов — настройка «client_auto» (ПК, где
/// запущен сервер). Вызывается на события, меняющие состояние сервера:
/// закачка модели, сохранение параметров запуска, смена сети, перенос
/// моделей.
///
/// Обновляются только конфиги, которые менеджер уже записал (признак
/// «записан» в карточке «Конфиги клиентов»): target «local» — файл конфига
/// приложения с нашим блоком, target «remote» — файл в basalt-clients.
/// Для неподключённых приложений ничего не создаётся: ни новых файлов, ни
/// новых папок. Возвращает число обновлённых конфигов.
pub fn auto_refresh(p: &paths::Paths) -> usize {
    let st = settings::load(&p.settings);
    // по умолчанию включено (как и в снимке состояния): выключить можно
    // тумблером «Автоперегенерация конфигов» в карточке API
    if !st.get("client_auto").and_then(|v| v.as_bool()).unwrap_or(true) {
        return 0;
    }
    let target = read_settings_target(&st);
    let mut n = 0;
    if target == "remote" {
        // папки basalt-clients нет — нечего обновлять (и создавать не будем)
        let Some(cd) = find_clients_dir() else { return 0 };
        for (app, _) in CLIENTS {
            if !cd.join(remote_name(app)).exists() {
                continue;
            }
            if write(app, Some("remote"), p).0 {
                n += 1;
            }
        }
    } else {
        for (app, _) in CLIENTS {
            let pth = client_local_path(app);
            if !(pth.exists() && has_basalt_block(app, &pth)) {
                continue;
            }
            if write(app, Some("local"), p).0 {
                n += 1;
            }
        }
    }
    n
}

/// Python: ветка opencode (4582–4594).
fn opencode_branch(base: &str, mes: &[(String, i64)], key: &str, target: &str) -> (bool, String) {
    let label = if target == "local" { "Basalt, local" } else { "Basalt" };
    if target == "local" {
        return write_opencode_local(base, mes, key, label);
    }
    let data = json!({
        "$schema": "https://opencode.ai/config.json",
        "providers": {"basalt": opencode_provider(base, mes, key, label)},
    });
    let pt = clients_dir().join("opencode.json");
    let pt_s = pt.display().to_string();
    let _ = paths::write_json(&pt, &data);
    clients_readme();
    (
        true,
        format!(
            "Файл {pt_s} — на другом ПК положите как глобальный конфиг ~/.config/opencode/opencode.json (если там уже есть конфиг — влейте блок providers.basalt, не затирайте файл). Внутри адрес {base} и ключ; см. README.txt там же"
        ),
    )
}

/// Python: ветка continue (4596–4625).
fn continue_branch(base: &str, mes: &[(String, i64)], key: &str, target: &str) -> (bool, String) {
    let mut blocks = String::new();
    for (a, _) in mes {
        blocks += &format!(
            "  - name: {a} (Basalt)\n    provider: openai\n    model: {a}\n    apiBase: {base}/v1\n    apiKey: {key}\n    roles:\n      - chat\n      - edit\n      - apply\n"
        );
    }
    let names: Vec<&str> = mes.iter().map(|(a, _)| a.as_str()).collect();
    let text = format!(
        "# Сгенерировано Basalt Manager. Модели: {}. Сервер: {base}\nname: Basalt\nversion: 1.0.0\nschema: v1\nmodels:\n{blocks}",
        names.join(", ")
    );
    if target == "local" {
        let p = paths::home().join(".continue").join("config.yaml");
        let p_s = p.display().to_string();
        match write_text_if_changed(&p, &text) {
            Err(e) => return (false, format!("Не удалось записать {p_s}: {e}")),
            Ok(false) => return (true, format!("{p_s} — конфиг уже актуален, файл не перезаписан")),
            Ok(true) => {}
        }
        return (true, format!("Записан {p_s} ({})", models_note(mes)));
    }
    let p = clients_dir().join("continue-config.yaml");
    let p_s = p.display().to_string();
    let _ = fs::write(&p, text.as_bytes());
    clients_readme();
    (
        true,
        format!(
            "Файл {p_s} — на другом ПК положите как ~/.continue/config.yaml (Windows: %USERPROFILE%\\.continue\\config.yaml). Внутри ключ; см. README.txt"
        ),
    )
}

/// Python: ветка zed (4627–4667).
fn zed_branch(base: &str, mes: &[(String, i64)], key: &str, target: &str, no_key: bool) -> (bool, String) {
    let mut available = Vec::new();
    for (a, c) in mes {
        available.push(json!({
            "name": a,
            "display_name": format!("{a} (Basalt)"),
            "max_tokens": c,
            "capabilities": {"tools": true},
        }));
    }
    let block = json!({
        "api_url": format!("{base}/v1"),
        "available_models": available,
    });
    let snippet = json!({"language_models": {"openai_compatible": {"basalt": block.clone()}}});
    let snippet_text = format!("{}\n", serde_json::to_string_pretty(&snippet).unwrap_or_default());
    let key_note = if no_key {
        "Ключ в файл не кладётся (так устроен Zed): введите его в Agent Settings → LLM Providers → Basalt или задайте переменную среды BASALT_API_KEY (сервер без ключа — подойдёт любой).".to_string()
    } else {
        format!(
            "Ключ в файл не кладётся (так устроен Zed): введите его в Agent Settings → LLM Providers → Basalt или задайте переменную среды BASALT_API_KEY (значение: {key})."
        )
    };
    if target == "remote" {
        let p = clients_dir().join("zed-settings.json");
        let p_s = p.display().to_string();
        let _ = fs::write(&p, snippet_text.as_bytes());
        clients_readme();
        return (
            true,
            format!(
                "Файл {p_s} — на другом ПК влейте блок language_models в settings.json (zed: open settings). {key_note} Адрес: {base}"
            ),
        );
    }
    let pt = zed_settings_path();
    let pt_s = pt.display().to_string();
    let mut old: Option<Value> = None;
    if pt.exists() {
        old = read_json_object(&pt);
        if old.is_none() {
            // чужой/нерегулярный файл не трогаем — отдаём сниппет
            let p2 = clients_dir().join("zed-settings.json");
            let p2_s = p2.display().to_string();
            let _ = fs::write(&p2, snippet_text.as_bytes());
            return (
                true,
                format!(
                    "Существующий {pt_s} не удалось разобрать как JSON — готов сниппет {p2_s}; объедините блоки вручную. {key_note}"
                ),
            );
        }
    }
    let mut old = old.unwrap_or_else(|| json!({})); // файла нет — создаём сами
    let before = old.clone();
    let obj = old.as_object_mut().unwrap();
    // section(): секция «нашей» записи; если по пути лежит не объект (чужой
    // конфиг испорчен) — заменяем на пустой объект, а не паникуем (A12)
    let oc = section(section(obj, "language_models"), "openai_compatible");
    oc.insert("basalt".to_string(), block);
    if old == before {
        // A4: блок не изменился — файл не трогаем (меньше перезагрузок клиента)
        return (true, format!("{pt_s} — провайдер «basalt» уже актуален, файл не перезаписан"));
    }
    if let Some(parent) = pt.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Err(e) = paths::write_json(&pt, &old) {
        return (false, format!("Не удалось записать {pt_s}: {e}"));
    }
    (true, format!("Провайдер «basalt» записан в {pt_s}. {key_note}"))
}

/// Python: ветка goose (4669–4696).
fn goose_branch(base: &str, mes: &[(String, i64)], target: &str, no_key: bool) -> (bool, String) {
    let names: Vec<&str> = mes.iter().map(|(a, _)| a.as_str()).collect();
    let mut models_list = Vec::new();
    for (a, c) in mes {
        models_list.push(json!({"name": a, "context_limit": c}));
    }
    let provider = json!({
        "name": "basalt",
        "engine": "openai",
        "display_name": "Basalt",
        "description": format!("Локальные модели Basalt: {}", names.join(", ")),
        "api_key_env": "BASALT_API_KEY",
        "base_url": format!("{base}/v1/chat/completions"),
        "models": models_list,
        "supports_streaming": true,
        "requires_auth": !no_key,
    });
    let text = format!("{}\n", serde_json::to_string_pretty(&provider).unwrap_or_default());
    if target == "remote" {
        let p = clients_dir().join("goose-basalt.json");
        let p_s = p.display().to_string();
        let _ = fs::write(&p, text.as_bytes());
        clients_readme();
        return (
            true,
            format!(
                "Файл {p_s} — на другом ПК положите как ~/.config/goose/custom_providers/basalt.json (Windows: %APPDATA%\\Block\\goose\\config\\custom_providers\\), затем goose configure → Basalt. Ключ: export BASALT_API_KEY=<ключ>. Адрес: {base}; см. README.txt"
            ),
        );
    }
    let p = goose_dir().join("custom_providers").join("basalt.json");
    let p_s = p.display().to_string();
    match write_text_if_changed(&p, &text) {
        Err(e) => return (false, format!("Не удалось записать {p_s}: {e}")),
        Ok(false) => return (true, format!("{p_s} — провайдер уже актуален, файл не перезаписан")),
        Ok(true) => {}
    }
    let mut msg = format!(
        "Провайдер записан: {p_s}. Выберите его: goose configure → Basalt (или active_provider: basalt)"
    );
    if no_key {
        msg += ". Ключ не задан — сервер принимает запросы без него";
    } else {
        msg += ". Ключ: export BASALT_API_KEY=<ключ из карточки API>";
    }
    (true, msg)
}

/// Python: ветка cline (4698–4735).
fn cline_branch(base: &str, mes: &[(String, i64)], key: &str, target: &str) -> (bool, String) {
    let entry = json!({
        "settings": {
            "provider": "openai-compatible",
            "baseUrl": format!("{base}/v1"),
            "apiKey": key,
        },
        "updatedAt": utc_now_iso(),
        "tokenSource": "manual",
    });
    let snippet = json!({"providers": {"openai-compatible": entry.clone()}});
    let snippet_text = format!("{}\n", serde_json::to_string_pretty(&snippet).unwrap_or_default());
    if target == "remote" {
        let p = clients_dir().join("cline-providers.json");
        let p_s = p.display().to_string();
        let _ = fs::write(&p, snippet_text.as_bytes());
        clients_readme();
        return (
            true,
            format!(
                "Файл {p_s} — на другом ПК влейте запись openai-compatible в секцию providers файла ~/.cline/data/settings/providers.json (Windows: %USERPROFILE%\\.cline\\data\\settings\\providers.json) и перезапустите Cline. Внутри адрес {base} и ключ; см. README.txt"
            ),
        );
    }
    let pt = cline_providers_path();
    let pt_s = pt.display().to_string();
    let mut old: Option<Value> = None;
    if pt.exists() {
        old = read_json_object(&pt);
    }
    if pt.exists() && old.is_none() {
        let p2 = clients_dir().join("cline-providers.json");
        let p2_s = p2.display().to_string();
        let _ = fs::write(&p2, snippet_text.as_bytes());
        return (
            true,
            format!(
                "Существующий {pt_s} не удалось разобрать — готов сниппет {p2_s}; объедините вручную либо задайте подключение в панели Cline (шестерёнка → API Provider → OpenAI Compatible). Адрес: {base}"
            ),
        );
    }
    let mut old = old.unwrap_or_else(|| json!({}));
    // A4: блок тот же (updatedAt на сравнение не смотрим) — файл не трогаем
    let same = {
        let obj = old.as_object_mut().unwrap();
        let prov = section(obj, "providers");
        let same = prov
            .get("openai-compatible")
            .and_then(|v| v.as_object())
            .map(|m| {
                let mut a = m.clone();
                a.remove("updatedAt");
                let mut b = entry.as_object().cloned().unwrap_or_default();
                b.remove("updatedAt");
                a == b
            })
            .unwrap_or(false);
        prov.insert("openai-compatible".to_string(), entry);
        same
    };
    if same {
        return (true, format!("{pt_s} — провайдер openai-compatible уже актуален, файл не перезаписан"));
    }
    if let Some(parent) = pt.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Err(e) = paths::write_json(&pt, &old) {
        return (false, format!("Не удалось записать {pt_s}: {e}"));
    }
    (
        true,
        format!(
            "Провайдер openai-compatible записан в {pt_s} — перезапустите Cline (VS Code); ID моделей введите в панели Cline ({})",
            models_note(mes)
        ),
    )
}

/// Python: ветка crush (4737–4781).
fn crush_branch(base: &str, mes: &[(String, i64)], key: &str, target: &str) -> (bool, String) {
    let mut models_list = Vec::new();
    for (a, c) in mes {
        models_list.push(json!({
            "id": a, "name": a,
            "pricing": {"input": 0, "output": 0, "cache_create": 0, "cache_hit": 0},
            "context_window": c,
            "default_max_tokens": c.min(&8192),
            "reasoning": {"thinking": "none"},
            "capabilities": {"vision": false, "audio": false},
        }));
    }
    let provider = json!({
        "name": "Basalt",
        "base_url": format!("{base}/v1"),
        "type": "openai",
        "api_key": key,
        "discover_models": false,
        "models": models_list,
    });
    let snippet = json!({
        "$schema": "https://charm.land/crush.json",
        "providers": {"basalt": provider},
    });
    let snippet_text = format!("{}\n", serde_json::to_string_pretty(&snippet).unwrap_or_default());
    if target == "remote" {
        let p = clients_dir().join("crush-basalt.json");
        let p_s = p.display().to_string();
        let _ = fs::write(&p, snippet_text.as_bytes());
        clients_readme();
        return (
            true,
            format!(
                "Файл {p_s} — на другом ПК влейте провайдера basalt в секцию providers файла ~/.config/crush/crush.json (Windows: %USERPROFILE%\\.config\\crush\\crush.json). Внутри адрес {base} и ключ; см. README.txt"
            ),
        );
    }
    let pt = crush_config_path();
    let pt_s = pt.display().to_string();
    let mut old: Option<Value> = None;
    if pt.exists() {
        old = read_json_object(&pt);
    }
    if pt.exists() && old.is_none() {
        let p2 = clients_dir().join("crush-basalt.json");
        let p2_s = p2.display().to_string();
        let _ = fs::write(&p2, snippet_text.as_bytes());
        return (
            true,
            format!(
                "Существующий {pt_s} не удалось разобрать как JSON — готов сниппет {p2_s}; объедините блоки вручную. Адрес: {base}"
            ),
        );
    }
    let mut old = old.unwrap_or_else(|| json!({}));
    let before = old.clone();
    {
        let obj = old.as_object_mut().unwrap();
        section(obj, "providers").insert("basalt".to_string(), provider);
    }
    if old == before {
        return (true, format!("{pt_s} — провайдер basalt уже актуален, файл не перезаписан"));
    }
    if let Some(parent) = pt.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Err(e) = paths::write_json(&pt, &old) {
        return (false, format!("Не удалось записать {pt_s}: {e}"));
    }
    (
        true,
        format!("Провайдер basalt записан в {pt_s} — выберите модель в Crush: /models → Basalt"),
    )
}

/// Python: ветка dsh (4783–4822): home-патч $DSH_HOME/cordis.patch.yml —
/// YAML менеджер не смешивает автоматически, существующий файл не трогаем.
fn dsh_branch(base: &str, mes: &[(String, i64)], target: &str, no_key: bool, key: &str) -> (bool, String) {
    let names: Vec<&str> = mes.iter().map(|(a, _)| a.as_str()).collect();
    let mut models_lines = String::new();
    for (a, _) in mes {
        models_lines += &format!("          - id: {a}\n");
    }
    let text = format!(
        "# Сгенерировано Basalt Manager. Модели: {}. Сервер: {base}\n- insert:\n    - id: llm-pi-ai-basalt\n      name: '@deepseek-ai/dsh-llm-pi-ai/provider'\n      config:\n        provider: basalt\n        displayName: Basalt\n        apiKeyEnv: BASALT_API_KEY\n        api: openai-completions\n        baseURL: {base}/v1\n        models:\n{models_lines}",
        names.join(", ")
    );
    if target == "remote" {
        let p = clients_dir().join("dsh-cordis-patch.yml");
        let p_s = p.display().to_string();
        let _ = fs::write(&p, text.as_bytes());
        clients_readme();
        return (
            true,
            format!(
                "Файл {p_s} — на другом ПК допишите строку «- insert:» в файл ~/.dsh/cordis.patch.yml (или $DSH_HOME/cordis.patch.yml). Ключ: задайте переменную среды BASALT_API_KEY. Внутри адрес {base}; см. README.txt там же"
            ),
        );
    }
    let p = dsh_home().join("cordis.patch.yml");
    let p_s = p.display().to_string();
    if p.exists() {
        let p2 = clients_dir().join("dsh-cordis-patch.yml");
        let p2_s = p2.display().to_string();
        let _ = fs::write(&p2, text.as_bytes());
        return (
            true,
            format!(
                "Файл {p_s} уже существует — YAML автоматически не смешивается; готов сниппет {p2_s}: допишите строку «- insert:» в конец файла. Адрес: {base}. Ключ: задайте переменную среды BASALT_API_KEY"
            ),
        );
    }
    if let Some(parent) = p.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(&p, text.as_bytes());
    let key_note = if no_key {
        "подойдёт любое значение — сервер работает без ключа".to_string()
    } else {
        format!("Значение: {key}")
    };
    (
        true,
        format!(
            "Записан {p_s} — провайдер Basalt для всех профилей dsh ({}). Ключ: задайте переменную среды BASALT_API_KEY ({key_note})",
            names.join(", ")
        ),
    )
}

/// Python: ветка openclaw (4824–4897).
fn openclaw_branch(base: &str, mes: &[(String, i64)], key: &str, alias: &str, target: &str, has_key: bool) -> (bool, String) {
    let names: Vec<&str> = mes.iter().map(|(a, _)| a.as_str()).collect();
    let mut models_list = Vec::new();
    for (a, c) in mes {
        models_list.push(json!({
            "id": a, "name": format!("{a} (Basalt)"),
            "contextWindow": c, "maxTokens": c.min(&8192),
        }));
    }
    let mut provider = json!({
        "baseUrl": format!("{base}/v1"),
        "api": "openai-completions",
        "timeoutSeconds": 600,          // медленный локальный сервер
        "models": models_list,
    });
    // без ключа сервера OpenClaw требует явный auth: "none" (иначе шлёт
    // пустой Authorization и проверка онбординга падает)
    if has_key {
        provider
            .as_object_mut()
            .unwrap()
            .insert("apiKey".to_string(), json!(key));
    } else {
        provider
            .as_object_mut()
            .unwrap()
            .insert("auth".to_string(), json!("none"));
    }
    let snippet = json!({
        "agents": {"defaults": {"model": {"primary": format!("basalt/{alias}")}}},
        "models": {"providers": {"basalt": provider.clone()}},
    });
    let snippet_text = format!("{}\n", serde_json::to_string_pretty(&snippet).unwrap_or_default());
    if target == "remote" {
        let p = clients_dir().join("openclaw-basalt.json");
        let p_s = p.display().to_string();
        let _ = fs::write(&p, snippet_text.as_bytes());
        clients_readme();
        return (
            true,
            format!(
                "Файл {p_s} — на другом ПК влейте блоки models.providers.basalt и agents.defaults в ~/.openclaw/openclaw.json (Windows: %USERPROFILE%\\.openclaw\\openclaw.json), затем openclaw gateway restart. Внутри адрес {base}; см. README.txt"
            ),
        );
    }
    let pt = openclaw_config_path();
    let pt_s = pt.display().to_string();
    let mut old: Option<Value> = None;
    if pt.exists() {
        old = read_json_object(&pt);
    }
    if pt.exists() && old.is_none() {
        let p2 = clients_dir().join("openclaw-basalt.json");
        let p2_s = p2.display().to_string();
        let _ = fs::write(&p2, snippet_text.as_bytes());
        return (
            true,
            format!(
                "Существующий {pt_s} не удалось разобрать (json5 с комментариями?) — готов сниппет {p2_s}; объедините блоки basalt вручную. Адрес: {base}"
            ),
        );
    }
    let mut old = old.unwrap_or_else(|| json!({}));
    let before = old.clone();
    // слияние: провайдер + модель по умолчанию (чужих настроек не трогаем)
    let prov = section(section(old.as_object_mut().unwrap(), "models"), "providers");
    prov.insert("basalt".to_string(), provider);
    let model_sec = section(
        section(section(old.as_object_mut().unwrap(), "agents"), "defaults"),
        "model",
    );
    let mut primary_set = false;
    let no_primary = model_sec
        .get("primary")
        .map(|v| v.as_str().unwrap_or("").is_empty())
        .unwrap_or(true);
    if no_primary {
        model_sec.insert("primary".to_string(), json!(format!("basalt/{alias}")));
        primary_set = true;
    }
    if old == before {
        return (true, format!("{pt_s} — провайдер basalt уже актуален, файл не перезаписан"));
    }
    if let Some(parent) = pt.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Err(e) = paths::write_json(&pt, &old) {
        return (false, format!("Не удалось записать {pt_s}: {e}"));
    }
    let mut msg = format!(
        "Провайдер basalt записан в {pt_s} ({}); перезапустите: openclaw gateway restart",
        names.join(", ")
    );
    if primary_set {
        msg += &format!("; модель по умолчанию: basalt/{alias}");
    }
    (true, msg)
}

/// Python: ветка openclaude (4899–4944).
fn openclaude_branch(base: &str, mes: &[(String, i64)], key: &str, alias: &str, target: &str, has_key: bool) -> (bool, String) {
    let mut env = Map::new();
    env.insert("OPENCLAUDE_USE_OPENAI".to_string(), json!("1"));
    env.insert("OPENAI_BASE_URL".to_string(), json!(format!("{base}/v1")));
    env.insert("OPENAI_MODEL".to_string(), json!(alias));
    if has_key {
        env.insert("OPENAI_API_KEY".to_string(), json!(key));
    }
    let mut cw = Map::new();
    let mut mo = Map::new();
    for (a, c) in mes {
        cw.insert(a.clone(), json!(c));
        mo.insert(a.clone(), json!(c.min(&8192)));
    }
    env.insert(
        "OPENCLAUDE_OPENAI_CONTEXT_WINDOWS".to_string(),
        json!(cw),
    );
    env.insert(
        "OPENCLAUDE_OPENAI_MAX_OUTPUT_TOKENS".to_string(),
        json!(mo),
    );
    let env_json = json!({"env": env});
    if target == "remote" {
        let p = clients_dir().join("openclaude-env.json");
        let p_s = p.display().to_string();
        let _ = paths::write_json(&p, &env_json);
        clients_readme();
        return (
            true,
            format!(
                "Файл {p_s} — на другом ПК объедините блок env с глобальным ~/.openclaude.json (Windows: %USERPROFILE%\\.openclaude.json), затем перезапустите openclaude. Ключ: OPENAI_API_KEY. См. README.txt"
            ),
        );
    }
    let pt = paths::home().join(".openclaude.json");
    let pt_s = pt.display().to_string();
    let old: Option<Value> = if !pt.is_file() {
        Some(json!({})) // файла нет — создаём с нуля
    } else {
        read_json_object(&pt)
    };
    let Some(mut old) = old else {
        let snippet = clients_dir().join("openclaude-env.json");
        let snippet_s = snippet.display().to_string();
        let _ = paths::write_json(&snippet, &env_json);
        return (
            true,
            format!("{pt_s} не удаётся разобрать как JSON — готов сниппет {snippet_s}; объедините блок env вручную."),
        );
    };
    let before = old.clone();
    {
        let env_sec = section(old.as_object_mut().unwrap(), "env");
        for (k, v) in env {
            env_sec.insert(k, v);
        }
    }
    if old == before {
        return (true, format!("{pt_s} — блок env уже актуален, файл не перезаписан"));
    }
    if let Err(e) = paths::write_json(&pt, &old) {
        return (false, format!("Не удалось записать {pt_s}: {e}"));
    }
    #[cfg(unix)]
    {
        // в конфиге может быть ключ — закрываем права
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&pt, fs::Permissions::from_mode(0o600));
    }
    (
        true,
        format!("Блок env записан в {pt_s} (модель {alias}); перезапустите openclaude"),
    )
}

/// Python: aider — формат принимает одну модель: берём основную, остальные
/// перечисляем в комментарии (переключение = заменить значение строки model:).
fn aider_branch(base: &str, mes: &[(String, i64)], key: &str, alias: &str, target: &str) -> (bool, String) {
    let others: Vec<&str> = mes.iter().map(|(a, _)| a.as_str()).filter(|a| *a != alias).collect();
    let note = if others.is_empty() {
        String::new()
    } else {
        format!("# Также доступны: {} — для переключения замените имя в строке model:\n", others.join(", "))
    };
    let text = format!(
        "# Сгенерировано Basalt Manager. Сервер: {base}\n{note}model: openai/{alias}\nopenai-api-base: {base}/v1\nopenai-api-key: {key}\n"
    );
    if target == "local" {
        let p = paths::home().join(".aider.conf.yml");
        let p_s = p.display().to_string();
        match write_text_if_changed(&p, &text) {
            Err(e) => return (false, format!("Не удалось записать {p_s}: {e}")),
            Ok(false) => return (true, format!("{p_s} — конфиг уже актуален, файл не перезаписан")),
            Ok(true) => {}
        }
        let mut msg = format!("Записан {p_s} (модель openai/{alias})");
        if !others.is_empty() {
            msg += &format!(
                "; другие скачанные модели: {} — переключаются строкой model:",
                others.join(", ")
            );
        }
        msg += ". Aider также читает .aider.conf.yml в корне проекта — он важнее домашнего";
        return (true, msg);
    }
    let p = clients_dir().join("aider.conf.yml");
    let p_s = p.display().to_string();
    let _ = fs::write(&p, text.as_bytes());
    clients_readme();
    (
        true,
        format!(
            "Файл {p_s} — на другом ПК положите в корень проекта (.aider.conf.yml) или в домашнюю папку. Внутри адрес {base} и ключ; см. README.txt"
        ),
    )
}

/// Python: `time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())` — UTC-время
/// без сторонних библиотек (гражданские даты из дней эпохи).
fn utc_now_iso() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, (rem % 3600) / 60, rem % 60)
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

// -------------------------------------------------------------  состояние карточки

/// Кэш проверки блока: путь -> (метка файла (mtime_ns, размер), признак).
/// Карточки приложений пересчитываются на каждом опросе состояния, а читать
/// и разбирать чужие конфиги каждые две секунды незачем.
static BLOCK_CACHE: OnceLock<Mutex<HashMap<String, (i64, u64, bool)>>> = OnceLock::new();

fn block_cache() -> &'static Mutex<HashMap<String, (i64, u64, bool)>> {
    BLOCK_CACHE.get_or_init(Default::default)
}

fn cache_key(p: &Path) -> String {
    p.to_string_lossy().to_string()
}

/// Python: `_basalt_block_present` — содержит ли конфиг приложения блок
/// Basalt, который поставил менеджер.
fn basalt_block_present(app: &str, p: &Path) -> bool {
    if app == "goose" {
        return true; // отдельный файл менеджера
    }
    let Ok(text) = fs::read_to_string(p) else {
        return false;
    };
    if OWNED_CLIENT_APPS.iter().any(|&x| x == app) {
        // Continue, Aider, dsh — текст с отметкой
        return text.contains(OWN_MARK);
    }
    if app == "openclaude" {
        match serde_json::from_str::<Value>(&text) {
            Ok(node) => match node.get("env").and_then(|v| v.as_object()) {
                Some(env) => OPENCLAUDE_ENV_KEYS.iter().any(|k| env.contains_key(*k)),
                None => false,
            },
            // разобрать не удалось — по наличию наших ключей в тексте
            Err(_) => OPENCLAUDE_ENV_KEYS.iter().any(|k| text.contains(*k)),
        }
    } else {
        let keys: &[&str] = match app {
            "opencode" => &["providers", "basalt"],
            "zed" => &["language_models", "openai_compatible", "basalt"],
            "cline" => &["providers", "openai-compatible"],
            "crush" => &["providers", "basalt"],
            "openclaw" => &["models", "providers", "basalt"],
            _ => &[],
        };
        if keys.is_empty() {
            return true;
        }
        let Ok(node) = serde_json::from_str::<Value>(&text) else {
            // YAML и прочие — по имени провайдера
            return text.to_lowercase().contains("basalt");
        };
        let mut cur = node;
        for k in keys {
            match cur.get(*k) {
                Some(next) => cur = next.clone(),
                None => return false,
            }
        }
        true
    }
}

/// Python: `_has_basalt_block` — то же, что `_basalt_block_present`, но с
/// кэшем по метке файла.
pub(crate) fn has_basalt_block(app: &str, p: &Path) -> bool {
    let stamp = match p.metadata() {
        Ok(m) => {
            let ns = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos() as i64)
                .unwrap_or(0);
            (ns, m.len())
        }
        Err(_) => {
            forget_client(p);
            return false;
        }
    };
    let key = cache_key(p);
    {
        let cache = block_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some((ns, sz, found)) = cache.get(&key) {
            if (*ns, *sz) == stamp {
                return *found;
            }
        }
    }
    let found = basalt_block_present(app, p);
    block_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, (stamp.0, stamp.1, found));
    found
}

/// Python: `_forget_client` — сбросить кэш-признак после того, как менеджер
/// сам тронул конфиг.
pub(crate) fn forget_client(p: &Path) {
    block_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&cache_key(p));
}

/// Python: `clients_state` — состояние карточки «Приложения»: цель
/// (local/remote), путь конфига, записан ли он уже.
pub fn state(st: &Value) -> Vec<Value> {
    let target = read_settings_target(st);
    // существующая папка basalt-clients (не создаём)
    let cdir = find_clients_dir();
    let mut out = Vec::new();
    for (app, name) in CLIENTS {
        let (where_, written) = if target == "remote" {
            let rname = remote_name(app);
            match &cdir {
                Some(cd) => {
                    let pth = cd.join(rname);
                    (pth.to_string_lossy().to_string(), pth.exists())
                }
                // папки ещё нет — показываем тот путь, куда панель запишет файл
                // при генерации (имя «Загрузок» берём реальное, а не русское:
                // на не-русской системе это Downloads)
                None => (
                    downloads_path().join("basalt-clients").join(&rname)
                        .to_string_lossy().to_string(),
                    false,
                ),
            }
        } else {
            let pth = client_local_path(app);
            let where_ = pth.to_string_lossy().to_string();
            // конфиг может принадлежать самому приложению, поэтому «записан»
            // означает «в файле есть наш блок», а не «файл есть на диске»
            let written = pth.exists() && has_basalt_block(app, &pth);
            (where_, written)
        };
        out.push(json!({"id": app, "name": name, "target": target,
                        "where": where_, "written": written}));
    }
    out
}

// -------------------------------------------------------------  удаление

/// Python: `_strip_basalt_block` — убрать блок Basalt из конфига, который
/// принадлежит самому приложению. Чужие настройки не трогаются.
/// Возвращает текст ошибки или None при успехе.
fn strip_basalt_block(app: &str, p: &Path) -> Option<String> {
    let p_s = p.display().to_string();
    let text = fs::read_to_string(p).ok()?;
    let Ok(mut old) = serde_json::from_str::<Value>(&text) else {
        return Some(format!("{p_s} не удаётся разобрать как JSON — удалите блок Basalt вручную"));
    };
    if !old.is_object() {
        return Some(format!("{p_s} не является JSON-объектом — удалите блок Basalt вручную"));
    }
    let obj = old.as_object_mut().unwrap();
    match app {
        "opencode" => {
            if let Some(prov) = obj.get_mut("providers").and_then(|v| v.as_object_mut()) {
                prov.remove("basalt");
            }
        }
        "zed" => {
            if let Some(lm) = obj.get_mut("language_models").and_then(|v| v.as_object_mut()) {
                if let Some(oc) = lm.get_mut("openai_compatible").and_then(|v| v.as_object_mut()) {
                    oc.remove("basalt");
                }
            }
        }
        "cline" | "crush" => {
            let name = if app == "cline" { "openai-compatible" } else { "basalt" };
            if let Some(prov) = obj.get_mut("providers").and_then(|v| v.as_object_mut()) {
                prov.remove(name);
            }
        }
        "openclaw" => {
            if let Some(prov) = obj
                .get_mut("models")
                .and_then(|v| v.get_mut("providers"))
                .and_then(|v| v.as_object_mut())
            {
                prov.remove("basalt");
            }
            let defaults = obj
                .get("agents")
                .and_then(|v| v.get("defaults"))
                .and_then(|v| v.get("model"));
            if let Some(model_sec) = defaults.and_then(|v| v.as_object()) {
                let primary = model_sec.get("primary").and_then(|v| v.as_str()).unwrap_or("");
                if primary.starts_with("basalt/") {
                    if let Some(mo) = obj
                        .get_mut("agents")
                        .and_then(|v| v.get_mut("defaults"))
                        .and_then(|v| v.get_mut("model"))
                        .and_then(|v| v.as_object_mut())
                    {
                        mo.remove("primary");
                    }
                }
            }
        }
        "openclaude" => {
            if let Some(env) = obj.get_mut("env").and_then(|v| v.as_object_mut()) {
                for k in OPENCLAUDE_ENV_KEYS {
                    env.remove(k);
                }
            }
        }
        _ => {}
    }
    let _ = paths::write_json(p, &old);
    None
}

/// Python: `delete_client_config` — удалить сгенерированный менеджером
/// конфиг приложения. Удаляется только то, что создавал сам менеджер: общие
/// конфиги не стираются, из них убирается лишь блок Basalt; файлы, которые
/// менеджер пишет целиком, удаляются только по его отметке в тексте.
pub fn delete(app: &str) -> (bool, String) {
    let app = app.trim().to_lowercase();
    let Some((_, name)) = CLIENTS.iter().find(|(k, _)| *k == app) else {
        return (false, "Неизвестное приложение".to_string());
    };
    let st = settings::load(&paths::state_dir().join("settings.json"));
    if read_settings_target(&st) == "remote" {
        let p = clients_dir().join(remote_name(&app));
        let p_s = p.display().to_string();
        if !p.exists() {
            return (
                false,
                format!(
                    "{name}: файл {} не найден — удалять нечего",
                    p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
                ),
            );
        }
        let _ = fs::remove_file(&p);
        forget_client(&p);
        return (true, format!("Удалён {p_s}"));
    }
    let p = client_local_path(&app);
    let p_s = p.display().to_string();
    if !p.exists() {
        return (
            false,
            format!("{name}: конфиг {p_s} не найден — удалять нечего"),
        );
    }
    forget_client(&p);
    let bak = p.with_file_name(format!(
        "{}.basalt-bak",
        p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
    ));
    if bak.exists() {
        // след от прежних версий менеджера: старое содержимое есть где взять
        if app == "continue" {
            let _ = fs::copy(&bak, &p); // вернуть старый конфиг пользователя
            let _ = fs::remove_file(&bak);
            forget_client(&p);
            return (
                true,
                format!(
                    "Старый конфиг восстановлен из копии {}; модели Basalt убраны из {p_s}",
                    bak.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
                ),
            );
        }
        match strip_basalt_block(&app, &p) {
            None => {
                forget_client(&p);
                return (true, format!("Блок Basalt убран из {p_s}"));
            }
            Some(err) => return (false, err),
        }
    }
    if OWNED_CLIENT_APPS.iter().any(|&x| x == app) {
        // Goose получает свой отдельный basalt.json; остальные файлы общие —
        // стираем только по отметке менеджера, иначе их создал человек.
        if app != "goose" {
            let head: String = fs::read_to_string(&p)
                .map(|t| t.chars().take(200).collect())
                .unwrap_or_default();
            if !head.contains(OWN_MARK) {
                return (
                    false,
                    format!("{p_s} создан не менеджером — удалите блок Basalt вручную"),
                );
            }
        }
        let _ = fs::remove_file(&p);
        return (true, format!("Удалён {p_s}"));
    }
    if !has_basalt_block(&app, &p) {
        return (false, format!("{p_s}: блока Basalt там нет — удалять нечего"));
    }
    match strip_basalt_block(&app, &p) {
        None => {
            forget_client(&p);
            (true, format!("Блок Basalt убран из {p_s}"))
        }
        Some(err) => (false, err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_время_и_гражданские_даты() {
        // дни эпохи: 0 = 1970-01-01; 1970 не високосный — 364 дня в году
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(364), (1970, 12, 31));
        assert_eq!(civil_from_days(365), (1971, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        let s = utc_now_iso();
        assert_eq!(s.len(), 20, "{s}");
        assert!(s.ends_with('Z'), "{s}");
    }

    #[test]
    fn заметка_о_моделях() {
        let one = vec![("qwen4".to_string(), 32768)];
        assert_eq!(models_note(&one), "модель qwen4");
        let two = vec![("qwen4".to_string(), 32768), ("gemma4".to_string(), 8192)];
        assert_eq!(models_note(&two), "модели: qwen4, gemma4");
    }

    #[test]
    fn лимиты_opencode_не_больше_контекста() {
        assert_eq!(opencode_output_limit(8192), 2048);
        assert_eq!(opencode_output_limit(32768), 8192);
        assert_eq!(opencode_output_limit(131072), 32768);
        assert_eq!(opencode_output_limit(524288), 32768);
        assert_eq!(opencode_output_limit(2048), 1024);
        let mes = vec![("qwen4".to_string(), 524288), ("gemma4".to_string(), 8192)];
        let prov = opencode_provider("http://127.0.0.1:8080", &mes, "k", "Basalt, local");
        assert_eq!(prov["models"]["qwen4"]["limit"]["context"], 524288);
        assert_eq!(prov["models"]["qwen4"]["limit"]["output"], 32768);
        assert_eq!(prov["models"]["gemma4"]["limit"]["context"], 8192);
        assert_eq!(prov["models"]["gemma4"]["limit"]["output"], 2048);
    }

    #[test]
    fn авто_перегенерация_только_записанных() {
        // Песочница для ДОМАШНЕЙ папки: на Windows paths::home() читает
        // USERPROFILE, а не HOME, поэтому подменяем обе переменные (плюс
        // состояние и DSH_HOME) и держим общий замок тестов, которые их
        // читают, — иначе параллельный тест config мог бы увидеть чужой
        // client_auto и записать фикстуру в настоящий конфиг пользователя.
        let _lock = paths::TEST_ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        struct EnvRestore(Vec<(String, Option<std::ffi::OsString>)>);
        impl Drop for EnvRestore {
            fn drop(&mut self) {
                for (k, v) in self.0.drain(..) {
                    match v {
                        Some(v) => std::env::set_var(k, v),
                        None => std::env::remove_var(k),
                    }
                }
            }
        }
        let mut env = EnvRestore(Vec::new());
        let tmp = std::env::temp_dir().join(format!("basalt-auto-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        for k in ["HOME", "USERPROFILE", "DSH_HOME", "BASALT_MANAGER_STATE_DIR"] {
            env.0.push((k.to_string(), std::env::var_os(k)));
        }
        std::env::set_var("HOME", &tmp);
        std::env::set_var("USERPROFILE", &tmp);
        std::env::set_var("DSH_HOME", ""); // dsh_home(): пусто → ~/.dsh в песочнице
        // state_dir(): явный каталог состояния — детерминизм независимо от
        // XDG_DATA_HOME окружения CI
        std::env::set_var("BASALT_MANAGER_STATE_DIR", tmp.join(".state"));
        let p = paths::Paths::new(&serde_json::json!({
            "engine_dir": tmp.join("engine").display().to_string(),
            "models_dir": tmp.join("models").display().to_string(),
        }));
        p.ensure();
        // конфиг сервера с моделью — без моделей write откажет
        paths::write_json(&p.config, &serde_json::json!({
            "models": [{"model": "test.basalt", "alias": "tmodel", "max-context": 8192}]
        })).unwrap();
        let oc = tmp.join(".config").join("opencode").join("opencode.json");
        std::fs::create_dir_all(oc.parent().unwrap()).unwrap();

        // 1. настройка выключена (ключа в настройках нет) — ноль, чужой
        //    конфиг не тронут
        std::fs::write(&oc, r#"{"providers":{}}"#).unwrap();
        assert_eq!(auto_refresh(&p), 0);
        assert_eq!(std::fs::read_to_string(&oc).unwrap(), r#"{"providers":{}}"#);

        // 2. включено, но нашего блока нет — конфиг не тронут, файлы не созданы
        let _ = paths::write_json(&p.settings, &serde_json::json!({"client_auto": true}));
        assert_eq!(auto_refresh(&p), 0);
        assert_eq!(std::fs::read_to_string(&oc).unwrap(), r#"{"providers":{}}"#);
        assert!(!tmp.join(".aider.conf.yml").exists(), "aider не создан");
        assert!(!tmp.join("Downloads").join("basalt-clients").exists());

        // 3. включено и блок есть — конфиг обновлён (ключ из файла ключа)
        std::fs::write(&p.key, "basalt-testkey0000").unwrap();
        std::fs::write(&oc, serde_json::to_string(&serde_json::json!({
            "providers": {"basalt": {"apiKey": "basalt-oldkey0000"}}
        })).unwrap()).unwrap();
        forget_client(&oc); // кэш has_basalt_block сброшен
        assert_eq!(auto_refresh(&p), 1);
        let after = std::fs::read_to_string(&oc).unwrap();
        assert!(after.contains("basalt-testkey0000"), "ключ обновлён: {after}");
        assert!(!after.contains("basalt-oldkey0000"), "старый ключ вытеснен");

        // 3b. То же самое содержимое — файл НЕ перезаписывается (нет reload
        //     для OpenCode): write() доносит это сообщением; смена файла ключа
        //     — перезапись; снова то же содержимое — снова пропуск.
        let (ok1, msg1) = write("opencode", Some("local"), &p);
        assert!(ok1 && msg1.contains("не перезаписан"), "skip не сработал: {msg1}");
        std::fs::write(&p.key, "basalt-testkey0001").unwrap();
        let (ok2, msg2) = write("opencode", Some("local"), &p);
        assert!(ok2 && msg2.contains("Записан"), "не записалось: {msg2}");
        let after2 = std::fs::read_to_string(&oc).unwrap();
        assert!(after2.contains("basalt-testkey0001"), "ключ2 обновлён: {after2}");
        let (ok3, msg3) = write("opencode", Some("local"), &p);
        assert!(ok3 && msg3.contains("не перезаписан"), "skip после записи не сработал: {msg3}");

        // 3c. write_json атомарен: временных .tmp файлов в каталоге не осталось
        let leftovers: Vec<String> = std::fs::read_dir(oc.parent().unwrap())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "остались временные файлы: {leftovers:?}");

        // 4. remote без папки basalt-clients — ноль, папка не создаётся
        let _ = paths::write_json(&p.settings, &serde_json::json!({"client_auto": true, "client-target": "remote"}));
        assert_eq!(auto_refresh(&p), 0);
        for name in ["Downloads", "Загрузки"] {
            assert!(!tmp.join(name).join("basalt-clients").exists(), "{name}/basalt-clients не создан");
        }
        drop(env);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
