//! `basalt update` — проверка обновлений движка Basalt и самого менеджера
//! (те же проверки, что карточки «Обновления» панели: GitHub-релизы форка
//! под видеокарту и релизы менеджера). v1: проверка и подсказка; полная
//! замена движка и менеджера — в панели (там же откат версий).

use crate::{args, env::Env, i18n::tr, out};
use basalt_manager_panel::{fork, manager, state, update, versions};
use serde_json::json;

const VALUE_FLAGS: &[&str] = &["output"];

pub fn help(lang: &str) -> String {
    let t = |ru: &str, en: &str| -> String { tr(lang, ru, en).to_string() };
    format!(
        "usage: basalt update [--check] [--output human|json]\n\
         \n\
         {}\n\
         {}\n",
        t("Проверяет релизы движка (форк под вашу видеокарту) и менеджера на\n\
           GitHub. Замена — в панели «Настройки → Обновления» (там же откат).",
          "Checks the engine (the fork for your card) and manager releases on GitHub.\n\
           Applying — in the panel's Settings → Updates (rollbacks live there too)."),
        t("  --check             проверить сейчас (по умолчанию; кэш 6 часов)",
          "  --check             check now (default; 6-hour cache)"),
    )
}

pub fn run(env: &Env, argv: &[String]) -> i32 {
    let a = args::Args::parse(argv, VALUE_FLAGS);
    if a.has("help") || a.has("h") {
        print!("{}", help(&env.lang));
        return 0;
    }
    let unknown = a.unknown_flags(&["check"]);
    if !unknown.is_empty() {
        out::err(&format!(
            "basalt update: неизвестный флаг {} — см. `basalt update --help`",
            unknown.join(", ")
        ));
        return 2;
    }
    let output = a.value("output").unwrap_or("human");
    if output != "human" && output != "json" {
        out::err("basalt update: --output: ожидается human или json");
        return 2;
    }
    let lang = env.lang.clone();

    // --check: синхронно обновить кэши проверок (сеть), иначе — кэш 6 часов
    if a.has("check") {
        let _ = update::gh_check(&env.app, true);
        let _ = manager::check(&env.app, true);
    }
    let eng = update::update_state(&env.app, &fork_json(env), &env.st);
    let mgr = manager::update_state(&env.app, &env.st);
    // тот же фолбэк, что в doctor: sidecar-тег мог потеряться, дерево движка — нет
    let installed = versions::installed_tag(&env.p)
        .or_else(|| fork::engine_installed(&env.p).then(|| fork::installed_version(&env.p)).flatten());

    let v = json!({
        "manager_version": state::MANAGER_VERSION,
        "engine_installed": installed,
        "engine": eng,
        "manager_update": mgr,
    });
    if output == "json" {
        out::json(&v);
        return 0;
    }
    out::msg(&format!(
        "{}: {} · {}: {}",
        tr(&lang, "Менеджер", "Manager"),
        state::MANAGER_VERSION,
        tr(&lang, "движок", "engine"),
        installed.as_deref().unwrap_or("—")
    ));
    // ошибка сети/GitHub в eng — не врать «актуален»: печатаем ошибку, код 1
    let eng_err = eng.get("error").and_then(|x| x.as_str()).filter(|s| !s.is_empty());
    let eng_avail = eng.get("available").and_then(|x| x.as_bool()).unwrap_or(false);
    let eng_latest = eng.get("latest").and_then(|x| x.as_str()).unwrap_or("—");
    let mut code = 0;
    match eng_err {
        Some(e) => {
            out::msg(&format!(
                "{}: {} — {}",
                tr(&lang, "Движок", "Engine"),
                tr(&lang, "проверка не удалась", "check failed"),
                e
            ));
            code = 1;
        }
        None => out::msg(&format!(
            "{}: {} — {}",
            tr(&lang, "Движок", "Engine"),
            eng_latest,
            if eng_avail {
                tr(&lang, "есть обновление — панель: Настройки → Движок → Обновить",
                   "update available — panel: Settings → Engine → Update")
            } else {
                tr(&lang, "актуален", "up to date")
            }
        )),
    }
    let mgr_avail = mgr.get("available").and_then(|x| x.as_bool()).unwrap_or(false);
    let mgr_latest = mgr.get("latest").and_then(|x| x.as_str()).unwrap_or("—");
    out::msg(&format!(
        "{}: {} — {}",
        tr(&lang, "Менеджер (релиз)", "Manager (release)"),
        mgr_latest,
        if mgr_avail {
            tr(&lang, "есть обновление — панель: Настройки → Обновления",
               "update available — panel: Settings → Updates")
        } else {
            tr(&lang, "актуален", "up to date")
        }
    ));
    code
}

/// Снимок форка (gpu-fork.json) для update_state — как у панели.
fn fork_json(env: &Env) -> serde_json::Value {
    basalt_manager_panel::paths::read_json(&env.p.gpu_fork)
}