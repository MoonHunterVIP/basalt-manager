//! Справочник базовых моделей: максимальный контекст и автор модели.
//!
//! Каталог (`assets/catalog-<язык>.json`) этих полей не содержит, и положить
//! их туда нельзя: они не зависят ни от языка, ни от пака. Максимальный
//! контекст — свойство архитектуры, а не кванта: у всех 19 паков Qwen4 он
//! один и тот же. Автор — тем более. Поэтому справочник живёт здесь и доступен
//! всем клиентам панели: веб-интерфейсу 2.0 и терминалу (`basalt models`).
//!
//! Поля добавляются в каждую строку каталога функцией [`enrich`]:
//!   * `ctx` — максимальный контекст архитектуры в токенах, `null`, если
//!     семейство не знакомо (pak добавлен пользователем). Интерфейс при `null`
//!     не выдумывает лимит, а показывает все шаги и помечает его как
//!     «неизвестный» — выбрать «1M» для модели, которая на 1M не способна,
//!     хуже, чем не подсказать лимит вовсе;
//!   * `author` — кто выложил пак: владелец репозитория Hugging Face (первая
//!     часть `repo`). Это разные люди: паки Qwen4 собирает не команда Qwen;
//!   * `upstream` — кто сделал саму модель («Qwen Team», «DeepSeek», …).

use serde_json::{json, Value};

/// Максимальный контекст архитектуры, токенов. Числа совпадают с тем, что
/// движок поднимает в `--max-context` для этой модели: для Qwen3.8 Flash-Next
/// это подтверждено живым `/health` (131072).
const MAX_CTX: [(&str, i64); 11] = [
    ("qwen4", 262_144),
    ("qwen38-fn", 131_072),
    ("qwen38-27b", 262_144),
    ("qwen36", 262_144),
    ("deepseek41", 1_048_576),
    ("gemma4", 131_072),
    ("hy4", 524_288),
    ("inkling2", 131_072),
    ("mistral5", 262_144),
    ("museglimmer", 131_072),
    ("ernie55", 524_288),
];

/// Автор базовой модели — организации, а не сборщика пака.
const UPSTREAM: [(&str, &str); 11] = [
    ("qwen4", "Qwen Team"),
    ("qwen38-fn", "Qwen Team"),
    ("qwen38-27b", "Qwen Team"),
    ("qwen36", "Qwen Team"),
    ("deepseek41", "DeepSeek"),
    ("gemma4", "Google DeepMind"),
    ("hy4", "Tencent Hunyuan"),
    ("inkling2", "Inkling Labs"),
    ("mistral5", "Mistral AI"),
    ("museglimmer", "Meta"),
    ("ernie55", "Baidu"),
];

/// Максимальный контекст семейства; `None` — семейство не знакомо.
pub fn max_ctx(base: &str) -> Option<i64> {
    MAX_CTX.iter().find(|(b, _)| *b == base).map(|(_, v)| *v)
}

/// Автор базовой модели; `None` — семейство не знакомо.
pub fn upstream(base: &str) -> Option<&'static str> {
    UPSTREAM.iter().find(|(b, _)| *b == base).map(|(_, a)| *a)
}

/// Владелец репозитория на Hugging Face — тот, кто выложил пак.
pub fn pack_author(repo: &str) -> Option<&str> {
    let owner = repo.split('/').next().unwrap_or("").trim();
    (!owner.is_empty()).then_some(owner)
}

/// Дополняет строку каталога полями `ctx`, `author`, `upstream`. Строку
/// передаёт как есть, ничего из своих полей не трогает.
pub fn enrich(row: &Value) -> Value {
    let base = row.get("base").and_then(|v| v.as_str()).unwrap_or("");
    let mut out = row.clone();
    if let Some(map) = out.as_object_mut() {
        map.insert("ctx".to_string(), json!(max_ctx(base)));
        map.insert(
            "author".to_string(),
            json!(row
                .get("repo")
                .and_then(|v| v.as_str())
                .and_then(pack_author)),
        );
        map.insert("upstream".to_string(), json!(upstream(base)));
    }
    out
}

/// То же для списка строк каталога.
pub fn enrich_all(rows: &[Value]) -> Vec<Value> {
    rows.iter().map(enrich).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn известные_семейства_дают_контекст() {
        assert_eq!(max_ctx("qwen38-fn"), Some(131_072));
        assert_eq!(max_ctx("deepseek41"), Some(1_048_576));
        assert_eq!(max_ctx("qwen4"), Some(262_144));
    }

    #[test]
    fn неизвестное_семейство_лимита_не_выдумывает() {
        assert_eq!(max_ctx("my-fine-tuned-model"), None);
        assert_eq!(upstream("my-fine-tuned-model"), None);
    }

    #[test]
    fn автор_пака_это_владелец_репозитория() {
        assert_eq!(pack_author("florian862-art/Qwen4-35B-A3B-STQ-Basalt"), Some("florian862-art"));
        assert_eq!(pack_author("без слэша"), Some("без слэша"));
        assert_eq!(pack_author(""), None);
    }

    #[test]
    fn справочники_покрывают_все_семейства_каталога() {
        // Каталог лежит в ассетах рядом: сверяем таблицы с его реальным
        // содержимым, чтобы новый пак в catalog-*.json не остался без лимита.
        let raw = crate::assets::catalog("ru");
        let list: Vec<Value> = serde_json::from_str(raw).expect("каталог — массив");
        let bases: std::collections::BTreeSet<&str> =
            list.iter().filter_map(|e| e.get("base").and_then(|v| v.as_str())).collect();
        for base in &bases {
            assert!(max_ctx(base).is_some(), "семейство {base} есть в каталоге, но не в MAX_CTX");
            assert!(upstream(base).is_some(), "семейство {base} есть в каталоге, но не в UPSTREAM");
        }
        assert_eq!(bases.len(), MAX_CTX.len(), "в каталоге семейств стало больше, чем в справочнике");
    }

    #[test]
    fn обогащение_строки_каталога() {
        let row = json!({"base": "qwen4", "repo": "florian862-art/Qwen4-35B-A3B-STQ-Basalt", "file": "x.basalt"});
        let after = enrich(&row);
        assert_eq!(after["ctx"], json!(262_144));
        assert_eq!(after["author"], json!("florian862-art"));
        assert_eq!(after["upstream"], json!("Qwen Team"));
        assert_eq!(after["file"], json!("x.basalt"), "свои поля не трогаем");
        // pak, добавленный пользователем: семейства нет — лимита нет
        let extra = enrich(&json!({"base": "my-model", "repo": "someone/else"}));
        assert_eq!(extra["ctx"], Value::Null);
        assert_eq!(extra["upstream"], Value::Null);
        assert_eq!(extra["author"], json!("someone"));
    }
}
