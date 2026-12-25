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

// --installed/--catalog — булевы флаги (a.has), не value-флаги: иначе парсер
// съедает следующее слово как значение и «list --installed NAME» ломается
const VALUE_FLAGS: &[&str] = &["search", "output"];

pub fn help(lang: &str) -> String {
    let t = |ru: &str, en: &str| -> String { tr(lang, ru, en).to_string() };
    format!(
        "usage: basalt models list [--installed|--catalog] [--search S] [--output human|json]\n\
         \x20     basalt models update [--add] [--output human|json]\n\
         \x20     basalt models inspect NAME [--output human|json]\n\
         \x20     basalt models remove NAME [--yes]\n\
         \n\
         {f}{list}\n\
         {f}{inst}\n\
         {f}{cat}\n\
         {f}{search}\n\
         {f}{upd}\n\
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
        upd = t("update           проверить каталог и community-репозитории; --add — добавить\n\
                \x20                найденные новые паки в каталог",
                "update           check the catalog and community repos; --add — add the new\n\
                \x20                packs found to the catalog"),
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
        Some(s) if s == "list" || s == "inspect" || s == "remove" || s == "update" => s,
        Some(other) => {
            out::err(&format!(
                "basalt models: неизвестная команда «{other}» — list, inspect, remove или update"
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
        "update" => update(env, &a, output),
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
///
/// Порядок — как в каталоге панели: сначала группы семейств (в порядке
/// появления в каталоге), внутри группы — по возрастанию памяти пака
/// (VRAM+RAM): от «влезет в 12 ГБ» к «влезет в 64 ГБ». Паки без данных о
/// памяти — в конец своей группы. Сортировка устойчивая: при равной памяти
/// сохраняется порядок каталога.
fn catalog_rows(env: &Env, search: Option<&str>) -> Vec<Vec<String>> {
    let lang = env.lang.as_str();
    let mem = hw_totals();
    let mut entries = config::catalog_entries();
    entries.extend(config::added_entries());
    // индекс семьи = порядок первого появления (для группировки без алфавита)
    let mut fam_idx: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut collected: Vec<(usize, u64, Vec<String>)> = Vec::new();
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
        let fi = match fam_idx.get(family) {
            Some(&i) => i,
            None => {
                let i = fam_idx.len();
                fam_idx.insert(family.to_string(), i);
                i
            }
        };
        let bytes = e.get("bytes").and_then(|v| v.as_i64()).unwrap_or(0).max(0) as u64;
        // готовое mem_bytes есть в catalog-*.json; в alias-by-file.json его
        // может не быть — считаем тем же расчётом, что и каталог панели
        let mem_b = match e.get("mem_bytes").and_then(|v| v.as_i64()) {
            Some(n) if n > 0 => n as u64,
            _ => community::pack_memory_parts(e).2.max(0) as u64,
        };
        let fits = if mem_b == 0 {
            "—"
        } else {
            // три градации, как в мастере и в панели: с запасом (≤85% памяти),
            // впритык (часть экспертов с SSD — медленнее), очень медленно
            // (большинство экспертов с SSD)
            let cap = (mem as f64 * 0.85) as u64;
            if mem_b <= cap {
                tr(lang, "да", "yes")
            } else if mem_b <= mem {
                tr(lang, "впритык — медленнее", "tight — slower")
            } else {
                tr(lang, "медленно (SSD)", "slow (SSD)")
            }
        };
        let row = vec![
            file.to_string(),
            family.to_string(),
            out::human_bytes(bytes),
            if mem_b == 0 { "—".into() } else { out::human_bytes(mem_b) },
            fits.to_string(),
            format!("basalt download {file}"),
        ];
        // u64::MAX — «память неизвестна» уходит в конец группы
        collected.push((fi, if mem_b == 0 { u64::MAX } else { mem_b }, row));
    }
    collected.sort_by_key(|(fi, m, _)| (*fi, *m));
    collected.into_iter().map(|(_, _, row)| row).collect()
}

/// Сколько байт памяти есть у этого ПК: ОЗУ + видеопамять (та же плашка
/// «рекомендуется», что в каталоге панели).
fn hw_totals() -> u64 {
    let (ram, _) = basalt_manager_panel::hw::read_meminfo();
    let gpu = basalt_manager_panel::hw::gpu_info();
    ram + gpu.mem_total.unwrap_or(0)
}

/// `basalt models update [--add]` — проверка каталога и community-
/// репозиториев Hugging Face (та же работа, что кнопка «Обновить модели» в
/// панели: те же репозитории, то же состояние, тот же catalog_add). Показывает
/// обновления и исчезновения паков каталога и НОВЫЕ community-паки; `--add`
/// — добавить все найденные новые паки в каталог (иначе — только показать).
fn update(env: &Env, a: &args::Args, output: &str) -> i32 {
    let lang = env.lang.as_str();
    let want_add = a.has("add");
    let (started_ok, msg) = dl::models_update_start(&env.app);
    if !started_ok {
        out::err(&msg); // проверка уже идёт
        return 1;
    }
    if output != "json" {
        out::msg(&msg); // «Проверяем N репозиториев Hugging Face…»
    }
    // Опрос готовности: mu_worker пишет прогресс в состояние MU, update_state
    // его отдаёт. Страховка от зависшей сети — 20 минут.
    let started = std::time::Instant::now();
    let st = loop {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let s = dl::update_state(&env.app, lang);
        if output != "json" {
            use std::io::Write;
            let done = s.get("done").and_then(Value::as_i64).unwrap_or(0);
            let total = s.get("total").and_then(Value::as_i64).unwrap_or(0);
            if total > 0 {
                let _ = write!(
                    std::io::stdout(),
                    "\r{} {}/{}…",
                    tr(lang, "Проверено", "Checked"),
                    done,
                    total
                );
                let _ = std::io::stdout().flush();
            }
        }
        let running = s.get("running").and_then(Value::as_bool).unwrap_or(false);
        if !running || started.elapsed().as_secs() > 1200 {
            break s;
        }
    };
    if output != "json" {
        use std::io::Write;
        let _ = std::io::stdout().flush();
        println!();
    }

    let repos_ok = st.get("repos_ok").and_then(Value::as_i64).unwrap_or(0);
    let repos_bad = st.get("repos_bad").and_then(Value::as_i64).unwrap_or(0);
    // проверка не завершилась за страховку (20 мин) — результат неполон
    let timed_out = st.get("running").and_then(Value::as_bool).unwrap_or(false);

    // Обновления паков каталога: статус update/reissued/gone в снимке files.
    let mut updates: Vec<(String, String)> = Vec::new();
    if let Some(files) = st.get("files").and_then(Value::as_object) {
        for (name, rec) in files {
            if let Some(status) = rec.get("status").and_then(Value::as_str) {
                if matches!(status, "update" | "reissued" | "gone") {
                    updates.push((name.clone(), status.to_string()));
                }
            }
        }
    }
    updates.sort();

    // Найденные новые community-паки: {база семьи: {family_name, items[]}} —
    // дедупликация по семьям уже сделана панелью (update_state).
    let mut discovered: Vec<(String, String, String, String)> = Vec::new();
    if let Some(disc) = st.get("discover").and_then(Value::as_object) {
        let mut fams: Vec<(&String, &Value)> = disc.iter().collect();
        fams.sort_by(|a, b| a.0.cmp(b.0));
        for (_, fam) in fams {
            let fname = fam
                .get("family_name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if let Some(items) = fam.get("items").and_then(Value::as_array) {
                for it in items {
                    discovered.push((
                        fname.clone(),
                        it.get("file").and_then(Value::as_str).unwrap_or("").to_string(),
                        it.get("repo").and_then(Value::as_str).unwrap_or("").to_string(),
                        it.get("size").and_then(Value::as_str).unwrap_or("").to_string(),
                    ));
                }
            }
        }
    }

    // --add: каждый найденный пак — через catalog_add (тот же путь, что
    // кнопка «Добавить» в панели: размер, семья, save_as, запись в каталог).
    let mut added: Vec<Value> = Vec::new();
    if want_add {
        for (family, file, repo, _size) in &discovered {
            let (ok, msg) = dl::catalog_add(&env.app, &env.p, repo, file);
            if output != "json" {
                out::msg(&format!("{} {file} ({}): {msg}", if ok { "✓" } else { "✗" }, family));
            }
            added.push(json!({"repo": repo, "file": file, "ok": ok, "message": msg}));
        }
    }

    if output == "json" {
        out::json(&json!({
            "ok": repos_bad == 0 && !timed_out,
            "repos_ok": repos_ok,
            "repos_bad": repos_bad,
            "updates": updates.iter().map(|(f, s)| json!({"file": f, "status": s}))
                .collect::<Vec<_>>(),
            "discovered": discovered.iter().map(|(fam, file, repo, size)| json!({
                "family": fam, "file": file, "repo": repo, "size": size
            })).collect::<Vec<_>>(),
            "added": added,
        }));
        return if repos_bad == 0 && !timed_out { 0 } else { 1 };
    }

    out::msg(&format!(
        "{}: {} — {} ({}).",
        tr(lang, "Проверка репозиториев", "Repositories checked"),
        repos_ok + repos_bad,
        tr(lang, "ошибок", "failed"),
        repos_bad,
        // repos_ok показываем только когда ошибки есть — иначе число и так явно
    ));
    if let Some(err) = st.get("error").and_then(Value::as_str) {
        out::msg(&format!("{}: {err}", tr(lang, "Ошибка", "Error")));
    }

    if updates.is_empty() {
        out::msg(tr(lang,
            "Обновлений паков каталога нет.",
            "No catalog pack updates."));
    } else {
        out::msg(tr(lang, "Обновления паков каталога:", "Catalog pack updates:"));
        for (file, status) in &updates {
            let label = match status.as_str() {
                "update" => tr(lang, "изменился на Hugging Face", "changed on Hugging Face"),
                "reissued" => tr(lang, "переиздан на Hugging Face", "reissued on Hugging Face"),
                _ => tr(lang, "пропал с Hugging Face", "gone from Hugging Face"),
            };
            out::msg(&format!("  {file} — {label}"));
        }
    }

    if discovered.is_empty() {
        out::msg(tr(lang,
            "Новых community-паков не найдено.",
            "No new community packs found."));
    } else {
        out::msg(tr(lang, "Новые community-паки:", "New community packs:"));
        let headers = if lang == "ru" {
            ["семья", "пак", "размер", "репозиторий"]
        } else {
            ["family", "pack", "size", "repository"]
        };
        let rows: Vec<Vec<String>> = discovered
            .iter()
            .map(|(fam, file, repo, size)| vec![fam.clone(), file.clone(), size.clone(), repo.clone()])
            .collect();
        out::msg(&out::table(&headers, &rows));
        if !want_add {
            out::msg(tr(lang,
                "Добавить все в каталог: `basalt models update --add`",
                "Add them all to the catalog: `basalt models update --add`"));
        }
    }
    if timed_out {
        out::err(tr(lang,
            "Проверка не завершилась за 20 минут — результат неполный.",
            "The check did not finish within 20 minutes — the result is incomplete."));
    }
    if repos_bad > 0 || timed_out { 1 } else { 0 }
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