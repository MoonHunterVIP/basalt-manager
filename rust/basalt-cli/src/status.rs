//! `basalt status` — состояние сервера Basalt: работает ли, какая модель,
//! адрес, ключ, метрики движка (ток/с, эксперты VRAM/OЗУ).
//!
//! Зеркалит `strata status`: `--url` для чужого сервера, `--output json`
//! для агентов. Локальный сервер проверяется тем же /health, что и панель.

use crate::{args, env::Env, i18n::tr, out};
use basalt_manager_panel::{models, proc, state};
use serde_json::{json, Value};
use std::time::Duration;

const VALUE_FLAGS: &[&str] = &["url", "output"];

pub fn help(lang: &str) -> String {
    format!(
        "usage: basalt status [--url URL] [--output human|json]\n\
         \n\
         {}\n\
         {}\n",
        tr(lang,
           "  --url URL          адрес сервера (по умолчанию — адрес этого ПК из настроек)",
           "  --url URL          server address (default: this PC's address from settings)"),
        tr(lang,
           "  --output FORMAT    human (по умолчанию) или json",
           "  --output FORMAT    human (default) or json")
    )
}

pub fn run(env: &Env, argv: &[String]) -> i32 {
    let a = args::Args::parse(argv, VALUE_FLAGS);
    if a.has("help") || a.has("h") {
        print!("{}", help(&env.lang));
        return 0;
    }
    let unknown = a.unknown_flags(&["url", "output", "help", "h"]);
    if !unknown.is_empty() {
        out::err(&format!(
            "basalt status: неизвестный флаг {} — см. `basalt status --help`",
            unknown.join(", ")
        ));
        return 2;
    }
    let output = a.value("output").unwrap_or("human");
    if output != "human" && output != "json" {
        out::err(&format!("basalt status: --output: «{output}» — ожидается human или json"));
        return 2;
    }
    let url = a
        .value("url")
        .map(str::to_string)
        .unwrap_or_else(|| env.url());
    let snap = snapshot(env, &url);
    if output == "json" {
        out::json(&snap);
    } else {
        print_human(env, &snap);
    }
    // статус-команда всегда успешна: «не запущен» — ответ, а не ошибка
    // (скрипты читают поле running из json)
    0
}

/// Снимок состояния: по умолчанию — локальный сервер из настроек, с `--url` —
/// указанный (без ключа: ключ локального сервера чужому адресу не отдаём).
fn snapshot(env: &Env, url: &str) -> Value {
    let net = env.net();
    let local = url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost");
    // ключ: локальный — из файла ключа; удалённый — BASALT_API_KEY (как у strata)
    let remote_key = std::env::var("BASALT_API_KEY").ok();
    let bearer: Option<&str> = if local {
        if net.key.is_empty() {
            None
        } else {
            Some(net.key.as_str())
        }
    } else {
        remote_key.as_deref()
    };
    let alive = proc::health_ok(url, Duration::from_secs(2), bearer.unwrap_or(""));
    let mut v = json!({
        "running": alive,
        "url": url,
        "mode": net.mode,
        "port": net.port,
        "key": !net.key.is_empty(),
    });
    if !local {
        return v;
    }
    // локальный: PID (свой или усыновлённый), модель, метрики
    let managed = proc::server_pid(&env.p);
    let pid = managed.or_else(|| proc::adopted_server_pids(&env.p).first().copied());
    if let Some(pid) = pid {
        v["pid"] = json!(pid);
        v["managed"] = json!(managed.is_some());
    }
    if let Some(m) = models::running_model_file(&env.p) {
        v["model"] = json!(m);
    }
    if alive {
        v["metrics"] = state::engine_stats(&env.p, &env.st);
    }
    v
}

fn print_human(env: &Env, s: &Value) {
    let lang = env.lang.as_str();
    let running = s.get("running").and_then(|v| v.as_bool()).unwrap_or(false);
    if !running {
        out::msg(tr(lang,
            "Сервер Basalt не запущен — `basalt launch` запустит его, `basalt serve` — в этом окне.",
            "Basalt server is not running — `basalt launch` starts it, `basalt serve` runs it in this window."));
        return;
    }
    let url = s.get("url").and_then(|v| v.as_str()).unwrap_or("");
    let mode = s.get("mode").and_then(|v| v.as_str()).unwrap_or("local");
    let key = s.get("key").and_then(|v| v.as_bool()).unwrap_or(false);
    let access = if mode == "lan" {
        tr(lang, "домашняя сеть", "home network")
    } else {
        tr(lang, "только этот ПК", "this PC only")
    };
    let key_s = if key {
        tr(lang, "ключ включён", "key on")
    } else {
        tr(lang, "ключ выключен", "key off")
    };
    out::msg(&format!(
        "{}  {}  {}",
        tr(lang, "Сервер: работает", "Server: running"),
        url,
        format!("{access}, {key_s}")
    ));
    if let Some(pid) = s.get("pid").and_then(|v| v.as_i64()) {
        let owned = s.get("managed").and_then(|v| v.as_bool()).unwrap_or(false);
        out::msg(&format!(
            "{}: {pid} {}",
            tr(lang, "Процесс", "Process"),
            if owned {
                tr(lang, "(запущен менеджером или этим терминалом)", "(started by the manager or this terminal)")
            } else {
                tr(lang, "(внешний — терминал или run.sh)", "(external — a terminal or run.sh)")
            }
        ));
    }
    if let Some(m) = s.get("model").and_then(|v| v.as_str()) {
        out::msg(&format!("{}: {m}", tr(lang, "Модель", "Model")));
    }
    if let Some(met) = s.get("metrics") {
        if met.get("ok").and_then(|v| v.as_bool()) == Some(true) {
            let g = |k: &str| met.get(k).cloned().unwrap_or(Value::Null);
            let mut parts = Vec::new();
            if let Some(t) = g("tok_s").as_f64() {
                parts.push(format!("{}: {t:.0} {}", tr(lang, "генерация", "generation"), tr(lang, "ток/с", "tok/s")));
            }
            if let Some(t) = g("prefill_tok_s").as_f64() {
                parts.push(format!(
                    "{}: {t:.0} {}",
                    tr(lang, "чтение промпта", "prompt read"),
                    tr(lang, "ток/с", "tok/s")
                ));
            }
            if let Some(r) = g("requests").as_i64() {
                parts.push(format!("{}: {r}", tr(lang, "запросов", "requests")));
            }
            let experts = (g("expert_cache_gib").as_f64().unwrap_or(0.0), g("ram_experts_gib").as_f64().unwrap_or(0.0));
            if !parts.is_empty() {
                out::msg(&format!("{} — {}", tr(lang, "Движок", "Engine"), parts.join(" · ")));
            }
            out::msg(&format!(
                "{}: {:.1} ГБ VRAM + {:.1} ГБ ОЗУ {}",
                tr(lang, "Эксперты", "Experts"),
                experts.0,
                experts.1,
                tr(lang, "в памяти", "in memory")
            ));
        }
    }
}