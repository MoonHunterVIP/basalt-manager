//! `basalt models` — установленные модели и каталог (зеркало `strata models`
//! с поправкой на Basalt: пак — это файл .basalt, каталог — Family-группы с
//! Hugging Face).
//!
//!   basalt models list [--installed|--catalog] [--search S] [--output json]
//!   basalt models inspect NAME [--output json]
//!   basalt models remove NAME [--yes]

use crate::{args, env::Env, i18n::tr, out};
use basalt_manager_panel::{community, config, dl, models};
use serde_json::{json, Value};

const VALUE_FLAGS: &[&str] = &["search", "output", "installed", "catalog"];

pub fn help(lang: &str) -> String {
    let t = |ru: &str, en: &str| -> String { tr(lang, ru, en).to_string() };
    format!(
        "usage: basalt models list [--installed|--catalog] [--search S] [--output human|json]\n\
         \x20     basalt models inspect NAME [--output human|json]\n\
         \x20     basalt models remove NAME [--yes]\n\
         \n\
         {f}{list}\n\
         {f}{inst}\n\
         {f}{cat}\n\
         {f}{search}\n\
         {f}{out}\n",
        f = "  ",
        list = t("list             показать модели (по умолчанию — установленные)",
                 "list             show models (default: installed)"),
        inst = t("--installed      только установленные (.basalt в папке моделей)",
                 "--installed      only installed (.basalt files in the models folder)"),
        cat = t("--catalog        каталог Hugging Face: паки, размеры, память, помещаются ли",
                "--catalog        the Hugging Face catalog: packs, sizes, memory, fit"),
        search = t("--search S       поиск по имени или описанию (каталог)",
                   "--search S       name or description search (catalog)"),
        out = t("--output FORMAT  human (по умолчанию) или json",
                "--output FORMAT  human (default) or json"),
    )
}

pub fn run(env: &Env, argv: &[String]) -> i32 {
    let a = args::Args::parse(argv, VALUE_FLAGS);
    if a.has("help") || a.has("h") {
        print!("{}", help(&env.lang));
        return 0;
    }
    let sub = match a.first() {
        Some(s) if s == "list" || s == "inspect" || s == "remove" => s,
        Some(other) => {
            out::err(&format!(
                "basalt models: неизвестная команда «{other}» — list, inspect или remove"
            ));
            return 2;
        }
        None => "list",
    };
    let output = a.value("output").unwrap_or("human");
    if output != "human" && output != "json" {
        out::err("basalt models: --output: ожидается human или json");
        return 2;
    }
    match sub {
        "list" => list(env, &a, output),
        "inspect" => match a.pos().get(1) {
            Some(name) => inspect(env, name, output),
            None => {
                out::err("basalt models inspect: укажите имя модели или пака");
                2
            }
        },
        "remove" => match a.pos().get(1) {
            Some(name) => remove(env, name, &a, output),
            None => {
                out::err("basalt models remove: укажите имя файла .basalt");
                2
            }
        },
        _ => 2,
    }
}

fn list(env: &Env, a: &args::Args, output: &str) -> i32 {
    let search = a.value("search").map(|s| s.to_lowercase());
    let want_catalog = a.has("catalog") || search.is_some();
    let want_installed = a.has("installed") || (!a.has("catalog") && search.is_none());

    if output == "json" {
        let mut v = json!({});
        if want_installed {
            v["installed"] = json!(installed_rows(env));
        }
        if want_catalog {
            v["catalog"] = json!(catalog_rows(env, search.as_deref()));
        }
        out::json(&v);
        return 0;
    }

    let lang = env.lang.as_str();
    let mut first = true;
    if want_installed {
        let rows = installed_rows(env);
        if rows.is_empty() {
            out::msg(tr(lang,
                "установленных моделей нет — каталог: `basalt models list --catalog`",
                "no installed models — catalog: `basalt models list --catalog`"));
        } else {
            if !first {
                out::msg("");
            }
            first = false;
            out::msg(&format!(
                "{} ({}):",
                tr(lang, "Установленные модели", "Installed models"),
                env.p.models.display()
            ));
            let headers = ["модель", "размер", "состояние"];
            let headers = if lang == "ru" {
                headers
            } else {
                ["model", "size", "state"]
            };
            let table_rows: Vec<Vec<String>> = rows.iter().map(|r| r.clone()).collect();
            out::msg(&out::table(&headers, &table_rows));
        }
    }
    if want_catalog {
        if !first {
            out::msg("");
        }
        let rows = catalog_rows(env, search.as_deref());
        if rows.is_empty() {
            out::msg(tr(lang, "каталог пуст — «Обновить модели» в панели", "catalog is empty — use the panel's Update models"));
        } else {
            out::msg(&format!(
                "{} ({} паков):",
                tr(lang, "Каталог", "Catalog"),
                rows.len()
            ));
            let headers = if lang == "ru" {
                ["пак", "семья", "размер", "память", "помещается", "скачать"]
            } else {
                ["pack", "family", "size", "memory", "fits", "download"]
            };
            out::msg(&out::table(&headers, &rows));
        }
    }
    0
}

/// Установленные: имя, размер, состояние (запущена / готова / докачка / повреждена).
fn installed_rows(env: &Env) -> Vec<Vec<String>> {
    let lang = env.lang.as_str();
    let running = models::running_model_file(&env.p);
    let mut rows = Vec::new();
    let Ok(rd) = std::fs::read_dir(&env.p.models) else { return rows };
    let mut names: Vec<String> = rd
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".basalt"))
        .collect();
    names.sort();
    for name in names {
        let path = env.p.models.join(&name);
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let state = if running.as_deref() == Some(name.as_str()) {
            tr(lang, "запущена", "running").to_string()
        } else if dl::live_for(&env.app, &name) {
            tr(lang, "скачивается", "downloading").to_string()
        } else if config::model_file_ok(&env.app, &env.p.models, &name) {
            tr(lang, "готова", "ready").to_string()
        } else {
            let integ = config::model_integrity(&env.app, &env.p.models, &name);
            format!(
                "{} — {}",
                tr(lang, "докачана не полностью", "incomplete"),
                integ.reason.as_deref().unwrap_or("")
            )
        };
        rows.push(vec![name, out::human_bytes(size), state]);
    }
    rows
}

/// Каталог: пак, семья, размер, память пака, помещается ли, имя для download.
fn catalog_rows(env: &Env, search: Option<&str>) -> Vec<Vec<String>> {
    let lang = env.lang.as_str();
    let mem = hw_totals();
    let mut entries = config::catalog_entries();
    entries.extend(config::added_entries());
    let mut rows = Vec::new();
    for e in &entries {
        let file = e
            .get("save_as")
            .or_else(|| e.get("file"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let desc = e.get("desc").and_then(|v| v.as_str()).unwrap_or("");
        if let Some(s) = search {
            let hay = format!("{file} {desc} {}", e.get("family").and_then(|v| v.as_str()).unwrap_or(""));
            if !hay.to_lowercase().contains(s) {
                continue;
            }
        }
        let family = e
            .get("family_ru")
            .and_then(|v| v.as_str())
            .or_else(|| e.get("base").and_then(|v| v.as_str()))
            .unwrap_or("—");
        let bytes = e.get("bytes").and_then(|v| v.as_i64()).unwrap_or(0).max(0) as u64;
        // готовое mem_bytes есть в catalog-*.json; в alias-by-file.json его
        // может не быть — считаем тем же расчётом, что и каталог панели
        let mem_b = match e.get("mem_bytes").and_then(|v| v.as_i64()) {
            Some(n) if n > 0 => n as u64,
            _ => community::pack_memory_parts(e).2.max(0) as u64,
        };
        let fits = if mem_b == 0 {
            "—"
        } else if mem_b <= mem {
            tr(lang, "да", "yes")
        } else {
            tr(lang, "нет (SSD)", "no (SSD)")
        };
        rows.push(vec![
            file.to_string(),
            family.to_string(),
            out::human_bytes(bytes),
            if mem_b == 0 { "—".into() } else { out::human_bytes(mem_b) },
            fits.to_string(),
            format!("basalt download {file}"),
        ]);
    }
    rows
}

/// Сколько байт памяти есть у этого ПК: ОЗУ + видеопамять (та же плашка
/// «рекомендуется», что в каталоге панели).
fn hw_totals() -> u64 {
    let (ram, _) = basalt_manager_panel::hw::read_meminfo();
    let gpu = basalt_manager_panel::hw::gpu_info();
    ram + gpu.mem_total.unwrap_or(0)
}

fn inspect(env: &Env, name: &str, output: &str) -> i32 {
    let mut entries = config::catalog_entries();
    entries.extend(config::added_entries());
    let entry = entries.iter().find(|e| {
        e.get("save_as")
            .or_else(|| e.get("file"))
            .and_then(|v| v.as_str())
            .map(|f| f.eq_ignore_ascii_case(name))
            .unwrap_or(false)
    });
    let installed_path = env.p.models.join(name);
    let installed = installed_path.is_file();
    if entry.is_none() && !installed {
        out::err(&format!("«{name}» не найдена ни в каталоге, ни в папке моделей"));
        return 1;
    }
    let lang = env.lang.as_str();
    let file = entry
        .map(|e| {
            e.get("save_as")
                .or_else(|| e.get("file"))
                .and_then(|v| v.as_str())
                .unwrap_or(name)
                .to_string()
        })
        .unwrap_or_else(|| name.to_string());
    let bytes = entry
        .and_then(|e| e.get("bytes").and_then(|v| v.as_i64()))
        .or_else(|| std::fs::metadata(&installed_path).ok().map(|m| m.len() as i64))
        .unwrap_or(0)
        .max(0) as u64;
    let mut v = json!({
        "file": file,
        "bytes": bytes,
        "human": out::human_bytes(bytes),
        "installed": installed,
        "repo": entry.and_then(|e| e.get("repo")).cloned().unwrap_or(Value::Null),
        "family": entry.and_then(|e| e.get("family")).cloned().unwrap_or(Value::Null),
        "base": entry.and_then(|e| e.get("base")).cloned().unwrap_or(Value::Null),
        "kind": entry.and_then(|e| e.get("kind")).cloned().unwrap_or(Value::Null),
        "desc": entry.and_then(|e| e.get("desc")).cloned().unwrap_or(Value::Null),
        "req": entry.and_then(|e| e.get("req")).cloned().unwrap_or(Value::Null),
        "warn": entry.and_then(|e| e.get("warn")).cloned().unwrap_or(Value::Null),
        "mem": entry.map(|e| community::pack_memory(&e, lang)).unwrap_or(Value::Null),
    });
    if installed {
        let integ = config::model_integrity(&env.app, &env.p.models, &file);
        v["integrity_ok"] = json!(integ.ok);
        if let Some(r) = &integ.reason {
            v["integrity_reason"] = json!(r);
        }
        let probe = config::model_probe(&installed_path);
        v["max_context"] = probe.get("max_context").cloned().unwrap_or(Value::Null);
        v["vision"] = json!(models::vision_file(&installed_path));
        v["alias"] = json!(models::model_alias(&file));
    }
    if output == "json" {
        out::json(&v);
        return 0;
    }
    out::msg(&format!("{}: {} ({})", tr(lang, "модель", "model"), file, out::human_bytes(bytes)));
    if let Some(repo) = v.get("repo").and_then(|r| r.as_str()) {
        out::msg(&format!("{}: {repo}", tr(lang, "репозиторий", "repository")));
    }
    if let Some(desc) = v.get("desc").and_then(|d| d.as_str()) {
        out::msg(&format!("{}: {desc}", tr(lang, "описание", "description")));
    }
    if let Some(mem) = v.get("mem").and_then(|m| m.get("note")).and_then(|n| n.as_str()) {
        out::msg(&format!("{}: {mem}", tr(lang, "память", "memory")));
    }
    if let Some(req) = v.get("req").and_then(|r| r.as_str()) {
        out::msg(&format!("{}: {req}", tr(lang, "требования", "requirements")));
    }
    if let Some(warn) = v.get("warn").and_then(|w| w.as_str()) {
        out::msg(&format!("{}: {warn}", tr(lang, "предупреждение", "warning")));
    }
    if installed {
        let ok = v.get("integrity_ok").and_then(|x| x.as_bool()).unwrap_or(false);
        out::msg(&format!(
            "{}: {} · {} · {}: {} · {}: {}",
            tr(lang, "установлена", "installed"),
            if ok { tr(lang, "файл цел", "file intact") } else {
                v.get("integrity_reason").and_then(|r| r.as_str()).unwrap_or("файл повреждён")
            },
            tr(lang, "запуск", "launch"),
            tr(lang, "контекст до", "context up to"),
            v.get("max_context").and_then(|c| c.as_i64()).map(|c| config::fmt_ctx(c)).unwrap_or_else(|| "—".into()),
            tr(lang, "видение", "vision"),
            match v.get("vision").and_then(|x| x.as_bool()) {
                Some(true) => tr(lang, "есть", "yes"),
                Some(false) => tr(lang, "нет", "no"),
                None => "—",
            }
        ));
    }
    0
}

fn remove(env: &Env, name: &str, a: &args::Args, output: &str) -> i32 {
    if !a.has("yes")
        && !out::confirm(&format!(
            "удалить модель {name} из {}? (файл будет удалён с диска)",
            env.p.models.display()
        ))
    {
        out::msg("отменено");
        return 1;
    }
    let (ok, msg) = config::delete_model(&env.app, &env.p, name);
    if output == "json" {
        out::json(&json!({"ok": ok, "message": msg}));
    } else if ok {
        out::msg(&msg);
    } else {
        out::err(&msg);
    }
    if ok {
        0
    } else {
        1
    }
}