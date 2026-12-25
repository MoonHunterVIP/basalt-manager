//! `basalt launch` — настроить, запустить и наблюдать сервер (зеркало
//! `strata launch`): план, пресеты, закачка из каталога, запуск через те же
//! `config::launch_config` + `server::start_server`, что и у панели, и монитор
//! после старта.
//!
//! Короткие формы: `--status`, `--stop`, `--show-key`, `--list-presets`,
//! `--delete-preset NAME`. `--plan` ничего не меняет. `--no-tui --yes` —
//! закачать, запустить и вернуться в оболочку (сервер переживает терминал).

use crate::{args, env::Env, i18n::tr, out, plan, presets, status};
use basalt_manager_panel::{config, dl, hw, paths, proc, server, settings, window};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const VALUE_FLAGS: &[&str] = &[
    "preset", "save-preset", "delete-preset", "family", "model", "model-path", "context",
    "kv", "vision", "vram", "access", "port", "api-key", "api-key-env", "data-dir", "output",
];
const BOOL_FLAGS: &[&str] = &[
    "plan", "no-tui", "yes", "restart", "open", "status", "stop", "show-key", "list-presets",
    "new-key", "no-api-key", "help", "h",
];

pub fn help(lang: &str) -> String {
    let t = |ru: &str, en: &str| -> String { tr(lang, ru, en).to_string() };
    format!(
        "usage: basalt launch [--plan] [--model NAME | --family F] [--model-path PATH]\n\
         \x20     [--context SIZE] [--kv FORMAT] [--vision on|off] [--vram full|reserve]\n\
         \x20     [--access local|lan] [--port N] [--new-key | --no-api-key | --api-key KEY]\n\
         \x20     [--preset NAME] [--save-preset NAME] [--no-tui] [--yes] [--restart] [--open]\n\
         \x20     [--status | --stop | --show-key | --list-presets | --delete-preset NAME]\n\
         \n\
         {l}\n\
         {f}  {plan}\n\
         {f}  {model}\n\
         {f}  {family}\n\
         {f}  {path}\n\
         {f}  {ctx}\n\
         {f}  {kv}\n\
         {f}  {vis}\n\
         {f}  {vram}\n\
         {f}  {access}\n\
         {f}  {port}\n\
         {f}  {keys}\n\
         {f}  {preset}\n\
         {f}  {save}\n\
         {f}  {notui}\n\
         {f}  {yes}\n\
         {f}  {restart}\n\
         {f}  {open}\n\
         {f}  {short}\n\
         {f}  {out}\n\
         \n\
         {hint}",
        l = t("выбор модели, параметры, доступ — как карточка «Запуск» панели:",
              "model choice, settings and access — like the panel's Launch card:"),
        plan = t("--plan             показать план запуска и выйти (ничего не меняет)",
                 "--plan             show the launch plan and exit (changes nothing)"),
        model = t("--model NAME       файл .basalt (имя из каталога или установленное; часть имени тоже ищется)",
                  "--model NAME       .basalt file (catalog or installed name; a substring also matches)"),
        family = t("--family F         семья каталога (qwen4, qwen38-fn, …); уточните --model",
                   "--family F         catalog family (qwen4, qwen38-fn, …); pair with --model"),
        path = t("--model-path PATH    файл, который уже лежит в папке моделей",
                 "--model-path PATH    a file already in the models folder"),
        ctx = t("--context SIZE       32k…1m или число токенов (по умолчанию — у модели)",
                "--context SIZE       32k…1m or a token count (default: the model's)"),
        kv = t("--kv FORMAT           fp16, f32, int8, fp8, nvfp4, k8v4, k8v5 (по умолчанию nvfp4)",
               "--kv FORMAT           fp16, f32, int8, fp8, nvfp4, k8v4, k8v5 (default nvfp4)"),
        vis = t("--vision on|off      понимание изображений (по умолчанию — как у модели)",
                "--vision on|off      picture understanding (default: the model's own)"),
        vram = t("--vram full|reserve   headroom: полная производительность или резерв другим (по умолчанию full)",
                 "--vram full|reserve   headroom: full performance or leave room for others (default full)"),
        access = t("--access local|lan   только этот ПК или домашняя сеть (LAN требует ключ)",
                   "--access local|lan   this PC only or the home network (LAN requires a key)"),
        port = t("--port N              порт сервера (по умолчанию из настроек, 8080)",
                 "--port N              server port (default: from settings, 8080)"),
        keys = t("--new-key | --no-api-key | --api-key KEY | --api-key-env NAME   ключ: сгенерировать,\n\
         \x20                              выключить, задать или взять из окружения",
                 "--new-key | --no-api-key | --api-key KEY | --api-key-env NAME   key: generate,\n\
         \x20                              off, set, or read from the environment"),
        preset = t("--preset NAME        запустить сохранённый пресет (флаги командной строки важнее)",
                   "--preset NAME        start a saved preset (command-line flags win)"),
        save = t("--save-preset NAME     сохранить выбранные параметры под именем",
                 "--save-preset NAME     save the chosen settings under a name"),
        notui = t("--no-tui             без экранов: закачать, запустить, напечатать адрес и вернуться",
                  "--no-tui             no screens: download, serve, print the address and return"),
        yes = t("--yes               без вопросов (никогда не перезапускает работающую модель сам)",
                "--yes               no questions (never restarts a running model on its own)"),
        restart = t("--restart           остановить работающую модель и запустить эти параметры",
                    "--restart           stop a running model and start these settings"),
        open = t("--open              открыть веб-интерфейс движка Basalt",
                 "--open              open the Basalt engine web interface"),
        short = t("--status, --stop, --show-key, --list-presets, --delete-preset NAME —\n\
         \x20                              короткие формы: состояние, остановка, ключ, пресеты",
                 "--status, --stop, --show-key, --list-presets, --delete-preset NAME —\n\
         \x20                              short forms: state, stop, key, presets"),
        out = t("--output FORMAT      human (по умолчанию) или json",
                "--output FORMAT      human (default) or json"),
        hint = t("Без флагов в терминале — мастер запуска (шаг за шагом).\n\
                  Пример: basalt launch --family qwen4 --model stq-2.75 --context 128k --no-tui --yes\n\
                  Каталог: basalt models list --catalog · Пресеты: basalt launch --list-presets",
                 "Without flags in a terminal — the launch wizard (step by step).\n\
                  Example: basalt launch --family qwen4 --model stq-2.75 --context 128k --no-tui --yes\n\
                  Catalog: basalt models list --catalog · Presets: basalt launch --list-presets"),
        f = "  ",
    )
}

/// Разрешённый запуск: модель и параметры после слияния пресета и флагов.
struct Launch {
    file: String,
    bytes: u64,
    installed: bool,
    ctx: Option<i64>,
    kv: Option<String>,
    vision: Option<bool>,
    vram_mode: String,
    hr: plan::Headroom,
    access: Option<String>,
    port: Option<i64>,
    /// (действие, значение): ("regen"|"off"|"set", Some(ключ) для "set")
    key: Option<(String, Option<String>)>,
    models_dir: PathBuf,
}

pub fn run(env: &Env, argv: &[String]) -> i32 {
    // голый `basalt launch` в интерактивном терминале — мастер запуска
    // (движок → модель → параметры → сохранение → запуск), как у strata
    if argv.is_empty() && crate::wizard::interactive() {
        return crate::wizard::run(env);
    }
    let a = args::Args::parse(argv, VALUE_FLAGS);
    if a.has("help") || a.has("h") {
        print!("{}", help(&env.lang));
        return 0;
    }
    let mut known: Vec<&str> = VALUE_FLAGS.to_vec();
    known.extend_from_slice(BOOL_FLAGS);
    let unknown = a.unknown_flags(&known);
    if !unknown.is_empty() {
        out::err(&format!(
            "basalt launch: неизвестный флаг {} — см. `basalt launch --help`",
            unknown.join(", ")
        ));
        return 2;
    }
    let output = a.value("output").unwrap_or("human");
    if output != "human" && output != "json" {
        out::err("basalt launch: --output: ожидается human или json");
        return 2;
    }

    // --- короткие формы (модель не нужна)
    if a.has("list-presets") {
        return list_presets(env, output);
    }
    if let Some(name) = a.value("delete-preset") {
        return delete_preset(env, name, output);
    }
    if a.has("show-key") {
        return show_key(env, output);
    }
    if a.has("status") {
        return status::run(env, &["--output".into(), output.into()]);
    }
    if a.has("stop") {
        return stop(env);
    }

    // --- пресет как база, флаги командной строки важнее
    let preset_name = a.value("preset").map(str::to_string);
    let preset = match &preset_name {
        Some(n) => match presets::load(env, n) {
            Ok(v) => Some(v),
            Err(e) => {
                out::err(&e);
                return 2;
            }
        },
        None => None,
    };

    let l = match resolve(env, &a, preset.as_ref(), &preset_name) {
        Ok(l) => l,
        Err((code, msg)) => {
            out::err(&msg);
            return code;
        }
    };

    // --- план: ничего не менять
    if a.has("plan") {
        return print_plan(env, &l, output);
    }

    let mut p = env.p.clone();
    p.models = l.models_dir.clone();

    // --- работающий сервер: те же параметры — ничего не делаем; другие — только с --restart
    let net0 = env.net();
    let url0 = format!("http://127.0.0.1:{}", net0.port);
    let running = proc::health_ok(&url0, Duration::from_secs(1), "");
    let net_flags = l.access.is_some() || l.port.is_some() || l.key.is_some();
    if running {
        if !a.has("restart") {
            if !net_flags && same_params(&p, &l) {
                out::msg(&format!(
                    "сервер уже работает с этими параметрами: {url0}",
                ));
                return 0;
            }
            out::err(
                "сервер уже работает с другими параметрами — добавьте --restart \
                 (перезапуск прервёт ответы текущих запросов) или остановите: basalt launch --stop",
            );
            return 1;
        }
        let (ok, msg) = server::stop_server(&env.app, &env.p, 20, 5);
        if !ok {
            out::err(&msg);
            return 1;
        }
        out::msg(&format!("предыдущий сервер остановлен: {msg}"));
    }

    // --- закачка, если модели нет
    if !l.installed {
        if !a.has("yes")
            && !out::confirm(&format!(
                "скачать {} ({}) в {}?",
                l.file,
                out::human_bytes(l.bytes),
                l.models_dir.display()
            ))
        {
            out::msg("отменено");
            return 1;
        }
        if let Err(e) = download_wait(env, &l.file, &l.models_dir) {
            out::err(&e);
            return 1;
        }
    }

    // --- сеть и ключ (та же карточка API, что у панели); settings перечитываем
    // в локальный снимок: env — общий, его не меняем
    let mut st = env.st.clone();
    if net_flags {
        let mode = l.access.clone().unwrap_or_else(|| net0.mode.clone());
        let port = l.port.unwrap_or(net0.port as i64);
        let mut body = json!({"mode": mode, "port": port});
        if let Some((action, value)) = &l.key {
            match action.as_str() {
                "regen" => body["key"] = json!("regen"),
                "off" => body["key"] = json!("off"),
                "set" => {
                    body["key"] = json!("set");
                    body["key_value"] = json!(value.clone().unwrap_or_default());
                }
                _ => {}
            }
        }
        // «--access lan» без явного флага ключа: включаем ключ, как обещают
        // help («LAN требует ключ») и мастер — LAN-сервер без ключа небезопасен
        if body["mode"] == "lan" && l.key.is_none() && net0.key.is_empty() {
            body["key"] = json!("on");
        }
        let v = config::net_action(&env.app, &env.p, &body);
        if v.get("ok").and_then(|x| x.as_bool()) != Some(true) {
            out::err(v.get("message").and_then(|m| m.as_str()).unwrap_or("настройки сети не применены"));
            return 1;
        }
        st = settings::load(&env.p.settings);
        out::msg(v.get("message").and_then(|m| m.as_str()).unwrap_or("настройки сети применены"));
        if let Some(k) = v.get("key").and_then(|k| k.as_str()) {
            out::msg(&format!("новый API-ключ: {k}"));
        }
    }

    // --- конфиг запуска (тот же путь, что карточка «Запуск» панели)
    let body = plan::launch_body(&l.file, l.ctx, l.kv.as_deref(), l.vision, &l.hr, None);
    let (ok, msg) = config::launch_config(&env.app, &p, &body);
    if !ok {
        out::err(&msg);
        return 1;
    }

    // --- запуск и ожидание готовности
    let (ok, msg) = server::start_server(&env.app, &env.p);
    if !ok {
        out::err(&msg);
        return 1;
    }
    let net = settings::net_settings(&st, &env.p.key);
    let url = format!("http://127.0.0.1:{}", net.port);
    let bearer = net.key.as_str();
    let t0 = Instant::now();
    let mut shown = 0u64;
    loop {
        if proc::health_ok(&url, Duration::from_millis(500), bearer) {
            break;
        }
        if t0.elapsed().as_secs() > 180 {
            out::err(&format!(
                "сервер не ответил на /health за 3 минуты — смотрите журнал: `basalt logs --follow`"
            ));
            return 1;
        }
        let s = t0.elapsed().as_secs();
        if s / 5 > shown {
            shown = s / 5;
            out::msg(&format!("ожидание сервера… {s} с"));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let secs = t0.elapsed().as_secs();
    out::msg(&format!(
        "{}: {url} ({} с)",
        tr(&env.lang, "сервер готов", "server ready"),
        secs
    ));
    out::msg(&format!("{}: {}", tr(&env.lang, "модель", "model"), l.file));
    out::msg(&format!(
        "{}: {}",
        tr(&env.lang, "ключ", "key"),
        if net.key.is_empty() {
            tr(&env.lang, "выключен", "off")
        } else {
            tr(&env.lang, "включён", "on")
        }
    ));
    out::msg(tr(
        &env.lang,
        "клиенты: basalt connect · монитор: basalt monitor · журнал: basalt logs --follow",
        "clients: basalt connect · monitor: basalt monitor · logs: basalt logs --follow",
    ));

    // --- пресет на сохранение
    if let Some(name) = a.value("save-preset") {
        let params = launch_to_preset(&l);
        match presets::save(env, name, &params) {
            Ok(path) => out::msg(&format!(
                "пресет «{name}» сохранён: {}",
                path.display()
            )),
            Err(e) => out::err(&e),
        }
    }

    if a.has("open") {
        window::open_browser(&url);
    }

    // --- монитор (экраны запуска и TUI — фаза 2; пока: справка)
    if !a.has("no-tui") {
        out::msg(tr(
            &env.lang,
            "монитор запускается: basalt monitor (в этом терминале)",
            "starting the monitor: basalt monitor (in this terminal)",
        ));
        return crate::monitor::run(env, &[]);
    }
    0
}

// ------------------------------------------------------------ разрешение

/// Собрать запуск из флагов и пресета. Ошибка: (код возврата, текст).
fn resolve(
    env: &Env,
    a: &args::Args,
    preset: Option<&Value>,
    preset_name: &Option<String>,
) -> Result<Launch, (i32, String)> {
    let pv = |k: &str| preset.and_then(|v| v.get(k));

    // модель: --model-path → --model/--family → пресет
    let (file, entry, installed) = if let Some(path) = a.value("model-path") {
        let pth = PathBuf::from(path);
        if !pth.is_file() {
            return Err((2, format!("--model-path: файл не найден: {}", pth.display())));
        }
        let name = pth
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        let same = pth.starts_with(&env.p.models)
            || match (pth.canonicalize(), env.p.models.canonicalize()) {
                (Ok(x), Ok(y)) => x == y,
                _ => false,
            };
        if !same {
            return Err((
                2,
                format!(
                    "--model-path: файл должен лежать в папке моделей ({}) — перенесите его туда или укажите --data-dir",
                    env.p.models.display()
                ),
            ));
        }
        (name, None, true)
    } else if let Some(name) = a.value("model").or_else(|| pv("file").and_then(|v| v.as_str())) {
        resolve_model(env, name, a.value("family"))?
    } else if let Some(f) = a.value("family") {
        resolve_family(env, f)?
    } else {
        return Err((
            2,
            format!(
                "укажите --model NAME или --family F — каталог: `basalt models list --catalog`{}",
                preset_name
                    .as_ref()
                    .map(|n| format!(" (пресет «{n}» не содержит модели)"))
                    .unwrap_or_default()
            ),
        ));
    };

    let models_dir = match a.value("data-dir") {
        Some(d) => expand_dir(d),
        None => env.p.models.clone(),
    };
    let bytes = if installed {
        std::fs::metadata(models_dir.join(&file)).map(|m| m.len()).unwrap_or(0)
    } else {
        entry
            .as_ref()
            .and_then(|e| e.get("bytes").and_then(|v| v.as_i64()))
            .unwrap_or(0)
            .max(0) as u64
    };

    // «auto» — как у модели/настроек сервера: значение не навязываем
    let ctx = match a.value("context").or_else(|| pv("context").and_then(|v| v.as_str())) {
        Some(s) if s.eq_ignore_ascii_case("auto") => None,
        Some(s) => match plan::parse_context(s) {
            Ok(v) => Some(v),
            Err(e) => return Err((2, e)),
        },
        None => None,
    };
    let kv = a
        .value("kv")
        .or_else(|| pv("kv").and_then(|v| v.as_str()))
        .filter(|s| !s.eq_ignore_ascii_case("auto"))
        .map(str::to_string);
    if let Some(k) = &kv {
        if let Err(e) = plan::check_kv(k) {
            return Err((2, e));
        }
    }
    // vision: старый мастер сохранял в пресет bool — принимаем обе формы
    let vision = match a
        .value("vision")
        .or_else(|| pv("vision").and_then(|v| match v {
            Value::Bool(true) => Some("on"),
            Value::Bool(false) => Some("off"),
            Value::String(s) => Some(s.as_str()),
            _ => None,
        }))
    {
        Some(s) => match plan::parse_vision(s) {
            Ok(v) => Some(v),
            Err(e) => return Err((2, e)),
        },
        None => None,
    };
    let vram_mode = a
        .value("vram")
        .or_else(|| pv("vram").and_then(|v| v.as_str()))
        .unwrap_or("full")
        .to_string();
    let hr = match plan::headroom(&vram_mode) {
        Ok(h) => h,
        Err(e) => return Err((2, e)),
    };
    let access = a
        .value("access")
        .or_else(|| pv("access").and_then(|v| v.as_str()))
        .map(str::to_string);
    if let Some(m) = &access {
        if m != "local" && m != "lan" {
            return Err((2, format!("--access: «{m}» — ожидается local или lan")));
        }
    }
    let port = match a.num("port").map_err(|e| (2, e))? {
        Some(n) => Some(n),
        None => pv("port").and_then(|v| v.as_i64()),
    };
    if let Some(n) = port {
        if !(1024..=65535).contains(&n) {
            return Err((2, format!("--port: {n} — ожидается число 1024–65535")));
        }
    }
    let key = if a.has("new-key") {
        Some(("regen".to_string(), None))
    } else if a.has("no-api-key") {
        Some(("off".to_string(), None))
    } else if let Some(k) = a.value("api-key") {
        Some(("set".to_string(), Some(k.to_string())))
    } else if let Some(name) = a.value("api-key-env") {
        match std::env::var(name) {
            Ok(v) => Some(("set".to_string(), Some(v))),
            Err(_) => {
                return Err((2, format!("--api-key-env: переменная окружения «{name}» пуста или не задана")))
            }
        }
    } else {
        None
    };
    Ok(Launch {
        file,
        bytes,
        installed,
        ctx,
        kv,
        vision,
        vram_mode,
        hr,
        access,
        port,
        key,
        models_dir,
    })
}

fn expand_dir(raw: &str) -> PathBuf {
    let p = raw.trim();
    if let Some(rest) = p.strip_prefix("~/") {
        paths::home().join(rest)
    } else if p == "~" {
        paths::home()
    } else {
        PathBuf::from(p)
    }
}

/// Найти модель по имени: точное совпадение (сначала установленные), затем
/// уникальная подстрока по каталогу и установленным.
fn resolve_model(env: &Env, name: &str, family: Option<&str>) -> Result<(String, Option<Value>, bool), (i32, String)> {
    let n = name.to_lowercase();
    let family = family.map(str::to_lowercase);
    let installed: Vec<String> = list_installed(env);
    // 1) точное совпадение
    if let Some(f) = installed.iter().find(|f| f.to_lowercase() == n) {
        return Ok((f.clone(), None, true));
    }
    let entries = catalog_entries(env);
    let mut hits: Vec<(String, Option<Value>)> = Vec::new();
    for e in &entries {
        let file = entry_file(e);
        let family_ok = family.is_none()
            || e.get("family").and_then(|v| v.as_str()).map(str::to_lowercase).as_deref() == family.as_deref()
            || e.get("base").and_then(|v| v.as_str()).map(str::to_lowercase).as_deref() == family.as_deref();
        if !family_ok {
            continue;
        }
        if file.to_lowercase() == n || file.to_lowercase().contains(&n) {
            hits.push((file, Some(e.clone())));
        }
    }
    // установленные без записи в каталоге
    for f in &installed {
        if f.to_lowercase().contains(&n) && !hits.iter().any(|(h, _)| h == f) {
            hits.push((f.clone(), None));
        }
    }
    if hits.len() == 1 {
        let (file, entry) = hits.remove(0);
        let installed = installed.iter().any(|f| *f == file);
        return Ok((file, entry, installed));
    }
    if hits.len() > 1 {
        let list: Vec<String> = hits.iter().take(8).map(|(f, _)| f.clone()).collect();
        return Err((
            2,
            format!(
                "«{name}» подходит несколько пакам: {} — уточните имя полностью",
                list.join(", ")
            ),
        ));
    }
    // ничего: подсказать ближайшие
    let near: Vec<String> = entries
        .iter()
        .filter(|e| {
            family.is_none()
                || e.get("family")
                    .and_then(|v| v.as_str())
                    .map(str::to_lowercase)
                    .as_deref()
                    == family.as_deref()
        })
        .take(5)
        .map(|e| entry_file(e))
        .chain(installed.iter().take(5).cloned())
        .collect();
    Err((
        2,
        format!(
            "модель «{name}» не найдена{} — ближайшие: {}",
            if family.is_some() { " в этой семье" } else { "" },
            if near.is_empty() {
                "`basalt models list --catalog` покажет каталог".to_string()
            } else {
                near.join(", ")
            }
        ),
    ))
}

/// Только семья: один установленный пак этой семьи или один пак каталога.
fn resolve_family(env: &Env, family: &str) -> Result<(String, Option<Value>, bool), (i32, String)> {
    let f = family.to_lowercase();
    let entries = catalog_entries(env);
    let fam: Vec<&Value> = entries
        .iter()
        .filter(|e| {
            e.get("family").and_then(|v| v.as_str()).map(|x| x.to_lowercase()) == Some(f.clone())
                || e.get("base").and_then(|v| v.as_str()).map(|x| x.to_lowercase()) == Some(f.clone())
        })
        .collect();
    let installed = list_installed(env);
    let mut installed_fam: Vec<String> = installed
        .iter()
        .filter(|name| {
            let (fam, _) = basalt_manager_panel::community::infer_pack_family(name);
            fam.to_lowercase() == f
        })
        .cloned()
        .collect();
    if installed_fam.len() == 1 {
        return Ok((installed_fam.remove(0), None, true));
    }
    if fam.len() == 1 {
        return Ok((entry_file(fam[0]), Some(fam[0].clone()), false));
    }
    let names: Vec<String> = fam.iter().map(|e| entry_file(e)).take(8).collect();
    Err((
        2,
        format!(
            "семья «{family}»: паков {}, установленных {}, — уточните --model (список: {})",
            fam.len(),
            installed_fam.len(),
            if names.is_empty() { "basalt models list --catalog".into() } else { names.join(", ") }
        ),
    ))
}

fn list_installed(env: &Env) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&env.p.models) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".basalt") && e.path().is_file() {
                out.push(name);
            }
        }
    }
    out.sort();
    out
}

fn catalog_entries(env: &Env) -> Vec<Value> {
    let mut v = config::catalog_entries();
    v.extend(config::added_entries());
    let _ = env;
    v
}

fn entry_file(e: &Value) -> String {
    e.get("save_as")
        .or_else(|| e.get("file"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

// ------------------------------------------------------------ короткие формы

fn list_presets(env: &Env, output: &str) -> i32 {
    let list = presets::list(env);
    if output == "json" {
        let v: Vec<Value> = list
            .iter()
            .map(|(name, params)| {
                let mut o = params.clone();
                o["name"] = json!(name);
                o
            })
            .collect();
        out::json(&json!({"presets": v}));
        return 0;
    }
    if list.is_empty() {
        out::msg(tr(
            &env.lang,
            "пресетов нет — сохраните: basalt launch --save-preset NAME …",
            "no presets yet — save one: basalt launch --save-preset NAME …",
        ));
        return 0;
    }
    let rows: Vec<Vec<String>> = list
        .iter()
        .map(|(name, p)| {
            let g = |k: &str| p.get(k).and_then(|v| v.as_str()).unwrap_or("—").to_string();
            vec![
                name.clone(),
                g("file"),
                g("context"),
                g("kv"),
                g("vram"),
                g("access"),
            ]
        })
        .collect();
    out::msg(&out::table(&["пресет", "модель", "контекст", "kv", "vram", "доступ"], &rows));
    0
}

fn delete_preset(env: &Env, name: &str, output: &str) -> i32 {
    match presets::delete(env, name) {
        Ok(()) => {
            if output == "json" {
                out::json(&json!({"deleted": name}));
            } else {
                out::msg(&format!("пресет «{name}» удалён"));
            }
            0
        }
        Err(e) => {
            out::err(&e);
            1
        }
    }
}

fn show_key(env: &Env, output: &str) -> i32 {
    let net = env.net();
    if output == "json" {
        out::json(&json!({"key": if net.key.is_empty() { Value::Null } else { json!(net.key) }}));
    } else if net.key.is_empty() {
        out::msg(tr(&env.lang, "API-ключ выключен", "API key is off"));
    } else {
        out::msg(&format!("API-ключ: {}", net.key));
    }
    0
}

fn stop(env: &Env) -> i32 {
    let (ok, msg) = server::stop_server(&env.app, &env.p, 20, 5);
    out::msg(&msg);
    if ok {
        0
    } else {
        1
    }
}

// ------------------------------------------------------------ план и запуск

fn launch_to_preset(l: &Launch) -> Value {
    let mut v = json!({
        "file": l.file,
        "vram": l.vram_mode,
    });
    if let Some(c) = l.ctx {
        v["context"] = json!(basalt_manager_panel::config::fmt_ctx(c));
    }
    if let Some(k) = &l.kv {
        v["kv"] = json!(k);
    }
    if let Some(vis) = l.vision {
        v["vision"] = json!(if vis { "on" } else { "off" });
    }
    if let Some(m) = &l.access {
        v["access"] = json!(m);
    }
    if let Some(p) = l.port {
        v["port"] = json!(p);
    }
    v
}

/// Те же ли параметры, что у работающего сервера (для «уже работает»).
fn same_params(p: &paths::Paths, l: &Launch) -> bool {
    let cfg = paths::read_json(&p.config);
    let list = cfg.get("models").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let Some(m) = list.iter().find(|e| {
        std::path::Path::new(e.get("model").and_then(|v| v.as_str()).unwrap_or(""))
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .as_deref()
            == Some(l.file.as_str())
    }) else {
        return false;
    };
    let cur_ctx = m.get("max-context").and_then(|v| v.as_i64());
    let cur_kv = m.get("kv").and_then(|v| v.as_str());
    let cur_vision = m.get("vision").and_then(|v| v.as_str());
    let eng = cfg.get("engine");
    let cur_reserve = eng
        .and_then(|e| e.get("vram-reserve-mib"))
        .and_then(|v| v.as_i64());
    let cur_ram = eng
        .and_then(|e| e.get("ram-reserve-mib"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let cur_workers = eng
        .and_then(|e| e.get("pool-workers"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    l.ctx.map_or(true, |c| cur_ctx == Some(c))
        && l.kv.as_ref().map_or(true, |k| cur_kv == Some(k.as_str()))
        && l.vision.map_or(true, |v| match (v, cur_vision) {
            (true, Some("dynamic")) | (false, Some("off")) => true,
            _ => false,
        })
        && cur_reserve == Some(l.hr.vram_reserve_mib)
        && cur_ram == l.hr.ram_reserve_mib
        && cur_workers == l.hr.pool_workers
}

fn print_plan(env: &Env, l: &Launch, output: &str) -> i32 {
    let net = env.net();
    let mem = hw::read_meminfo();
    let gpu = hw::gpu_info();
    let fits = l.bytes <= mem.0 + gpu.mem_total.unwrap_or(0);
    // «перезапуск нужен» — только если сервер работает С ДРУГИМИ параметрами
    let running_now = proc::health_ok(
        &format!("http://127.0.0.1:{}", net.port),
        Duration::from_millis(300),
        &net.key,
    );
    let net_flags = l.access.is_some() || l.port.is_some() || l.key.is_some();
    let same = running_now && !net_flags && same_params(&env.p, l);
    let needs_restart = running_now && !same;
    let v = json!({
        "file": l.file,
        "bytes": l.bytes,
        "human": out::human_bytes(l.bytes),
        "installed": l.installed,
        "context": l.ctx,
        "kv": l.kv.clone().unwrap_or_else(|| "nvfp4".into()),
        "vision": l.vision,
        "vram": l.vram_mode,
        "vram_reserve_mib": l.hr.vram_reserve_mib,
        "ram_reserve_mib": l.hr.ram_reserve_mib,
        "pool_workers": l.hr.pool_workers,
        "access": l.access.clone().unwrap_or_else(|| net.mode.clone()),
        "port": l.port.unwrap_or(net.port as i64),
        "key": match &l.key {
            Some((act, _)) => act.clone(),
            None => if net.key.is_empty() { "off".into() } else { "keep".into() },
        },
        "fits_memory": fits,
        "would_download": !l.installed,
        "running": running_now,
        "same_params": same,
        "restart_needed": needs_restart,
    });
    if output == "json" {
        out::json(&v);
        return 0;
    }
    let lang = env.lang.as_str();
    out::msg(&format!(
        "{}: {} · {} · {}",
        tr(lang, "План запуска", "Launch plan"),
        l.file,
        out::human_bytes(l.bytes),
        if l.installed {
            tr(lang, "установлена", "installed")
        } else {
            tr(lang, "будет скачана", "will be downloaded")
        }
    ));
    out::msg(&format!(
        "{}: {} — {} ({})",
        tr(lang, "память пака", "pack memory"),
        tr(lang, "оценка", "estimate"),
        if fits {
            tr(lang, "помещается в память этого ПК", "fits this PC's memory")
        } else {
            tr(lang, "поместится на диск, но работать будет очень медленно — эксперты с SSD", "fits on disk but runs very slow — experts will be read from SSD")
        },
        format!(
            "{} {}",
            out::human_bytes(mem.0),
            tr(lang, "ОЗУ", "RAM")
        )
    ));
    let ctx_s = match l.ctx {
        Some(c) => basalt_manager_panel::config::fmt_ctx(c),
        None => tr(lang, "по умолчанию у модели", "the model's default").to_string(),
    };
    let vis_s = match l.vision {
        Some(true) => tr(lang, "вкл", "on"),
        Some(false) => tr(lang, "выкл", "off"),
        None => tr(lang, "как у модели", "the model's own"),
    };
    out::msg(&format!(
        "{}: {ctx_s} · kv {} · {} {vis_s} · {} VRAM: {} MiB · {} ОЗУ: {} MiB · {} {}",
        tr(lang, "параметры", "settings"),
        l.kv.clone().unwrap_or_else(|| "nvfp4".into()),
        tr(lang, "видение", "vision"),
        tr(lang, "резерв", "reserve"),
        l.hr.vram_reserve_mib,
        tr(lang, "резерв", "reserve"),
        l.hr.ram_reserve_mib,
        tr(lang, "потоков", "threads"),
        l.hr.pool_workers,
    ));
    let url = format!(
        "http://127.0.0.1:{}",
        l.port.unwrap_or(net.port as i64)
    );
    out::msg(&format!(
        "{}: {url} · {} · {}: {}",
        tr(lang, "доступ", "access"),
        if l.access.as_deref() == Some("lan") || (l.access.is_none() && net.mode == "lan") {
            tr(lang, "домашняя сеть", "home network")
        } else {
            tr(lang, "только этот ПК", "this PC only")
        },
        tr(lang, "ключ", "key"),
        match &l.key {
            Some((act, _)) => act.clone(),
            None => if net.key.is_empty() {
                tr(lang, "выключен", "off").to_string()
            } else {
                tr(lang, "включён (оставим)", "on (keep)").to_string()
            },
        }
    ));
    if running_now {
        if same {
            out::msg(tr(lang,
                "сервер уже работает с этими параметрами — запуск ничего не изменит",
                "the server is already running with these settings — launch changes nothing"));
        } else {
            out::msg(tr(lang,
                "сервер сейчас работает с другими параметрами — запуск потребует --restart",
                "the server is running with different settings — the launch will need --restart"));
        }
    }
    0
}

/// Дождаться закачки: тот же воркер, что у панели (dl.rs), прогресс — строкой.
/// Публично crate-у: `basalt download` использует тот же цикл.
pub(crate) fn download_wait(env: &Env, file: &str, models_dir: &std::path::Path) -> Result<(), String> {
    let (ok, msg) = dl::start_download(&env.app, file);
    if !ok {
        return Err(msg);
    }
    let mut prog = out::Progress::new(28);
    let mut last_got: u64 = 0;
    let mut stall = Instant::now();
    loop {
        let rows = dl::dl_rows(&env.app);
        let row = rows
            .as_array()
            .and_then(|arr| arr.iter().find(|r| r.get("file").and_then(|f| f.as_str()) == Some(file)));
        match row {
            None => {
                // строки нет — закачка завершилась и строку убрали; проверяем файл
                prog.finish();
                if models_dir.join(file).is_file() {
                    return Ok(());
                }
                return Err(format!("закачка {file} закончилась, но файл не найден в папке моделей"));
            }
            Some(r) => {
                let got = r.get("got").and_then(|v| v.as_u64()).unwrap_or(0);
                let total = r.get("total").and_then(|v| v.as_u64()).unwrap_or(0);
                let rate = r.get("rate").and_then(|v| v.as_f64()).unwrap_or(0.0);
                if got > last_got {
                    last_got = got;
                    stall = Instant::now();
                }
                // пауза — не простой: таймер простоя сбрасывается
                if r.get("paused").and_then(|v| v.as_bool()) == Some(true) {
                    stall = Instant::now();
                }
                prog.draw(got, total, rate);
                if r.get("done").and_then(|v| v.as_bool()) == Some(true) {
                    prog.finish();
                    return Ok(());
                }
                if r.get("cancelled").and_then(|v| v.as_bool()) == Some(true) {
                    prog.finish();
                    return Err("закачка отменена".into());
                }
                if let Some(e) = r.get("error").and_then(|v| v.as_str()) {
                    prog.finish();
                    return Err(e.to_string());
                }
                if stall.elapsed().as_secs() > 600 {
                    prog.finish();
                    return Err(format!("закачка {file} стоит более 10 минут — проверьте сеть (`basalt downloads list`)"));
                }
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}