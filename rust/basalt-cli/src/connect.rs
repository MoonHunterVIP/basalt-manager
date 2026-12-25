//! `basalt connect` — подключение приложений клиентов к серверу Basalt
//! (зеркало `strata connect`): список приложений, запись конфиги, проверка
//! запросом. Конфиги пишут те же функции clients.rs, что и карточка «Конфиги
//! клиентов» панели: в конфиг приложения — блок Basalt со всеми скачанными
//! моделями, чужие настройки не трогаются.
//!
//!   basalt connect                      список приложений и их состояние
//!   basalt connect APP --write          записать конфиг (спросит; --yes — без вопроса)
//!   basalt connect APP --check          проверить: один запрос к серверу
//!   basalt connect APP --show-key       напечатать API-ключ

use crate::{args, env::Env, i18n::tr, out};
use basalt_manager_panel::{clients, proc, settings};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

const VALUE_FLAGS: &[&str] = &["target", "url", "output"];

pub fn help(lang: &str) -> String {
    let t = |ru: &str, en: &str| -> String { tr(lang, ru, en).to_string() };
    format!(
        "usage: basalt connect [APP] [--write] [--check] [--yes] [--show-key]\n\
         \x20            [--target local|remote] [--url URL] [--output human|json]\n\
         \n\
         {f}{list}\n\
         {f}{write}\n\
         {f}{check}\n\
         {f}{key}\n\
         {f}{target}\n\
         \n\
         {apps}",
        f = "  ",
        list = t("без APP          список приложений: где конфиг и записан ли блок Basalt",
                 "without APP      list apps: where the config is and whether Basalt is written"),
        write = t("--write          записать конфиг приложения (перед записью спрашивает;\n\
         \x20                              всё заменённое резервируется; --yes — без вопроса)",
                  "--write          write the app config (asks first; replaced content is\n\
         \x20                              backed up; --yes skips the question)"),
        check = t("--check          проверить сервер: один запрос как это приложение\n\
         \x20                              (адрес и модель — из запущенного сервера)",
                  "--check          check the server: one request the way this app sends it\n\
         \x20                              (address and model from the running server)"),
        key = t("--show-key         напечатать API-ключ (иначе ключ маскируется)",
                "--show-key         print the API key (otherwise it is masked)"),
        target = t("--target local|remote   local — конфиги этого ПК; remote — готовая папка\n\
         \x20                              ~/Загрузки/basalt-clients для другого ПК",
                   "--target local|remote   local — this PC's configs; remote — a ready folder\n\
         \x20                              ~/Downloads/basalt-clients for another PC"),
        apps = t("Приложения: OpenCode, Zed, Cline (VS Code), Continue, Goose, Crush, DSH,\n\
                  OpenClaw, OpenClaude, Aider — `basalt connect` напечатает все с путями.",
                 "Apps: OpenCode, Zed, Cline (VS Code), Continue, Goose, Crush, DSH,\n\
                  OpenClaw, OpenClaude, Aider — `basalt connect` prints all with paths."),
    )
}

pub fn run(env: &Env, argv: &[String]) -> i32 {
    let a = args::Args::parse(argv, VALUE_FLAGS);
    if a.has("help") || a.has("h") {
        print!("{}", help(&env.lang));
        return 0;
    }
    // опечатка в флаге не должна тихо означать «список клиентов»
    let unknown = a.unknown_flags(&["check", "write", "yes"]);
    if !unknown.is_empty() {
        out::err(&format!(
            "basalt connect: неизвестный флаг {} — см. `basalt connect --help`",
            unknown.join(", ")
        ));
        return 2;
    }
    let output = a.value("output").unwrap_or("human");
    if output != "human" && output != "json" {
        out::err("basalt connect: --output: ожидается human или json");
        return 2;
    }
    let lang = env.lang.clone();
    let rows = clients::state(&env.st);
    let app = a.first().map(str::to_lowercase);

    // без APP — список
    if app.is_none() {
        if output == "json" {
            out::json(&json!({"clients": rows, "server": server_summary(env)}));
            return 0;
        }
        let net = env.net();
        out::msg(&format!(
            "{}: {} · {}: {}",
            tr(&lang, "Сервер", "Server"),
            env.url(),
            tr(&lang, "ключ", "key"),
            if net.key.is_empty() {
                tr(&lang, "выключен", "off")
            } else {
                tr(&lang, "включён", "on")
            }
        ));
        let table: Vec<Vec<String>> = rows
            .iter()
            .map(|r| {
                vec![
                    r.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    r.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    r.get("where").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    if r.get("written").and_then(|v| v.as_bool()) == Some(true) {
                        tr(&lang, "записан", "written").to_string()
                    } else {
                        tr(&lang, "нет", "no").to_string()
                    },
                ]
            })
            .collect();
        out::msg(&out::table(&["приложение", "имя", "конфиг", "блок Basalt"], &table));
        out::msg(tr(&lang,
            "записать: basalt connect APP --write · проверить: basalt connect APP --check",
            "write: basalt connect APP --write · check: basalt connect APP --check"));
        return 0;
    }
    let app = app.unwrap();
    let row = rows.iter().find(|r| r.get("id").and_then(|v| v.as_str()) == Some(app.as_str()));
    if row.is_none() {
        out::err(&format!(
            "приложение «{app}» не известно — `basalt connect` напечатает список"
        ));
        return 2;
    }

    // --show-key
    if a.has("show-key") {
        let net = env.net();
        if net.key.is_empty() {
            out::msg(tr(&lang, "API-ключ выключен", "API key is off"));
        } else {
            out::msg(&format!("API-ключ: {}", net.key));
        }
    }

    // --check: один запрос к серверу (как шлёт приложение — промпт)
    if a.has("check") {
        let url = a
            .value("url")
            .map(str::to_string)
            .unwrap_or_else(|| env.url());
        return check(env, &app, &url, output);
    }

    // --write: запись конфига
    if a.has("write") {
        let target = a.value("target");
        if !a.has("yes")
            && !out::confirm(&format!(
                "записать конфиг Basalt в {app}? (существующее содержимое резервируется)"
            ))
        {
            out::msg("отменено");
            return 1;
        }
        let (ok, msg) = clients::write(&app, target, &env.p);
        if output == "json" {
            out::json(&json!({"ok": ok, "app": app, "message": msg}));
        } else if ok {
            out::msg(&msg);
        } else {
            out::err(&msg);
        }
        return if ok { 0 } else { 1 };
    }

    // без действия — состояние приложения
    if output == "json" {
        out::json(row.unwrap());
        return 0;
    }
    let r = row.unwrap();
    out::msg(&format!(
        "{}: {} · {}: {} · блок Basalt: {}",
        tr(&lang, "приложение", "app"),
        r.get("name").and_then(|v| v.as_str()).unwrap_or(""),
        tr(&lang, "конфиг", "config"),
        r.get("where").and_then(|v| v.as_str()).unwrap_or(""),
        if r.get("written").and_then(|v| v.as_bool()) == Some(true) {
            tr(&lang, "записан", "written")
        } else {
            tr(&lang, "нет", "no")
        }
    ));
    out::msg(tr(&lang,
        "--write запишет конфиг, --check проверит сервер запросом",
        "--write writes the config, --check checks the server with one request"));
    0
}

/// Проверка: два запроса, как это приложение. 1) обычный промпт («ping»,
/// максимум 16 токенов); 2) запрос с tools — агентные клиенты (OpenCode,
/// Zed и другие) шлют определения инструментов в каждом запросе, и сервер
/// обязан их принимать: отказ на tools ломает агентную работу, хотя «ping»
/// при этом проходит нормально.
fn check(env: &Env, app: &str, url: &str, output: &str) -> i32 {
    let lang = env.lang.clone();
    let net = settings::net_settings(&env.st, &env.p.key);
    // адрес из настроек, если --url не задан; ключ — из файла ключа для локального
    let remote_key = std::env::var("BASALT_API_KEY").ok();
    let bearer: Option<&str> = if url.contains("127.0.0.1") || url.contains("localhost") {
        if net.key.is_empty() {
            None
        } else {
            Some(net.key.as_str())
        }
    } else {
        remote_key.as_deref()
    };
    // модель — alias из конфига сервера (первая запись), как его видят клиенты
    let cfg = basalt_manager_panel::paths::read_json(&env.p.config);
    let alias = cfg
        .get("models")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .and_then(|m| m.get("alias"))
        .and_then(|v| v.as_str())
        .unwrap_or("basalt")
        .to_string();
    let post = |body: &Value| -> Option<String> {
        proc::http_post_json_auth(
            &format!("{url}/v1/chat/completions"),
            &body.to_string(),
            bearer,
            Duration::from_secs(60),
        )
    };

    // 1) ping — сервер жив и отвечает
    let body = json!({
        "model": alias,
        "messages": [{"role": "user", "content": "ping"}],
        "max_tokens": 16,
        "stream": false,
    });
    let t0 = Instant::now();
    let resp = post(&body);
    let secs = t0.elapsed().as_secs_f64();
    let ping_detail = match resp {
        None => {
            if output == "json" {
                out::json(&json!({"app": app, "ok": false, "detail": "сервер не ответил", "seconds": round1(secs)}));
            } else {
                out::err(&format!(
                    "{}: сервер не ответил на {url} — запущен ли он и верный ли ключ? (`basalt status`)",
                    tr(&lang, "проверка", "check")
                ));
            }
            return 1;
        }
        Some(text) => {
            let v: Value = serde_json::from_str(&text).unwrap_or_else(|_| json!({}));
            let ok = v.get("choices").and_then(|c| c.as_array()).map(|a| !a.is_empty()).unwrap_or(false);
            if !ok {
                let detail = v
                    .get("error")
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| format!("неожиданный ответ: {}", text.chars().take(60).collect::<String>()));
                if output == "json" {
                    out::json(&json!({"app": app, "ok": false, "detail": detail, "seconds": round1(secs)}));
                } else {
                    out::err(&format!("{}: {app} — {detail}", tr(&lang, "проверка", "check")));
                }
                return 1;
            }
            v.get("choices")
                .and_then(|c| c.as_array())
                .and_then(|a| a.first())
                .and_then(|c| c.get("message"))
                .and_then(|m| m.get("content"))
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .chars()
                .take(60)
                .collect::<String>()
        }
    };

    // 2) tools — просим простой вызов инструмента: сервер обязан принять
    // определение (вызов делает модель, это не обязательно)
    let tools_body = json!({
        "model": alias,
        "messages": [{"role": "user", "content": "Call the get_time tool now."}],
        "tools": [{
            "type": "function",
            "function": {
                "name": "get_time",
                "description": "Returns the current time",
                "parameters": {"type": "object", "properties": {}, "required": []}
            }
        }],
        "max_tokens": 128,
        "stream": false,
    });
    let t1 = Instant::now();
    let resp2 = post(&tools_body);
    let secs2 = t1.elapsed().as_secs_f64();
    let (tools_ok, tool_called, tools_detail) = match resp2 {
        None => (false, false, "сервер не ответил на запрос с tools".to_string()),
        Some(text) => {
            let v2: Value = serde_json::from_str(&text).unwrap_or_else(|_| json!({}));
            match v2.get("choices").and_then(|c| c.as_array()) {
                Some(a) if !a.is_empty() => {
                    let called = a
                        .first()
                        .and_then(|c| c.get("message"))
                        .and_then(|m| m.get("tool_calls"))
                        .and_then(|t| t.as_array())
                        .map(|arr| !arr.is_empty())
                        .unwrap_or(false);
                    (true, called, String::new())
                }
                _ => {
                    let d = v2
                        .get("error")
                        .map(|e| e.to_string())
                        .unwrap_or_else(|| format!("неожиданный ответ: {}", text.chars().take(60).collect::<String>()));
                    (false, false, d)
                }
            }
        }
    };
    let total_secs = secs + secs2;
    if output == "json" {
        out::json(&json!({
            "app": app,
            "ok": tools_ok,
            "model": alias,
            "detail": ping_detail,
            "tool_call": tool_called,
            "seconds": round1(total_secs),
        }));
    } else if tools_ok {
        out::msg(&format!(
            "{}: {} — сервер ответил за {:.1} с («{}»); tools приняты ({}).",
            tr(&lang, "проверка", "check"),
            app,
            total_secs,
            ping_detail,
            if tool_called {
                tr(&lang, "tool call: да", "tool call: yes")
            } else {
                tr(&lang, "tool call: запрос принят", "tool call: request accepted")
            }
        ));
    } else {
        out::err(&format!(
            "{}: {} — промпт прошёл («{ping_detail}»), но сервер отверг tools: {tools_detail}. \
             Без tools агентные клиенты не заработают.",
            tr(&lang, "проверка", "check"),
            app
        ));
    }
    if tools_ok {
        0
    } else {
        1
    }
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn server_summary(env: &Env) -> Value {
    let net = env.net();
    json!({
        "url": env.url(),
        "mode": net.mode,
        "port": net.port,
        "key": !net.key.is_empty(),
    })
}