//! Закачки моделей: `basalt download NAME` (в foreground, с прогрессом) и
//! `basalt downloads list|pause|resume|cancel` — Operations закачек этого
//! процесса. Закачки идут тем же воркером, что и в панели (dl.rs):
//! докачка с того же байта, пауза с сохранением скачанного, отмена с удалением
//! недокачанного файла.
//!
//! Ограничение: строки закачек живут в памяти процесса-инициатора. Закачка,
//! начатная в панели, в `basalt downloads list` не видна и наоборот — список
//! показывает закачки этого терминала.

use crate::{args, env::Env, i18n::tr, out};
use basalt_manager_panel::{config, dl};
use serde_json::json;

const VALUE_FLAGS: &[&str] = &["output"];

pub fn help(lang: &str) -> String {
    let t = |ru: &str, en: &str| -> String { tr(lang, ru, en).to_string() };
    format!(
        "usage: basalt download NAME [--output human|json]\n\
         \x20     basalt downloads list [--output json]\n\
         \x20     basalt downloads pause NAME\n\
         \x20     basalt downloads resume NAME\n\
         \x20     basalt downloads cancel [NAME] [--all]\n\
         \n\
         {f}{dl}\n\
         {f}{list}\n\
         {f}{pause}\n\
         {f}{resume}\n\
         {f}{cancel}\n\
         \n\
         {note}",
        f = "  ",
        dl = t("download NAME      скачать пак из каталога (имя или уникальная часть имени),\n\
         \x20                              ждать завершения с прогрессом",
               "download NAME      download a catalog pack (name or a unique substring),\n\
         \x20                              waiting for completion with progress"),
        list = t("list               закачки этого терминала: прогресс, скорость, состояние",
                 "list               this terminal's downloads: progress, speed, state"),
        pause = t("pause NAME           пауза: скачанное остаётся на диске, закачку можно продолжить",
                  "pause NAME           pause: what is downloaded stays on disk, resumable"),
        resume = t("resume NAME          продолжить закачку на паузе (ждать с прогрессом)",
                   "resume NAME          resume a paused download (wait with progress)"),
        cancel = t("cancel [NAME]       отменить закачку (недокачанный файл удаляется);\n\
         \x20                              --all — все закачки этого терминала",
                   "cancel [NAME]       cancel a download (the partial file is removed);\n\
         \x20                              --all — every download of this terminal"),
        note = t(
            "Закачки панели и этого терминала — отдельные очереди (строки живут\n\
             в памяти процесса). Закачка докачивается с того же байта.",
            "The panel's downloads and this terminal's are separate queues (rows live\n\
             in the process memory). A download resumes from the same byte."
        ),
    )
}

/// `basalt download NAME` — foreground-закачка одной модели.
pub fn download(env: &Env, argv: &[String]) -> i32 {
    let a = args::Args::parse(argv, &["output"]);
    if a.has("help") || a.has("h") {
        print!("{}", help(&env.lang));
        return 0;
    }
    let output = a.value("output").unwrap_or("human");
    let name = match a.first() {
        Some(n) if !n.starts_with('-') => n.to_string(),
        _ => {
            out::err("basalt download: укажите имя пака — `basalt models list --catalog` покажет каталог");
            return 2;
        }
    };
    // имя → точный файл каталога (как в запуске: точное совпадение или
    // уникальная подстрока)
    let file = match find_pack(&name) {
        Ok(f) => f,
        Err(e) => {
            out::err(&e);
            return 2;
        }
    };
    if env.p.models.join(&file).is_file() {
        out::msg(&format!("модель {file} уже установлена ({}), качать нечего",
            std::fs::metadata(env.p.models.join(&file)).map(|m| out::human_bytes(m.len())).unwrap_or_default()));
        return 0;
    }
    if dl::live_for(&env.app, &file) {
        out::msg(&format!("закачка {file} уже идёт в этом терминале — `basalt downloads list`"));
        return 0;
    }
    if output != "json" {
        out::msg(&format!("скачиваю {file} в {}…", env.p.models.display()));
    }
    match crate::launch::download_wait(env, &file, &env.p.models) {
        Ok(()) => {
            if output == "json" {
                out::json(&json!({"ok": true, "file": file}));
            } else {
                out::msg(&format!("{}: {file}", tr(&env.lang, "модель скачана", "model downloaded")));
                out::msg(tr(&env.lang,
                    "запуск: basalt launch --model",
                    "launch: basalt launch --model"));
            }
            0
        }
        Err(e) => {
            if output == "json" {
                out::json(&json!({"ok": false, "error": e}));
            } else {
                out::err(&e);
            }
            1
        }
    }
}

/// `basalt downloads …` — очередь этого процесса.
pub fn run(env: &Env, argv: &[String]) -> i32 {
    let a = args::Args::parse(argv, VALUE_FLAGS);
    if a.has("help") || a.has("h") {
        print!("{}", help(&env.lang));
        return 0;
    }
    let output = a.value("output").unwrap_or("human");
    let sub = match a.first() {
        Some(s) => s,
        None => {
            out::err("basalt downloads: укажите list, pause, resume или cancel");
            return 2;
        }
    };
    let lang = env.lang.clone();
    match sub {
        "list" => {
            let rows = dl::dl_rows(&env.app);
            if output == "json" {
                out::json(&rows);
                return 0;
            }
            let arr = rows.as_array().cloned().unwrap_or_default();
            if arr.is_empty() {
                out::msg(tr(&lang,
                    "закачек в этом терминале нет — `basalt download NAME` скачает пак",
                    "no downloads in this terminal — `basalt download NAME` fetches a pack"));
                return 0;
            }
            let table: Vec<Vec<String>> = arr
                .iter()
                .map(|r| {
                    let file = r.get("file").and_then(|v| v.as_str()).unwrap_or("");
                    let percent = r.get("percent").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let rate = r.get("rate").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let state = if r.get("done").and_then(|v| v.as_bool()) == Some(true) {
                        tr(&lang, "завершено", "done").to_string()
                    } else if r.get("cancelled").and_then(|v| v.as_bool()) == Some(true) {
                        tr(&lang, "отменено", "cancelled").to_string()
                    } else if r.get("paused").and_then(|v| v.as_bool()) == Some(true) {
                        tr(&lang, "пауза", "paused").to_string()
                    } else if r.get("queued").and_then(|v| v.as_bool()) == Some(true) {
                        tr(&lang, "в очереди", "queued").to_string()
                    } else if r.get("active").and_then(|v| v.as_bool()) == Some(true) {
                        tr(&lang, "идёт", "active").to_string()
                    } else {
                        r.get("error").and_then(|v| v.as_str()).unwrap_or("—").to_string()
                    };
                    vec![
                        file.to_string(),
                        format!("{percent:.1} %"),
                        out::human_rate(rate),
                        state,
                    ]
                })
                .collect();
            out::msg(&out::table(&["файл", "%", "скорость", "состояние"], &table));
            0
        }
        "pause" => match a.pos().get(1) {
            Some(name) => {
                let file = normalize(name);
                let (ok, msg) = dl::pause_download(&env.app, &file);
                report(ok, msg, output)
            }
            None => {
                out::err("basalt downloads pause: укажите имя");
                2
            }
        },
        "resume" => match a.pos().get(1) {
            Some(name) => {
                let file = normalize(name);
                let (ok, msg) = dl::start_download(&env.app, &file);
                if !ok {
                    return report(false, msg, output);
                }
                if output != "json" {
                    out::msg(&format!("продолжаю {file}…"));
                }
                match crate::launch::download_wait(env, &file, &env.p.models) {
                    Ok(()) => report(true, format!("завершено: {file}"), output),
                    Err(e) => report(false, e, output),
                }
            }
            None => {
                out::err("basalt downloads resume: укажите имя");
                2
            }
        },
        "cancel" => {
            let all = a.has("all");
            let name = a.pos().get(1).map(|s| s.as_str());
            if !all && name.is_none() {
                out::err("basalt downloads cancel: укажите имя или --all");
                return 2;
            }
            let file = name.map(|n| normalize(n));
            let (ok, msg) = dl::stop_download(&env.app, file.as_deref());
            report(ok, msg, output)
        }
        other => {
            out::err(&format!(
                "basalt downloads: неизвестная команда «{other}» — list, pause, resume или cancel"
            ));
            2
        }
    }
}

fn report(ok: bool, msg: String, output: &str) -> i32 {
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

/// Имя → точный файл каталога (точное совпадение или уникальная подстрока).
fn find_pack(name: &str) -> Result<String, String> {
    let n = name.to_lowercase();
    let mut entries = config::catalog_entries();
    entries.extend(config::added_entries());
    let mut exact: Option<String> = None;
    let mut subs: Vec<String> = Vec::new();
    for e in &entries {
        let file = e
            .get("save_as")
            .or_else(|| e.get("file"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if file.to_lowercase() == n || file.to_lowercase().ends_with(&n) {
            exact = Some(file.to_string());
        } else if file.to_lowercase().contains(&n) {
            subs.push(file.to_string());
        }
    }
    if let Some(f) = exact {
        return Ok(f);
    }
    if subs.len() == 1 {
        return Ok(subs.remove(0));
    }
    if subs.len() > 1 {
        subs.truncate(8);
        return Err(format!("«{name}» подходит несколько пакам: {} — уточните имя", subs.join(", ")));
    }
    Err(format!("пак «{name}» не найден в каталоге — `basalt models list --catalog`"))
}

fn normalize(name: &str) -> String {
    find_pack(name).unwrap_or_else(|_| name.to_string())
}