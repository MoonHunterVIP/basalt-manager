//! `basalt doctor` — проверка готовности этого ПК к Basalt (read-only, как
//! `strata doctor`): система, видеокарта и форк движка под неё, диск, модели,
//! сервер, панель. Ничего не меняет и ничего не устанавливает.

use crate::{args, env::Env, i18n::tr, out};
use basalt_manager_panel::{fork, hw, models, proc, server, versions};
use serde_json::{json, Value};

const VALUE_FLAGS: &[&str] = &["output"];

pub fn help(lang: &str) -> String {
    let t = |ru: &str, en: &str| -> String { tr(lang, ru, en).to_string() };
    format!(
        "usage: basalt doctor [--output human|json]\n\
         \n\
         {}\n\
         {}\n",
        t("Read-only проверка: ОС, ЦП, ОЗУ, видеокарта и форк движка под неё,\n\
           диск, установленные модели, сервер и панель. Ничего не меняет.",
          "Read-only check: OS, CPU, RAM, the card and the engine fork for it,\n\
           disk, installed models, server and panel. Changes nothing."),
        t("  --output FORMAT    human (по умолчанию) или json",
          "  --output FORMAT    human (default) or json"),
    )
}

pub fn run(env: &Env, argv: &[String]) -> i32 {
    let a = args::Args::parse(argv, VALUE_FLAGS);
    if a.has("help") || a.has("h") {
        print!("{}", help(&env.lang));
        return 0;
    }
    let unknown = a.unknown_flags(VALUE_FLAGS);
    if !unknown.is_empty() {
        out::err(&format!(
            "basalt doctor: неизвестный флаг {} — см. `basalt doctor --help`",
            unknown.join(", ")
        ));
        return 2;
    }
    let output = a.value("output").unwrap_or("human");
    if output != "human" && output != "json" {
        out::err("basalt doctor: --output: ожидается human или json");
        return 2;
    }

    let lang = env.lang.clone();
    let os = hw::os_info();
    let (ram_total, ram_free) = hw::read_meminfo();
    let gpu = hw::gpu_info();
    let cpu = hw::cpu_model();
    let cpus = hw::cpu_count();
    let disk = hw::disk_free(&env.p.models);
    let gf = fork::gpu_fork(&env.p, &env.st, false);
    let fork_ok = gf.get("can_start").and_then(|v| v.as_bool()).unwrap_or(false);
    // sidecar-тег installed-version.json мог не переехать при смене раскладки
    // (1.2): если дерево движка на месте — берём версию из docs/changelog,
    // иначе doctor противоречит сам себе («не установлен» + «готов к запуску»)
    let installed_tag = versions::installed_tag(&env.p)
        .or_else(|| fork::engine_installed(&env.p).then(|| fork::installed_version(&env.p)).flatten());
    let launcher = server::basalt_url(&env.p);
    let net = env.net();
    let url = format!("http://127.0.0.1:{}", net.port);
    let running = proc::health_ok(&url, std::time::Duration::from_secs(1), "");
    let model = models::running_model_file(&env.p);
    let n_models = std::fs::read_dir(&env.p.models)
        .map(|rd| rd.flatten().filter(|e| e.path().extension().map(|x| x == "basalt").unwrap_or(false)).count())
        .unwrap_or(0);

    let v = json!({
        "os": os,
        "cpu": {"model": cpu, "cores": cpus},
        "ram": {"total": ram_total, "free": ram_free, "human_total": out::human_bytes(ram_total)},
        "gpu": gpu.to_json(),
        "fork": {
            "ok": fork_ok,
            "state": gf.get("state").cloned().unwrap_or(Value::Null),
            "fork": gf.get("fork").cloned().unwrap_or(Value::Null),
            "fork_name": gf.get("fork_name").cloned().unwrap_or(Value::Null),
            "cc": gf.get("cc").cloned().unwrap_or(Value::Null),
            "gpu": gf.get("gpu").cloned().unwrap_or(Value::Null),
            "installed": gf.get("installed").cloned().unwrap_or(Value::Null),
            // «message» — заполненный текст: в снимке панели лежит шаблон
            // («Видеокарта {gpu} …»), а терминалу нужна готовая фраза
            "message": fork::message_text(&gf),
        },
        "engine": {
            "installed": installed_tag.is_some(),
            "tag": installed_tag,
            "url": launcher,
        },
        "disk": {"models_dir": env.p.models.display().to_string(), "free": disk},
        "models": {"count": n_models},
        "server": {
            "running": running,
            "url": url,
            "mode": net.mode,
            "key": !net.key.is_empty(),
            "model": model,
        },
    });

    if output == "json" {
        out::json(&v);
        return if fork_ok { 0 } else { 1 };
    }

    // человекочитаемо — разделами, как в панели
    out::msg(&format!(
        "{}: {} · {} {} ядер · {} {}",
        tr(&lang, "Система", "System"),
        os.get("os").and_then(|x| x.as_str()).unwrap_or("—"),
        cpu,
        cpus,
        tr(&lang, "ОЗУ", "RAM"),
        out::human_bytes(ram_total),
    ));
    let gpu_s = match (&gpu.name, gpu.mem_total) {
        (Some(n), Some(t)) => format!("{n} · {}", out::human_bytes(t)),
        (Some(n), None) => n.clone(),
        _ => tr(&lang, "не определена (nvidia-smi не отвечает)", "not detected (nvidia-smi not answering)").to_string(),
    };
    out::msg(&format!("{}: {gpu_s}", tr(&lang, "Видеокарта", "GPU")));
    let fork_name = gf.get("fork_name").and_then(|x| x.as_str()).unwrap_or("—");
    let cc = gf.get("cc").and_then(|x| x.as_str()).unwrap_or("—");
    out::msg(&format!(
        "{}: {fork_name} (CC {cc}) — {}",
        tr(&lang, "Форк движка", "Engine fork"),
        if fork_ok {
            tr(&lang, "подходит этой видеокарте", "fits this card").to_string()
        } else {
            let t = fork::message_text(&gf);
            if t.is_empty() {
                if lang == "ru" { "не подходит — см. панель".to_string() }
                else { "does not fit — see the panel".to_string() }
            } else {
                t
            }
        }
    ));
    out::msg(&format!(
        "{}: {} · {} · {}: {}",
        tr(&lang, "Движок", "Engine"),
        match &installed_tag {
            Some(t) => format!("{} ({t})", tr(&lang, "установлен", "installed")),
            None => tr(&lang, "не установлен — запустите панель или basalt launch", "not installed — run the panel or basalt launch").to_string(),
        },
        env.p.engine.display(),
        tr(&lang, "свободно", "free"),
        match disk {
            Some(d) => out::human_bytes(d),
            None => "—".into(),
        }
    ));
    out::msg(&format!(
        "{}: {} шт. в {}",
        tr(&lang, "Модели", "Models"),
        n_models,
        env.p.models.display()
    ));
    out::msg(&format!(
        "{}: {} · {} · {}: {}",
        tr(&lang, "Сервер", "Server"),
        if running { tr(&lang, "работает", "running") } else { tr(&lang, "не запущен", "not running") },
        url,
        tr(&lang, "модель", "model"),
        model.as_deref().unwrap_or("—")
    ));
    if !fork_ok {
        out::msg(tr(&lang,
            "Итог: запуск заблокирован — форк движка не совпадает с видеокартой.",
            "Verdict: launch is blocked — the engine fork does not match the card."));
        return 1;
    }
    out::msg(tr(&lang,
        "Итог: всё готово к запуску — `basalt launch`.",
        "Verdict: ready to launch — `basalt launch`."));
    0
}