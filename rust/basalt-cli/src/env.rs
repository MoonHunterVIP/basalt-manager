//! Окружение команды: пути, настройки, ядро состояния и язык вывода.
//!
//! Терминал использует те же папки и настройки, что и десктоп-панель
//! (state-каталог менеджера): движок, модели, ключ и сеть — общие. Панель и
//! терминал можно держать одновременно: сервер, запущенный одним, виден
//! другому (проверка по /health и командной строке процесса).

use basalt_manager_panel::{fork, paths, settings, state, update, versions};
use serde_json::Value;
use std::sync::Arc;

pub struct Env {
    /// Пути движка/моделей/состояния (из settings.json).
    pub p: paths::Paths,
    /// Ядро состояния (закачки, реестр сервера, кэши) — как у панели.
    pub app: Arc<state::App>,
    /// settings.json целиком.
    pub st: Value,
    /// Язык вывода терминала: "ru" или "en".
    pub lang: String,
}

impl Env {
    /// Собрать окружение. `lang_override` — из `--lang` (иначе настройка
    /// `ui_lang`; терминал v1 поддерживает ru/en, остальные языки — как en).
    pub fn load(lang_override: Option<&str>) -> Env {
        let root = paths::state_dir();
        let st = settings::load(&root.join("settings.json"));
        let p = paths::Paths::new(&st);
        p.ensure();
        let app = Arc::new(state::App::new(None));
        // самолечение тега движка (аудит 1.2): sidecar installed-version.json
        // мог потеряться при переезде раскладки 1.2, а дерево движка на месте —
        // восстанавливаем тег из docs/changelog, чтобы doctor/update/панель
        // видели одно и то же («не установлен» + «готов к запуску» — ложь)
        if fork::engine_installed(&p) && versions::installed_tag(&p).is_none() {
            if let Some(v) = fork::installed_version(&p) {
                update::remember_installed(&app, &v);
            }
        }
        let lang = lang_override
            .map(str::to_string)
            .or_else(|| st.get("ui_lang").and_then(|v| v.as_str()).map(str::to_string))
            .unwrap_or_else(|| "ru".to_string());
        let lang = if lang == "ru" { "ru" } else { "en" };
        Env { p, app, st, lang: lang.to_string() }
    }

    /// Сетевые настройки сервера (режим, порт, ключ).
    pub fn net(&self) -> settings::Net {
        settings::net_settings(&self.st, &self.p.key)
    }

    /// Адрес сервера этого ПК (127.0.0.1:порт).
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.net().port)
    }
}