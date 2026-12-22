//! `basalt serve` — сервер Basalt в foreground (зеркало `strata serve`):
//! конфиг собирается тем же `config::launch_config`, что и у панели, лончер —
//! тот же `server::launcher` (run.sh/run.bat с --api-key-file), вывод идёт в
//! это окно. Ctrl+C гасит сервер; с закрытием терминала сервер заканчивается.
//!
//! Фоновый запуск, который переживает терминал, — `basalt launch --no-tui`.

use crate::{args, env::Env, i18n::tr, out, plan};
use basalt_manager_panel::{config, fork, paths, proc, server, settings};
use serde_json::json;
use std::process::{Command, Stdio};
use std::time::Duration;

const VALUE_FLAGS: &[&str] = &[
    "file", "model", "context", "kv", "vision", "vram", "port", "output", "data-dir",
];
const KNOWN: &[&str] = &["plan", "help", "h"];

pub fn help(lang: &str) -> String {
    let t = |ru: &str, en: &str| -> String { tr(lang, ru, en).to_string() };
    format!(
        "usage: basalt serve [--file MODEL] [--context SIZE] [--kv FORMAT] [--vision on|off]\n\
         \x20            [--vram full|reserve] [--port N] [--data-dir DIR] [--plan] [--output human|json]\n\
         \n\
         {f}  {file}\n\
         {f}  {ctx}\n\
         {f}  {kv}\n\
         {f}  {vis}\n\
         {f}  {vram}\n\
         {f}  {port}\n\
         {f}  {plan}\n\
         {f}  {out}\n",
        f = " ",
        file = t("--file MODEL       файл .basalt из папки моделей (--model — то же имя)",
                 "--file MODEL       .basalt file from the models folder (--model is the same name)"),
        ctx = t("--context SIZE     32k…1m или число токенов (по умолчанию — у модели)",
                "--context SIZE     32k…1m or a token count (default: the model's)"),
        kv = t("--kv FORMAT        fp16, f32, int8, fp8, nvfp4, k8v4, k8v5 (по умолчанию nvfp4)",
               "--kv FORMAT        fp16, f32, int8, fp8, nvfp4, k8v4, k8v5 (default nvfp4)"),
        vis = t("--vision on|off    понимание изображений (по умолчанию — как у модели)",
                "--vision on|off    picture understanding (default: the model's own)"),
        vram = t("--vram full|reserve  headroom: полная производительность или резерв другим (по умолчанию full)",
                 "--vram full|reserve  headroom: full performance or leave room for others (default full)"),
        port = t("--port N           порт сервера (по умолчанию из настроек, 8080)",
                 "--port N           server port (default: from settings, 8080)"),
        plan = t("--plan             показать план запуска и ничего не менять",
                 "--plan             show the launch plan and change nothing"),
        out = t("--output FORMAT    human (по умолчанию) или json",
                "--output FORMAT    human (default) or json"),
    )
}

pub fn run(env: &Env, argv: &[String]) -> i32 {
    let a = args::Args::parse(argv, VALUE_FLAGS);
    if a.has("help") || a.has("h") {
        print!("{}", help(&env.lang));
        return 0;
    }
    let mut known: Vec<&str> = VALUE_FLAGS.to_vec();
    known.extend_from_slice(KNOWN);
    let unknown = a.unknown_flags(&known);
    if !unknown.is_empty() {
        out::err(&format!(
            "basalt serve: неизвестный флаг {} — см. `basalt serve --help`",
            unknown.join(", ")
        ));
        return 2;
    }
    let output = a.value("output").unwrap_or("human");
    if output != "human" && output != "json" {
        out::err("basalt serve: --output: ожидается human или json");
        return 2;
    }

    // --- модель: файл из папки моделей (serve запускает только установленное)
    let file = match a.value("file").or_else(|| a.value("model")) {
        Some(f) => f.to_string(),
        None => {
            out::err("basalt serve: укажите --file MODEL (имя .basalt из папки моделей)");
            return 2;
        }
    };
    let mut p = env.p.clone();
    if let Some(d) = a.value("data-dir") {
        p.models = expand_models_dir(d);
    }
    if !p.models.join(&file).is_file() {
        out::err(&format!(
            "модель {file} не найдена в папке моделей {} — `basalt models list --installed` покажет установленные, `basalt download {file}` скачает из каталога",
            p.models.display()
        ));
        return 1;
    }

    // --- параметры запуска
    let ctx = match a.value("context") {
        Some(s) => match plan::parse_context(s) {
            Ok(v) => Some(v),
            Err(e) => {
                out::err(&e);
                return 2;
            }
        },
        None => None,
    };
    let kv = a.value("kv");
    if let Some(k) = kv {
        if let Err(e) = plan::check_kv(k) {
            out::err(&e);
            return 2;
        }
    }
    let vision = match a.value("vision") {
        Some(s) => match plan::parse_vision(s) {
            Ok(v) => Some(v),
            Err(e) => {
                out::err(&e);
                return 2;
            }
        },
        None => None,
    };
    let hr = match plan::headroom(a.value("vram").unwrap_or("full")) {
        Ok(h) => h,
        Err(e) => {
            out::err(&e);
            return 2;
        }
    };

    // --- порт: сохранить в настройки до launch_config (синхронизирует конфиг)
    let mut st = env.st.clone();
    if let Some(port) = a.value("port") {
        match port.trim().parse::<i64>() {
            Ok(n) if (1024..=65535).contains(&n) => {
                settings::save(&p.settings, &[("net_port", json!(n))]);
                st = settings::load(&p.settings);
            }
            _ => {
                out::err(&format!("--port: «{port}» — ожидается число 1024–65535"));
                return 2;
            }
        }
    }

    let body = plan::launch_body(&file, ctx, kv, vision, &hr, None);
    let net = settings::net_settings(&st, &env.p.key);
    let url = format!("http://127.0.0.1:{}", net.port);

    // --- форк под карту — как у панели
    let (gate_ok, gate_msg) = fork::fork_gate(&p, &env.st, "start", "запуск");

    // --- план: ничего не менять — показывается даже при работающем сервере
    if a.has("plan") {
        let size = std::fs::metadata(p.models.join(&file)).map(|m| m.len()).unwrap_or(0);
        let server_running = proc::pidfile_pid(&p.pidfile).is_some()
            || proc::health_ok(&url, Duration::from_secs(1), "");
        let v = json!({
            "file": file,
            "bytes": size,
            "human": out::human_bytes(size),
            "context": ctx,
            "kv": kv.unwrap_or("nvfp4"),
            "vision": vision,
            "vram_reserve_mib": hr.vram_reserve_mib,
            "ram_reserve_mib": hr.ram_reserve_mib,
            "pool_workers": hr.pool_workers,
            "url": url,
            "key": !net.key.is_empty(),
            "mode": net.mode,
            "fork_ok": gate_ok,
            "foreground": true,
            "server_running": server_running,
        });
        if output == "json" {
            out::json(&v);
        } else {
            out::msg(&format!(
                "{}: {file} ({})",
                tr(&env.lang, "План запуска", "Launch plan"),
                out::human_bytes(size)
            ));
            let ctx_s = match ctx {
                Some(c) => format!(", контекст {}", basalt_manager_panel::config::fmt_ctx(c)),
                None => String::new(),
            };
            let vis_s = match vision {
                Some(true) => tr(&env.lang, "видение вкл", "vision on"),
                Some(false) => tr(&env.lang, "видение выкл", "vision off"),
                None => tr(&env.lang, "видение — как у модели", "vision — the model's own"),
            };
            out::msg(&format!(
                "{}: {file}, kv {}{ctx_s}, {vis_s}, {} {} MiB, {} {} MiB, {} {}",
                tr(&env.lang, "параметры", "settings"),
                kv.unwrap_or("nvfp4"),
                tr(&env.lang, "резерв VRAM", "VRAM reserve"),
                hr.vram_reserve_mib,
                tr(&env.lang, "резерв ОЗУ", "RAM reserve"),
                hr.ram_reserve_mib,
                tr(&env.lang, "потоков", "threads"),
                hr.pool_workers,
            ));
            out::msg(&format!(
                "{}: {url} ({}), {}",
                tr(&env.lang, "адрес", "address"),
                if net.mode == "lan" {
                    tr(&env.lang, "домашняя сеть", "home network")
                } else {
                    tr(&env.lang, "локально", "local")
                },
                if net.key.is_empty() {
                    tr(&env.lang, "ключ выключен", "key off")
                } else {
                    tr(&env.lang, "ключ включён", "key on")
                }
            ));
            out::msg(tr(&env.lang,
                "Сервер работает в этом окне; Ctrl+C останавливает его.",
                "The server runs in this window; Ctrl+C stops it."));
            if server_running {
                out::msg(tr(&env.lang,
                    "Сервер уже работает — этот запуск потребует его остановки.",
                    "The server is already running — this launch will need it stopped."));
            }
        }
        return 0;
    }

    // --- проверки: сервер не должен уже работать; форк под карту — как у панели
    if proc::pidfile_pid(&p.pidfile).is_some()
        || proc::health_ok(&url, Duration::from_secs(1), "")
    {
        out::err(&format!(
            "сервер уже работает на {url} — остановите его (`basalt launch --stop`) или укажите другой --port"
        ));
        return 1;
    }
    if !gate_ok {
        out::err(&gate_msg.unwrap_or_else(|| "видеокарта не определена".into()));
        return 1;
    }

    // --- сохранить конфиг запуска (тот же путь, что у карточки «Запуск» панели)
    let (ok, msg) = config::launch_config(&env.app, &p, &body);
    if !ok {
        out::err(&msg);
        return 1;
    }

    // --- foreground: та же команда, что у фонового старта, но с выводом в окно
    let net2 = settings::net_settings(&st, &env.p.key);
    let Some(cmd) = server::launcher(&p, &net2) else {
        out::err(&format!(
            "движок не установлен: нет run.bat/run.sh и {} — проверьте установку (`basalt doctor`)",
            p.bin.join(if cfg!(windows) { "basalt.exe" } else { "basalt" }).display()
        ));
        return 1;
    };
    let home = p.engine.join(".home");
    let _ = std::fs::create_dir_all(&home);
    let mut c = Command::new(&cmd[0]);
    c.args(&cmd[1..])
        .current_dir(&p.engine)
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .env("HOME", &home)
        .env("PYTHONUNBUFFERED", "1");
    #[cfg(windows)]
    c.env("USERPROFILE", &home);
    #[cfg(unix)]
    {
        // прямой запуск бинарника: каталог cuBLAS в LD_LIBRARY_PATH (как server.rs)
        let basalt_bin = p.bin.join("basalt").to_string_lossy().into_owned();
        if cmd[0] == basalt_bin {
            if let Some(d) = server::cublas_ld_path(&p.engine) {
                let existing = std::env::var("LD_LIBRARY_PATH").unwrap_or_default();
                let value = if existing.is_empty() {
                    d.to_string_lossy().into_owned()
                } else {
                    format!("{}:{existing}", d.to_string_lossy())
                };
                c.env("LD_LIBRARY_PATH", value);
            }
        }
    }
    // foreground: общую группу процессов НЕ меняем — Ctrl+C из этого терминала
    // доходит до сервера и он гасит себя сам.
    match c.status() {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            out::err(&format!("не удалось запустить сервер: {e}"));
            1
        }
    }
}

/// `~` в пути моделей (expand_models_dir): как paths::expanduser, но он
/// crate-приватный — повторяем две строки.
fn expand_models_dir(raw: &str) -> std::path::PathBuf {
    let p = raw.trim();
    if let Some(rest) = p.strip_prefix("~/") {
        paths::home().join(rest)
    } else if p == "~" {
        paths::home()
    } else {
        std::path::PathBuf::from(p)
    }
}