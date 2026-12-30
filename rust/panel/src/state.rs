//! Снимок состояния для страницы (`state()` Python-версии).
//!
//! Порядок ключей и имена совпадают с Python дословно: `serde_json` с
//! `preserve_order` пишет их в том же порядке, поэтому снимки можно сравнивать
//! и по смыслу, и побайтово. Порядок вычисления тоже тот же — часть полей
//! зависит от предыдущих (форк подставляет репозиторий в карточку обновления).
//!
//! Ни одна ветка не паникует: где Python обёрнут в `try/except` и оставляет
//! пустое значение, здесь тот же фолбэк. Разделы, которые делает следующая
//! партия (клиенты, хранилище версий, загрузка моделей), отдают те же
//! стартовые значения, что у Python до первой сетевой проверки.

use crate::{assets, dl, fmt, fork, hw, manager, models, paths, proc, settings, sha, update, versions, window};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

pub const MANAGER_VERSION: &str = "2.0";
pub const MANAGER_REPO: &str = "MoonHunterVIP/basalt-manager";
pub const NET_HOST_LOCAL: &str = "127.0.0.1";
/// Байт в MiB — делить удобнее одной константой, чем сдвигом float.
const MIB: f64 = 1_048_576.0;

/// Значения контекста на карточке запуска.
pub const CTX_STEPS: [i64; 9] =
    [8192, 32768, 65536, 131072, 204800, 262144, 393216, 524288, 1048576];

/// Реестр сервера, запущенного этим экземпляром панели (Python: `_SERVER`).
/// При выходе менеджера останавливается ТОЛЬКО он: усыновлённый внешний
/// сервер принадлежит терминалу пользователя и переживает закрытие панели.
#[derive(Default)]
pub struct ServerReg {
    pub pid: Option<i32>,
    /// Группа запущенного сервера: при остановке сверяемся, что она всё ещё наша.
    pub pgid: Option<i32>,
}

/// СколькоMiB занимает процесс движка в VRAM и остальные редкие опросы живут в
/// `proc.rs` (свои кэши); здесь — только то, что нужно на каждый тик.
pub struct App {
    pub cpu_prev: Mutex<Option<hw::CpuSnap>>,
    pub cpu_model: Mutex<Option<String>>,
    pub disk_prev: Mutex<Option<hw::DiskSnap>>,
    /// Фиксация языка флагом `--lang` (установщик задаёт язык до запуска).
    pub lang_override: Option<String>,
    pub server: Mutex<ServerReg>,
    /// Закачки моделей (Python: глобальный DL + DL_LOCK).
    pub dl: Mutex<dl::DlStore>,
    /// Проверка актуальности паков (Python: глобальный MU + MU_LOCK).
    pub mu: Mutex<dl::MuState>,
    /// Обновление движка (Python: глобальный UPD + UPD_LOCK, раздел 9).
    pub upd: Mutex<update::UpdState>,
    /// Операции с хранилищем версий (Python: глобальный VER + VER_LOCK, раздел 9b).
    pub ver: Mutex<versions::VerState>,
    /// Обновление самой панели (Python: глобальный MUPD + MUPD_LOCK, раздел 9b2).
    pub mupd: Mutex<manager::MupdState>,
    /// Перенос моделей (Python: глобальный MOVES + MOVES_LOCK, раздел 4b).
    pub moves: Mutex<paths::MovesState>,
}

impl App {
    pub fn new(lang_override: Option<String>) -> App {
        App {
            cpu_prev: Mutex::new(None),
            cpu_model: Mutex::new(None),
            disk_prev: Mutex::new(None),
            lang_override,
            server: Mutex::new(ServerReg::default()),
            dl: Mutex::new(dl::DlStore::default()),
            mu: Mutex::new(dl::MuState::default()),
            upd: Mutex::new(update::UpdState::default()),
            ver: Mutex::new(versions::VerState::default()),
            mupd: Mutex::new(manager::MupdState::default()),
            moves: Mutex::new(paths::MovesState::default()),
        }
    }
}

/// Текущий язык: `--lang` → настройка `ui_lang` → ru (Python: `current_lang`).
pub(crate) fn current_lang(app: &App, st: &Value) -> String {
    settings::current_lang(st, app.lang_override.as_deref())
}

/// Значения контекста для списка и рекомендация под это железо (Python:
/// `ctx_advice`). Бюджет — сколько MiB можно отдать под KV-кэш.
#[allow(clippy::too_many_arguments)]
pub(crate) fn ctx_advice(
    mi: &Value,
    vram_total_mib: Option<i64>,
    ram_free_mib: i64,
    reserve_mib: i64,
    kv: &str,
    cur_ctx: i64,
    loaded: bool,
    engine_mib: Option<i64>,
) -> Value {
    let mmax = mi.get("max_context").and_then(|v| v.as_i64());
    let mut options: Vec<i64> = CTX_STEPS.iter().copied().filter(|v| mmax.map(|m| *v <= m).unwrap_or(true)).collect();
    if cur_ctx != 0 && !options.contains(&cur_ctx) {
        options.push(cur_ctx);
        options.sort();
    }

    let bpt = mi.get("kv_bpt").and_then(|k| k.get(kv)).and_then(|v| v.as_f64());
    let engine = if loaded { engine_mib } else { None };
    let mut weights: Option<f64> = None;
    if let Some(e) = engine {
        let kv_mib = match bpt {
            Some(b) if cur_ctx != 0 => b * cur_ctx as f64 / MIB,
            _ => 0.0,
        };
        weights = Some(((e as f64) - kv_mib).max(0.0));
    } else if let Some(v) = vram_total_mib {
        weights = Some(v as f64 * 0.85);
    }

    let mut budget: Option<f64> = None;
    let mut basis: Option<&str> = None;
    if let (Some(w), Some(v)) = (weights, vram_total_mib) {
        budget = Some((v as f64 - reserve_mib as f64 - w).max(0.0));
        basis = Some("vram");
    } else if ram_free_mib > 0 {
        budget = Some(ram_free_mib as f64 * 0.5);
        basis = Some("ram");
    }

    let mut recommend: Option<i64> = None;
    if let (Some(b), Some(bpt)) = (budget, bpt) {
        let fits: Vec<i64> = options.iter().copied().filter(|v| bpt * *v as f64 / MIB <= b).collect();
        recommend = if fits.is_empty() {
            options.iter().copied().min()
        } else {
            fits.iter().copied().max()
        };
    }

    json!({
        "options": options,
        "model_max": mmax,
        "reserve": reserve_mib,
        "vram_total_mib": vram_total_mib,
        "ram_free_mib": ram_free_mib,
        "engine_mib": engine,
        "budget_mib": budget.map(fmt::num),
        "basis": basis,
        "recommend": recommend,
        // байт на токен KV по каждому формату — карточка считает, сколько
        // памяти добавляет выбранный контекст («≈ +3.0 ГБ под KV-кэш»)
        "kv_bpt": bpt,
        "kv_bpt_map": mi.get("kv_bpt").cloned().unwrap_or(Value::Null),
    })
}

/// Короткое имя лончера для сообщений («run.sh» и т.п.).
pub(crate) fn launcher_desc(p: &paths::Paths) -> String {
    #[cfg(windows)]
    {
        // Python: cmd[0] == "cmd" → имя run.bat/run.cmd; иначе bin\basalt.exe
        for name in ["run.bat", "run.cmd"] {
            if p.engine.join(name).exists() {
                return name.to_string();
            }
        }
        if p.bin.join("basalt.exe").exists() {
            return "basalt.exe".to_string();
        }
        return "лаунчер не найден".to_string();
    }
    #[cfg(unix)]
    {
        if p.run.exists() {
            return p.run.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        }
        for exe in ["basalt", "basalt.exe"] {
            if p.bin.join(exe).exists() {
                return exe.to_string();
            }
        }
        "лаунчер не найден".to_string()
    }
}

/// Лог-хвост: читаем только последние `limit` байт (лог может быть мегабайтным).
/// Если хвост отрезан от середины — первая (неполная) строка отбрасывается.
pub fn log_tail(log: &Path, limit: usize) -> String {
    let (buf, truncated) = match fs::File::open(log) {
        Ok(mut f) => {
            use std::io::{Read, Seek, SeekFrom};
            let size = f.seek(SeekFrom::End(0)).unwrap_or(0);
            let start = size.saturating_sub(limit as u64);
            let _ = f.seek(SeekFrom::Start(start));
            let mut buf = Vec::new();
            let _ = f.read_to_end(&mut buf);
            (buf, start > 0)
        }
        Err(_) => return String::new(),
    };
    let mut text = String::from_utf8_lossy(&buf).to_string();
    if truncated {
        match text.find('\n') {
            Some(pos) => text = text[pos + 1..].to_string(),
            None => text.clear(),
        }
    }
    text
}

/// Хвост журнала: последние `limit` строк. В отличие от [`log_tail`] (который
/// режет по БАЙТАМ и годится для панельного `/state` с большим запасом), эта
/// функция читает с конца файла последние `CHUNK` байт, отбрасывает первую
/// (возможно, обрезанную) строку и отдаёт последние `limit` целых строк.
/// Нужна терминалу: `basalt logs` и вид «журнал» монитора показывают строки.
pub fn log_tail_lines(log: &Path, limit: usize) -> String {
    const CHUNK: u64 = 128 * 1024;
    let Ok(mut f) = fs::File::open(log) else {
        return String::new();
    };
    use std::io::{Read, Seek, SeekFrom};
    let size = f.seek(SeekFrom::End(0)).unwrap_or(0);
    let start = size.saturating_sub(CHUNK);
    let _ = f.seek(SeekFrom::Start(start));
    let mut buf = Vec::new();
    let _ = f.read_to_end(&mut buf);
    let mut text = String::from_utf8_lossy(&buf).into_owned();
    // Читали не с начала файла — первая строка может быть обрывком длинной
    // строки: отбрасываем её до первого перевода строки
    if start > 0 {
        match text.find('\n') {
            Some(pos) => text = text[pos + 1..].to_string(),
            None => return String::new(),
        }
    }
    let lines: Vec<&str> = text.lines().collect();
    let from = lines.len().saturating_sub(limit);
    let out = lines[from..].join("\n");
    if out.is_empty() { out } else { format!("{out}\n") }
}

/// Что делать при закрытии нативного окна: «tray» (по умолчанию) или «quit».
pub(crate) fn window_close_mode(st: &Value) -> &'static str {
    match st.get("window_close").and_then(|v| v.as_str()).unwrap_or("").trim().to_lowercase().as_str() {
        "quit" => "quit",
        _ => "tray",
    }
}

/// Ярлык уже стоит в меню приложений / «Пуск» (Python: `desktop_installed`).
fn desktop_installed() -> bool {
    #[cfg(windows)]
    {
        return crate::shortcut::windows_lnk().exists();
    }
    #[cfg(unix)]
    {
        crate::shortcut::desktop_file_any().is_some()
    }
}

/// Снимок для страницы. `lang` — язык каталога/единиц из `?lang=`, иначе текущий.
pub fn snapshot(app: &App, lang: Option<&str>) -> Value {
    let root = paths::state_dir();
    let st0 = settings::load(&root.join("settings.json"));
    let p = paths::Paths::new(&st0);
    p.ensure();
    let st = settings::load(&p.settings);
    let lang = lang.filter(|l| settings::is_lang(l)).map(|s| s.to_string()).unwrap_or_else(|| current_lang(app, &st));

    let net = settings::net_settings(&st, &p.key);
    let pid = proc::server_pid(&p);
    let running = pid.is_some();
    let config = paths::read_json(&p.config);
    let url = format!("http://{NET_HOST_LOCAL}:{}", settings::server_port(&config));
    let ready = running && proc::health_ok(&url, Duration::from_millis(1500), &net.key);

    let (ram_total, ram_free) = hw::read_meminfo();
    let (cpu_pct, snap) = {
        let prev = *app.cpu_prev.lock().unwrap_or_else(|e| e.into_inner());
        hw::cpu_percent(prev)
    };
    *app.cpu_prev.lock().unwrap_or_else(|e| e.into_inner()) = Some(snap);
    let cpu_model = {
        let mut cell = app.cpu_model.lock().unwrap_or_else(|e| e.into_inner());
        if cell.is_none() {
            *cell = Some(hw::cpu_model());
        }
        cell.clone().unwrap_or_default()
    };
    let gpu = hw::gpu_info();
    let target = if p.models.exists() { p.models.clone() } else { paths::state_dir() };
    let disk_prev = app
        .disk_prev
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let disk = hw::disk_stats(&target, disk_prev.as_ref());
    *app.disk_prev.lock().unwrap_or_else(|e| e.into_inner()) = Some(disk.snap);

    let models_list = config.get("models").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let m0 = models_list.first().cloned().unwrap_or(Value::Null);
    // Последняя запущенная модель: launch_config пишет её имя в settings.json
    // при запуске, и вкладка «Главная» подставляет её по умолчанию. Если она
    // не задана или удалена из конфига — фолбэк на первую запись (m0).
    let last_model = st.get("last_model").and_then(|v| v.as_str()).unwrap_or("").trim();
    let m_launch = if last_model.is_empty() {
        m0.clone()
    } else {
        models_list
            .iter()
            .find(|e| {
                Path::new(e.get("model").and_then(|v| v.as_str()).unwrap_or(""))
                    .file_name()
                    .map(|f| f.to_string_lossy().to_string())
                    .as_deref()
                    == Some(last_model)
            })
            .cloned()
            .unwrap_or_else(|| m0.clone())
    };
    let get_str = |v: &Value, key: &str| -> String {
        v.get(key)
            .map(|x| match x {
                Value::String(s) => s.clone(),
                Value::Null => String::new(),
                other => other.to_string(),
            })
            .unwrap_or_default()
    };
    let as_i64 = |v: &Value, key: &str| -> i64 {
        v.get(key)
            .map(|x| match x {
                Value::String(s) => s.trim().parse::<f64>().unwrap_or(0.0) as i64,
                Value::Number(n) => n.as_i64().unwrap_or_else(|| n.as_f64().unwrap_or(0.0) as i64),
                _ => 0,
            })
            .unwrap_or(0)
    };
    let engine_sec = config.get("engine").cloned().unwrap_or(Value::Null);
    let reserve = as_i64(&engine_sec, "vram-reserve-mib");
    let ram_reserve = as_i64(&engine_sec, "ram-reserve-mib");
    let pool_workers = as_i64(&engine_sec, "pool-workers");
    let cur_ctx = as_i64(&m_launch, "max-context");
    let kv_raw = get_str(&m_launch, "kv");
    let kv = if kv_raw.is_empty() { "nvfp4".to_string() } else { kv_raw };

    let gt = gpu.mem_total;
    let vram_mib = gt.map(|b| (b >> 20) as i64);
    let engine_mib = if running { proc::gpu_engine_mib(&p) } else { None };
    let mi = crate::config::model_info(&p, &config).unwrap_or(Value::Null);
    let advice = ctx_advice(
        &mi,
        vram_mib,
        (ram_free >> 20) as i64,
        reserve,
        &kv,
        cur_ctx,
        running,
        engine_mib,
    );
    // Строки закачек снимаем ДО списка файлов. Отмена сначала удаляет
    // недокачанный файл, потом помечает строку; если наоборот (installed
    // раньше dl), снимок может поймать рваный кадр отмены: строки уже нет, а
    // частичный файл в карточке ещё есть — «призрак» живёт в кэше снимка до
    // STATE_FRESH_S секунд (это ловил tests/rustdltest.py). При обратном
    // порядке возможен кадр «строка есть, файла уже нет», но активная строка
    // сама гасит предупреждение в карточке — интерфейс остаётся честным.
    let dl_rows = dl::dl_rows(app);
    // Установленные модели (подняты наверх: нужны и для совета по моделям, и в
    // раздел «models» снимка).
    let installed_list = models::installed(app, &p, &config, &lang);
    // Совет карточки «Запуск» по КАЖДОЙ модели: список контекста и рекомендация
    // строятся из физического предела (max_context) и kv самой модели, а не из
    // первой записи конфига. Старый баг: при переключении на Qwen3.8-FN
    // (потолок 262K) в списке контекста висели размеры Qwen4 до 1M. UI берёт
    // advice выбранной модели по имени файла (launch.advice_by_model).
    let running_name = installed_list
        .iter()
        .find(|m| m.get("running").and_then(|v| v.as_bool()).unwrap_or(false))
        .and_then(|m| m.get("name").and_then(|v| v.as_str()))
        .map(|s| s.to_string());
    let mut advice_by_model = serde_json::Map::new();
    for m in &installed_list {
        let Some(name) = m.get("name").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) else {
            continue;
        };
        let mi_m = crate::config::model_probe_cached(&p.models.join(name));
        let kv_m = m
            .get("kv")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("nvfp4")
            .to_string();
        let ctx_m = m.get("ctx").and_then(|v| v.as_i64()).unwrap_or(0);
        let is_loaded = running_name.as_deref() == Some(name);
        let mut adv = ctx_advice(
            &mi_m,
            vram_mib,
            (ram_free >> 20) as i64,
            reserve,
            &kv_m,
            ctx_m,
            is_loaded,
            if is_loaded { engine_mib } else { None },
        );
        // KV-форматы, доступные этой модели (движок строги по семействам):
        // карточка «Запуск» фильтрует сегмент KV по этому списку
        let kv_opts: Vec<&str> = match crate::config::kv_supported(name) {
            Some(v) => v.to_vec(),
            None => crate::config::KV_BITS.iter().map(|(k, _)| *k).collect(),
        };
        adv["kv_options"] = json!(kv_opts);
        advice_by_model.insert(name.to_string(), adv);
    }

    // нужен ли перезапуск сервера: снимок сети на момент запуска vs текущий
    let snap_net = paths::read_json(&p.net_at_start);
    let restart_needed = running
        && snap_net.as_object().map(|o| !o.is_empty()).unwrap_or(false)
        && (snap_net.get("mode").and_then(|v| v.as_str()).unwrap_or("") != net.mode
            || snap_net.get("port").and_then(|v| v.as_i64()).unwrap_or(0) != net.port as i64
            || snap_net.get("key_sha").and_then(|v| v.as_str()).unwrap_or("") != sha::key_sha(&net.key));

    let gf = fork::gpu_fork(&p, &st, false);
    let ip = hw::lan_ip();

    // Разделы, которые наполняют следующие партии. Закачки и проверка паков
    // (партия 4) живут в App.dl/App.mu; хранилище версий и конфиги клиентов —
    // партии 5-6, до них отдают те же стартовые значения, что у Python до
    // первой сетевой операции.
    let models_updates = dl::update_state(app, &lang);
    // Обновление движка (партия 5): состояние UPD + available + auto_check +
    // подстановка форка из gpu_fork (Python: state())
    let upd = update::update_state(app, &gf, &st);

    // Хранилище версий движка (партия 5b): что лежит на диске (только форк
    // этой видеокарты) и ход текущей операции с версиями
    let versions = versions::store_snapshot(app, &p, &gf);

    let engine = engine_stats(&p, &st);
    // Обновление самой панели (партия 5d): состояние MUPD + доступность +
    // подсказка режима (Python: manager_update_state())
    let manager_update = manager::update_state(app, &st);
    // Перенос моделей (партия 5e): состояние MOVES как есть (Python: dict(MOVES))
    let moves = {
        let m = app.moves.lock().unwrap_or_else(|e| e.into_inner());
        json!({"active": m.active, "dir": m.dir, "done_files": m.done_files,
               "total_files": m.total_files, "got": m.got, "total": m.total,
               "error": m.error, "message": m.message})
    };

    let file_name = get_str(&m_launch, "model");
    let launch_file = Path::new(&file_name).file_name().map(|s| s.to_string_lossy().to_string());
    let alias = m_launch.get("alias").cloned().unwrap_or(Value::Null);

    json!({
        "manager_version": MANAGER_VERSION,
        // язык интерфейса — его держат настройки панели: его читают и трей, и
        // вопросы удаления, поэтому и веб-интерфейс 2.0 берёт словарь этого
        // языка, а не заводит своё хранение в браузере
        "ui_lang": lang.clone(),
        // нативное окно (W9): win — платформа его поддерживает (Windows
        // всегда, Linux — если есть стек GTK3+WebKit), native — окно
        // активно, close — режим закрытия окна («tray» / «quit»)
        "window": {"win": window::available(), "native": window::native(),
                   "close": window_close_mode(&st)},
        "engine_version": fork::installed_version(&p),
        "engine_dir": p.engine.to_string_lossy(),
        "models_dir": p.models.to_string_lossy(),
        "state_dir": p.root.to_string_lossy(),
        "server": {"running": running, "ready": ready, "pid": pid, "url": url,
                   "launcher": launcher_desc(&p)},
        "net": {"mode": net.mode, "port": net.port, "key_on": !net.key.is_empty(),
                "lan_ip": ip, "restart_needed": restart_needed,
                "url_local": format!("http://{NET_HOST_LOCAL}:{}", net.port),
                "url_lan": ip.as_ref().map(|i| format!("http://{i}:{}", net.port))},
        "hw": {"cpu": {"model": cpu_model, "pct": fmt::round1(cpu_pct), "cores": hw::cpu_count()},
               "ram": {"total": ram_total, "free": ram_free},
               "gpu": gpu.to_json(), "disk": disk.json},
        "pc": hw::os_info(),
        "fork": fork_view(&gf, &st),
        "launch": {"file": launch_file, "alias": alias,
                   "ctx": if cur_ctx != 0 { json!(cur_ctx) } else { Value::Null },
                   // зрение: значение из конфига модели (true/false/"dynamic");
                   // null — настройка не задавалась, интерфейс показывает «как у модели»
                   "vision": m_launch.get("vision").cloned().unwrap_or(Value::Null),
                   "kv": kv, "reserve_mib": reserve, "ram_reserve_mib": ram_reserve,
                   "pool_workers": pool_workers, "advice": advice,
                   "advice_by_model": Value::Object(advice_by_model)},
        "models": {"installed": installed_list,
                   "catalog": catalog(&lang),
                   "dl": dl_rows, "updates": models_updates},
        "engine": engine,
        "moves": moves,
        "update": upd,
        "manager_update": manager_update,
        "versions": versions,
        "clients": crate::clients::state(&st),
        // автоперегенерация конфигов клиентов ВКЛЮЧЕНА по умолчанию: запись
        // сделали один раз — дальше менеджер сам обновляет эти конфиги на
        // события (закачка, запуск, сеть). Обновляются только уже записанные.
        "client_auto": st.get("client_auto").and_then(|v| v.as_bool()).unwrap_or(true),
        "shortcut": desktop_installed(),
        // Python: "is_windows": IS_WIN — UI показывает строку ярлыка своей ОС
        "is_windows": cfg!(windows),
        "appimage": std::env::var("APPIMAGE").is_ok(),
        "log": log_tail(&p.log, 6000),
    })
}

// ---------------------------------------------------- кэш снимка для опроса

/// Свежесть снимка для GET /api/state. Интерфейс опрашивает состояние каждые
/// 2 с, а сборка снимка трогает внешнее: nvidia-smi, проверку здоровья
/// движка (ожидание до 1.5 с), /metrics движка. Под нагрузкой движка эти
/// задержки ощущаются как «тормозящие» кнопки и опрос. Решение: фоновый
/// поток (spawn_state_worker) держит снимок свежим, а запросы сразу отдают
/// последнюю копию. После любого POST вызывается invalidate() — следующий
/// запрос собирает снимок сам, как и до ввода кэша.
const STATE_FRESH_S: f64 = 2.6; // сколько секунд снимок считается свежим
const STATE_WORK_S: f64 = 1.0;  // период фоновой пересборки

/// (поколение, момент сборки, язык, снимок). Поколение считает инвалидации:
/// если во время сборки пришёл POST, результат сборки не сохраняется — иначе
/// устаревший снимок «оживил» бы кэш, и страница не увидела бы результат
/// действия ещё до пары секунд. Момент сборки 0.0 — кэш пуст/инвалидирован.
fn state_cache() -> &'static Mutex<(u64, f64, Option<String>, Value)> {
    static C: OnceLock<Mutex<(u64, f64, Option<String>, Value)>> = OnceLock::new();
    C.get_or_init(|| Mutex::new((0, 0.0, None, Value::Null)))
}

/// Пометить снимок устаревшим: следующий /api/state соберёт его заново.
/// Вызывается после любого POST — страница должна сразу увидеть результат
/// действия, а не копию возрастом до пары секунд.
pub(crate) fn invalidate() {
    if let Ok(mut c) = state_cache().lock() {
        c.0 += 1;
        c.1 = 0.0;
    }
}

/// Снимок для GET /api/state: свежая кэш-копия, если есть, иначе сборка
/// с сохранением в кэш. `lang` — из `?lang=`, иначе текущий (внутри snapshot()).
pub(crate) fn snapshot_cached(app: &App, lang: Option<&str>) -> Value {
    let (gen, hit) = {
        let c = state_cache().lock().unwrap_or_else(|e| e.into_inner());
        let fresh = c.1 != 0.0
            && c.3 != Value::Null
            && c.2.as_deref() == lang
            && hw::now_s() - c.1 < STATE_FRESH_S;
        (c.0, if fresh { Some(c.3.clone()) } else { None })
    };
    if let Some(v) = hit {
        return v;
    }
    let v = snapshot(app, lang);
    let mut c = state_cache().lock().unwrap_or_else(|e| e.into_inner());
    // во время сборки мог прийти POST (поколение изменилось) — не сохраняем:
    // следующий запрос соберёт уже настоящий снимок
    if c.0 == gen {
        *c = (gen, hw::now_s(), lang.map(str::to_string), v.clone());
    }
    v
}

/// Фоновый поток: периодически пересобирает снимок, чтобы запросы всегда
/// сразу получали свежую копию. Не заменяет сборку по запросу: если кэш
/// устарел или сброшен invalidate(), запрос собирает снимок сам. Паника
/// внутри snapshot() поток не убивает — кэш помечается устаревшим и
/// делается пауза на секунду.
pub fn spawn_state_worker(app: Arc<App>) {
    thread::Builder::new()
        .name("state-refresh".into())
        .spawn(move || loop {
            let (gen, lang, due) = {
                let c = state_cache().lock().unwrap_or_else(|e| e.into_inner());
                (
                    c.0,
                    c.2.clone(),
                    c.1 == 0.0 || hw::now_s() - c.1 >= STATE_WORK_S,
                )
            };
            if !due {
                thread::sleep(Duration::from_millis(150));
                continue;
            }
            let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                snapshot(app.as_ref(), lang.as_deref())
            }));
            let mut c = state_cache().lock().unwrap_or_else(|e| e.into_inner());
            match built {
                // во время сборки пришёл POST (поколение изменилось) — результат
                // выбрасываем: кэш остаётся инвалидированным, запрос соберёт сам
                Ok(v) if c.0 == gen => *c = (gen, hw::now_s(), lang, v),
                Ok(_) => {}
                Err(_) => {
                    c.1 = 0.0;
                    drop(c);
                    thread::sleep(Duration::from_secs(1));
                }
            }
        })
        .ok();
}

/// Раздел `fork`: те же поля + два признака отметки «Пропустить». «message» и
/// «warnings» — шаблоны фраз, «args» — значения для них: интерфейс переводит
/// шаблон, поэтому язык меняет текст, а карта и пути остаются данными.
fn fork_view(gf: &Value, st: &Value) -> Value {
    let mut out = serde_json::Map::new();
    for k in [
        "state", "ok", "can_start", "can_install", "fork", "fork_name", "repo", "cc", "gpu",
        "installed", "installed_name", "needs_switch", "driver", "driver_min", "warnings",
        "message", "args", "engine",
    ] {
        out.insert(k.to_string(), gf.get(k).cloned().unwrap_or(Value::Null));
    }
    out.insert("notice".to_string(), json!(fork::fork_notice_key(gf).is_some()));
    out.insert("notice_skipped".to_string(), json!(fork::fork_notice_skipped(gf, st)));
    Value::Object(out)
}

/// Каталог моделей: снимок `catalog_list(lang)`, выгруженный в ассеты, плюс
/// паки, добавленные пользователем («Обновить модели» → «Добавить»): у них нет
/// авторского описания — текст собирается из имени и семьи на языке панели
/// (Python: `catalog_list` ветки `c.get("added")`). Каждой строке добавлены
/// `ctx`/`author`/`upstream` из справочника `spec`.
///
/// Публично: веб-интерфейс 2.0 и терминал (`basalt models`) показывают один и
/// тот же каталог, поэтому собирает его оба раза это одно место.
pub fn catalog(lang: &str) -> Value {
    static CACHE: std::sync::OnceLock<Mutex<Vec<(String, Vec<Value>)>>> = std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(Vec::new()));
    let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
    if !c.iter().any(|(l, _)| l == lang) {
        let v: Vec<Value> =
            serde_json::from_str::<Vec<Value>>(assets::catalog(lang)).unwrap_or_default();
        // ctx/author/upstream в catalog-*.json лежать не могут (см. spec.rs),
        // поэтому справочник подмешивается здесь — один раз на язык
        c.push((lang.to_string(), crate::spec::enrich_all(&v)));
    }
    let base = c
        .iter()
        .find(|(l, _)| l == lang)
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    drop(c);
    let mut out = base;
    // добавленные паки — всегда в конец (порядок CATALOG: сначала константа,
    // потом extra-catalog.json)
    for e in crate::config::added_entries() {
        out.push(crate::spec::enrich(&crate::community::catalog_row(&e, lang)));
    }
    Value::Array(out)
}

/// Версии движка на диске: только форк этой видеокарты. (Логика переехала
/// в versions.rs: store_list + миграция раскладки + store_fork с запасным
/// форком установленного дерева.)

/// Метрики движка целиком, как их отдаёт `/metrics`. Веб-интерфейсу 2.0 нужен
/// именно целый документ: карта экспертов — это 576 ячеек с ярусом,
/// маршрутизацией и недавними обращениями, плюс слоты запросов и история
/// диска. В `/api/state` эти массивы не кладём нарочно: ~25 КБ на каждый
/// снимок при опросе в 1 Гц платятся даже тогда, когда пульт закрыт.
pub fn metrics_snapshot(p: &paths::Paths, st: &Value) -> Value {
    proc::engine_metrics(p, st).unwrap_or_else(|| json!({"ok": false}))
}

/// Срез метрик движка: если движок недоступен — `{"ok": false}`.
/// Публично: терминал `basalt status`/`basalt monitor` показывает те же поля.
pub fn engine_stats(p: &paths::Paths, st: &Value) -> Value {
    let Some(m) = proc::engine_metrics(p, st) else { return json!({"ok": false}) };
    let g = |a: &str, b: &str| -> Value {
        m.get(a)
            .and_then(|o| o.get(b))
            .cloned()
            .unwrap_or(Value::Null)
    };
    let or_null = |v: Value, def: Value| if v.is_null() { def } else { v };
    let gib = |key: &str| -> Value {
        json!(fmt::round1(g("engine", key).as_f64().unwrap_or(0.0) / 1024.0))
    };
    json!({
        "ok": true,
        "model": g("engine", "model"),
        "context": g("engine", "context"),
        "state": g("live", "state"),
        "phase": g("live", "phase"),
        // прогресс загрузки модели в VRAM считает сам движок — показываем как есть
        "load": g("live", "load"),
        "tok_s": g("live", "tok_s"),
        "prefill_tok_s": g("live", "prefill_tok_s_mean"),
        "best_decode": g("best", "decode").get("tok_s").cloned().unwrap_or(Value::Null),
        "best_prefill": g("best", "prefill").get("tok_s").cloned().unwrap_or(Value::Null),
        "expert_cache_gib": gib("expert_cache_mib"),
        "ram_experts_gib": gib("ram_experts_mib"),
        "expert_slots": g("engine", "expert_slots"),
        "expert_total": g("engine", "expert_total"),
        "history_tok_s": or_null(g("history", "tok_s"), json!([])),
        "history_prefill": or_null(g("history", "prefill_tok_s_mean"), json!([])),
        "requests": g("totals", "requests"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn шаги_контекста_и_стоимость_kv() {
        // шаги 8K/200K/384K на месте, список по возрастанию и обрезан по
        // лимиту модели; kv_bpt_map отдаётся карточке для «≈ +X ГБ под KV-кэш»
        let mi = json!({"max_context": 262144, "kv_bpt": {"nvfp4": 16.8, "fp16": 112.0}});
        let adv = ctx_advice(&mi, Some(12288), 20000, 1024, "nvfp4", 131072, false, None);
        let opts: Vec<i64> = adv["options"].as_array().unwrap().iter().map(|v| v.as_i64().unwrap()).collect();
        assert!(opts.contains(&8192) && opts.contains(&204800), "opts: {opts:?}");
        assert!(!opts.contains(&393216) && !opts.contains(&524288), "за лимитом модели: {opts:?}");
        assert!(opts.windows(2).all(|w| w[0] < w[1]), "порядок — по возрастанию");
        assert_eq!(adv["kv_bpt_map"]["nvfp4"], json!(16.8));
        assert_eq!(adv["kv_bpt"], json!(16.8));
        // модель с миллионным лимитом получает и 384K, и 512K
        let mi = json!({"max_context": 1048576, "kv_bpt": {"nvfp4": 16.8}});
        let adv = ctx_advice(&mi, Some(12288), 20000, 1024, "nvfp4", 262144, false, None);
        let opts: Vec<i64> = adv["options"].as_array().unwrap().iter().map(|v| v.as_i64().unwrap()).collect();
        assert!(opts.contains(&393216) && opts.contains(&1048576), "opts: {opts:?}");
    }
}

