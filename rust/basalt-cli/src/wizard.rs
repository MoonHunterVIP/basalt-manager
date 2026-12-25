//! Мастер первого запуска `basalt` / `basalt launch` (в интерактивном
//! терминале): поток в духе Strata launch — движок (автоопределение и
//! установка), выбор модели и закачка, параметры, пресет, запуск и дашборд.
//! Функционал — базовый Basalt: тот же каталог Hugging Face, тот же headroom
//! и `config::launch_config` + `server::start_server`, что у панели и
//! `basalt launch`.
//!
//! Экраны: движок → модель → параметры → сохранение → запуск. `q` на экранах
//! настройки — выход (ничего не установлено и не запущено); на дашборде после
//! запуска `q` спрашивает «просто закрыть» или «закрыть и выгрузить модель»
//! (как у Strata).

use crate::{env::Env, i18n::tr, monitor_tui, out, plan, presets};
use basalt_manager_panel::{config, dl, fork, hw, proc, server, settings, update};
use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use crossterm::style::Print;
use crossterm::terminal::{self, ClearType};
use crossterm::{execute, queue};
use serde_json::json;
use std::io::{self, IsTerminal, Write};
use std::time::{Duration, Instant};

const ACCENT: &str = "\x1b[38;2;242;102;43m";
const MUTED: &str = "\x1b[38;2;148;165;186m";
const OKC: &str = "\x1b[38;2;65;215;135m";
const WARNC: &str = "\x1b[38;2;255;180;84m";
const BAD: &str = "\x1b[38;2;255;96;96m";
const RESET: &str = "\x1b[0m";

const CTX: [i64; 9] = [8192, 32768, 65536, 131072, 204800, 262144, 393216, 524288, 1048576];
const KV: [&str; 7] = ["fp16", "f32", "int8", "fp8", "nvfp4", "k8v4", "k8v5"];
const PAGE: usize = 12;

struct Item {
    file: String,
    fam: String,
    human: String,
    mem: u64,
    installed: bool,
}

struct Wiz {
    step: u8, // 0 движок, 1 модель, 2 параметры, 3 сохранение, 4 запуск, 5 ошибка
    opt: usize,
    msg: String,
    err: bool,
    items: Vec<Item>,
    sel: usize,
    confirm: bool,
    dl_file: String,
    prow: usize,
    ctx: usize,
    kv: usize,
    vis: bool,
    full: bool,
    lan: bool,
    schoice: usize,
    name: String,
    editing: bool,
    url: String,
    t0: Option<Instant>,
    quit: bool,
}

impl Wiz {
    fn new(env: &Env) -> Wiz {
        let mut w = Wiz {
            step: 0,
            opt: 0,
            msg: String::new(),
            err: false,
            items: Vec::new(),
            sel: 0,
            confirm: false,
            dl_file: String::new(),
            prow: 0,
            // контекст и KV по умолчанию — «как у модели» (последний индекс):
            // берутся значения конфига сервера, мастер не навязывает размер,
            // который может не влезть
            ctx: CTX.len(),
            kv: KV.len(),
            vis: true,
            full: true,
            // доступ отражает текущее состояние настроек (не всегда «local»)
            lan: env.net().mode == "lan",
            schoice: 0,
            name: String::new(),
            editing: false,
            url: String::new(),
            t0: None,
            quit: false,
        };
        w.items = collect_items(env);
        // движок уже стоит — шаг «движок» пропускаем
        if fork::engine_installed(&env.p) {
            w.step = 1;
        }
        w
    }
}

fn collect_items(env: &Env) -> Vec<Item> {
    let mut entries = config::catalog_entries();
    entries.extend(config::added_entries());
    let mut out: Vec<Item> = Vec::new();
    for e in &entries {
        let file = e
            .get("save_as")
            .or_else(|| e.get("file"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if file.is_empty() {
            continue;
        }
        let fam = e
            .get("family_ru")
            .and_then(|v| v.as_str())
            .or_else(|| e.get("base").and_then(|v| v.as_str()))
            .unwrap_or("—")
            .to_string();
        let bytes = e.get("bytes").and_then(|v| v.as_i64()).unwrap_or(0).max(0) as u64;
        let mem = match e.get("mem_bytes").and_then(|v| v.as_i64()) {
            Some(n) if n > 0 => n as u64,
            _ => basalt_manager_panel::community::pack_memory_parts(e).2.max(0) as u64,
        };
        out.push(Item {
            file: file.to_string(),
            fam,
            human: out::human_bytes(bytes),
            mem,
            installed: env.p.models.join(file).is_file(),
        });
    }
    out
}

fn budget_bytes() -> u64 {
    let (ram, _) = hw::read_meminfo();
    ram + hw::gpu_info().mem_total.unwrap_or(0)
}

/// Интерактивный терминал: мастер рисуется на stdout и требует его. В пайпе
/// или при перенаправлении (`basalt | less`, `basalt > file`) — не
/// интерактивно, и вызывающий покажет справку (как `basalt --help`).
pub fn interactive() -> bool {
    std::io::stdout().is_terminal()
}

fn verdict(it: &Item, b: u64) -> (&'static str, &'static str) {
    if it.mem == 0 {
        return ("—", "");
    }
    let cap = (b as f64 * 0.85) as u64;
    if it.mem <= cap {
        ("ok", "fits")
    } else if it.mem <= b {
        ("warn", "slower")
    } else {
        ("bad", "too big")
    }
}

fn bar(pct: u16, width: usize) -> String {
    let n = (width as u32 * pct as u32 / 100) as usize;
    format!("{OKC}{}{}{RESET}", "█".repeat(n), format!("{}░{}", RESET, "░".repeat(width.saturating_sub(n))))
}

impl Wiz {
    fn render(&self, env: &Env, width: usize, height: usize) -> Vec<String> {
        let t = |ru: &str, en: &str| -> String { tr(&env.lang, ru, en).to_string() };
        let mut l: Vec<String> = Vec::new();
        let step_name = match self.step {
            0 => t("движок", "engine"),
            1 => t("модель", "model"),
            2 => t("параметры", "settings"),
            3 => t("сохранение", "save"),
            4 => t("запуск", "start"),
            _ => t("ошибка", "error"),
        };
        l.push(format!(
            "{ACCENT}BASALT{RESET}  {}  ·  {MUTED}{}{RESET}",
            t("мастер запуска", "launch wizard"),
            step_name
        ));
        l.push("─".repeat(width));
        match self.step {
            0 => {
                let st = update::update_state(&env.app, &json!(null), &json!({}));
                let active = st.get("active").and_then(|v| v.as_bool()).unwrap_or(false);
                let total = st.get("total").and_then(|v| v.as_i64()).unwrap_or(0);
                let got = st.get("got").and_then(|v| v.as_i64()).unwrap_or(0);
                let phase = st.get("phase").and_then(|v| v.as_str()).unwrap_or("");
                l.push(t(
                    "На этом компьютере нет движка Basalt — без него сервер не запустить. Установка скачает архив для вашей видеокарты и распакует его в папку движка.",
                    "No Basalt engine on this computer yet — the server can't run without it. Install downloads the archive for your GPU and unpacks it into the engine folder.",
                ));
                if active {
                    let pct = if total > 0 { (100 * got / total).clamp(0, 100) as u16 } else { 0 };
                    l.push(String::new());
                    l.push(format!("{} {}{RESET}", t("установка движка", "installing engine"), phase));
                    l.push(bar(pct, 40));
                    l.push(format!("{MUTED}{} / {}{RESET}", out::human_bytes(got as u64), out::human_bytes(total.max(0) as u64)));
                } else {
                    l.push(String::new());
                    let opts = [
                        t("Установить движок", "Install the engine"),
                        t("Пропустить", "Skip"),
                    ];
                    for (i, o) in opts.iter().enumerate() {
                        let mark = if i == self.opt { format!("{ACCENT}❯{RESET} ") } else { "  ".into() };
                        l.push(format!("{mark}{o}"));
                    }
                }
            }
            1 => {
                let budget = budget_bytes();
                let lo = self.sel.saturating_sub(PAGE / 2);
                let hi = (lo + PAGE).min(self.items.len());
                let lo = hi.saturating_sub(PAGE).min(lo);
                l.push(t(
                    "Выберите модель — стрелки ↑/↓, Enter: установленная — к параметрам, новая — скачать.",
                    "Choose a model — ↑/↓ arrows, Enter: installed goes to settings, a new one downloads.",
                ));
                l.push(String::new());
                for (i, it) in self.items.iter().enumerate().take(hi).skip(lo) {
                    let (cls, word) = verdict(it, budget);
                    let col = match cls {
                        "ok" => OKC,
                        "warn" => WARNC,
                        "bad" => BAD,
                        _ => MUTED,
                    };
                    let mark = if i == self.sel { format!("{ACCENT}❯{RESET}") } else { " ".into() };
                    let ok = if it.installed { format!(" {OKC}✓{RESET}") } else { String::new() };
                    l.push(format!(
                        "{mark} {}{ok}  {MUTED}{}{RESET}  {}  {}  {}",
                        it.file,
                        it.fam,
                        it.human,
                        if it.mem > 0 { out::human_bytes(it.mem) } else { "—".into() },
                        format!("{col}{}{RESET}", t(word_ru(word), word_en(word))),
                    ));
                }
                if self.confirm {
                    if let Some(it) = self.items.get(self.sel) {
                        l.push(String::new());
                        l.push(format!(
                            "{WARNC}⚠{} {} {} ({}){}?{RESET}",
                            RESET,
                            t("скачать", "download"),
                            it.file,
                            it.human,
                            if it.mem > 0 {
                                format!(" · {} {}", t("память", "memory"), out::human_bytes(it.mem))
                            } else {
                                String::new()
                            },
                        ));
                        l.push(t("Enter — да, Esc — нет", "Enter — yes, Esc — no"));
                    }
                } else if !self.dl_file.is_empty() {
                    let rows = dl::dl_rows(&env.app);
                    let row = rows.as_array().and_then(|a| a.iter().find(|r| r.get("file").and_then(|v| v.as_str()) == Some(self.dl_file.as_str())));
                    l.push(String::new());
                    match row {
                        Some(r) => {
                            let pct = r.get("percent").and_then(|v| v.as_f64()).unwrap_or(0.0) as u16;
                            let got = r.get("got").and_then(|v| v.as_i64()).unwrap_or(0);
                            let total = r.get("total").and_then(|v| v.as_i64()).unwrap_or(0);
                            l.push(format!("{} {}%", self.dl_file, pct));
                            l.push(bar(pct, 40));
                            l.push(format!("{MUTED}{} / {}{RESET}", out::human_bytes(got.max(0) as u64), out::human_bytes(total.max(0) as u64)));
                        }
                        None => l.push(format!("{MUTED}{}{RESET}", t("закачка…", "downloading…"))),
                    }
                }
            }
            2 => {
                let rows = [
                    (
                        t("Контекст", "Context"),
                        if self.ctx < CTX.len() {
                            fmt_ctx(CTX[self.ctx])
                        } else {
                            t("как у модели", "the model's own")
                        },
                    ),
                    (
                        t("KV-кэш", "KV cache"),
                        if self.kv < KV.len() {
                            KV[self.kv].to_string()
                        } else {
                            t("как у модели", "the model's own")
                        },
                    ),
                    (t("Видение", "Pictures"), if self.vis { t("да", "yes") } else { t("нет", "no") }),
                    (t("Ресурсы", "Resources"), if self.full { t("макс. производительность", "full performance") } else { t("оставить место другим", "leave room for others") }),
                    (t("Доступ", "Access"), if self.lan { t("домашняя сеть", "home network") } else { t("только этот ПК", "this PC only") }),
                ];
                for (i, (name, val)) in rows.iter().enumerate() {
                    let mark = if i == self.prow { format!("{ACCENT}❯{RESET}") } else { " ".into() };
                    l.push(format!(
                        "{mark} {name:<24} {ACCENT}{}{RESET}  {MUTED}←/→{RESET}",
                        val
                    ));
                }
                // сколько памяти добавляет выбранный контекст (KV-кэш) —
                // та же подсказка, что в карточке «Запуск» панели
                if let (Some(it), true) = (self.items.get(self.sel), self.ctx < CTX.len()) {
                    let kv_key = if self.kv < KV.len() { KV[self.kv] } else { "" };
                    let mi = config::model_probe_cached(&env.p.models.join(&it.file));
                    if let Some(bpt) = mi.get("kv_bpt").and_then(|m| m.get(kv_key)).and_then(|v| v.as_f64()) {
                        let gib = bpt * CTX[self.ctx] as f64 / (1024.0 * 1024.0 * 1024.0);
                        let g = if gib >= 10.0 { format!("{gib:.0}") } else { format!("{gib:.1}") };
                        l.push(format!(
                            "{MUTED}{}{RESET}",
                            t(
                                &format!("{} контекста ≈ +{} ГБ под KV-кэш (VRAM/ОЗУ)", fmt_ctx(CTX[self.ctx]), g),
                                &format!("{} context ≈ +{} GB for the KV cache (VRAM/RAM)", fmt_ctx(CTX[self.ctx]), g)
                            )
                        ));
                    }
                }
                l.push(String::new());
                l.push(t("Enter — далее к сохранению и запуску.", "Enter — continue to save and launch."));
            }
            3 => {
                let opts = [
                    t("Запустить без сохранения", "Launch without saving"),
                    t("Сохранить пресет и запустить", "Save preset and launch"),
                    t("Сохранить пресет и выйти", "Save the preset and stop here"),
                ];
                for (i, o) in opts.iter().enumerate() {
                    let mark = if i == self.schoice { format!("{ACCENT}❯{RESET} ") } else { "  ".into() };
                    l.push(format!("{mark}{o}"));
                }
                l.push(String::new());
                let nm = if self.editing { format!("{}_", self.name) } else { self.name.clone() };
                l.push(format!("{}: {}  {MUTED}{}{RESET}", t("имя пресета", "preset name"), nm, t("e — изменить", "e to edit")));
                l.push(String::new());
                if let Some(it) = self.items.get(self.sel) {
                    let ctx_s = if self.ctx < CTX.len() {
                        fmt_ctx(CTX[self.ctx])
                    } else {
                        t("как у модели", "the model's own")
                    };
                    let kv_s = if self.kv < KV.len() {
                        KV[self.kv].to_string()
                    } else {
                        t("как у модели", "the model's own")
                    };
                    l.push(format!(
                        "{}: {} · {} · {}{} · {}",
                        t("модель", "model"),
                        it.file,
                        ctx_s,
                        kv_s,
                        if self.vis { " · vision" } else { "" },
                        if self.full { t("full", "full") } else { t("reserve", "reserve") },
                    ));
                }
            }
            4 => {
                let s = self.t0.map(|t| t.elapsed().as_secs()).unwrap_or(0);
                l.push(t(
                    "Запускаю движок и загружаю модель. Первая загрузка может занять несколько минут; прерывать безопасно — скачанное сохраняется.",
                    "Starting the engine and loading the model. The first start can take a few minutes; stopping is safe — what is downloaded is kept.",
                ));
                l.push(String::new());
                l.push(format!("{} {s} s", t("загрузка модели…", "loading the model…")));
            }
            _ => {
                l.push(format!("{BAD}⚠ {}{RESET}", self.msg));
                l.push(String::new());
                l.push(t("Enter — назад, q — выход", "Enter — back, q — quit"));
            }
        }
        if !self.msg.is_empty() && self.step != 5 {
            let col = if self.err { BAD } else { MUTED };
            l.push(String::new());
            l.push(format!("{col}{}{RESET}", self.msg));
        }
        l.push(String::new());
        l.push("─".repeat(width));
        l.push(format!(
            "{MUTED}{}{RESET}",
            t("↑/↓ выбор · Enter далее · Esc назад · q выход", "↑/↓ choose · Enter next · Esc back · q quit")
        ));
        // оверлей не нужен: окна короткие; просто ограничиваем высоту
        l.truncate(height.saturating_sub(1).max(4));
        l
    }
}

fn word_ru(w: &str) -> &'static str {
    match w {
        "fits" => "помещается",
        "slower" => "медленнее",
        _ => "много памяти",
    }
}
fn word_en(w: &str) -> &'static str {
    match w {
        "fits" => "fits",
        "slower" => "slower",
        _ => "too big",
    }
}

fn fmt_ctx(v: i64) -> String {
    if v >= 1_048_576 {
        format!("{}M", v / 1_048_576)
    } else {
        format!("{}K", v / 1024)
    }
}

fn draw(stdout: &mut impl Write, lines: &[String], height: u16) -> io::Result<()> {
    queue!(stdout, terminal::Clear(ClearType::All))?;
    for (i, line) in lines.iter().take(height as usize).enumerate() {
        queue!(stdout, MoveTo(0, i as u16), Print(line.as_str()))?;
    }
    queue!(stdout, MoveTo(0, height.saturating_sub(1)))?;
    stdout.flush()
}

pub fn run(env: &Env) -> i32 {
    // Сервер уже работает с моделью — не asking заново настройку (движок →
    // модель → параметры), а сразу в монитор: в этом случае голый `basalt`
    // означает «войти в активную сессию». Перенастроить можно через
    // `basalt launch --model … --restart` или остановив сервер.
    let url = env.url();
    if proc::health_ok(&url, Duration::from_millis(500), &env.net().key) {
        out::msg(tr(
            &env.lang,
            "сервер уже работает с моделью — открываю монитор (остановить: basalt launch --stop)",
            "the server is already running with a model — opening the monitor (to stop: basalt launch --stop)",
        ));
        return match monitor_tui::run(env, &url, "overview", true) {
            Ok(c) => c,
            Err(e) => {
                out::err(&format!("{e}"));
                1
            }
        };
    }
    let mut w = Wiz::new(env);
    terminal::enable_raw_mode().unwrap_or(());
    let mut stdout = io::stdout();
    let setup = execute!(stdout, terminal::EnterAlternateScreen, Hide);
    if setup.is_err() {
        let _ = terminal::disable_raw_mode();
        out::err("мастер требует интерактивный терминал — см. `basalt launch --help`");
        return 2;
    }
    let mut launched = String::new();
    while !w.quit {
        let (width, height) = terminal::size().unwrap_or((80, 24));
        let lines = w.render(env, width as usize, height as usize);
        if let Err(e) = draw(&mut stdout, &lines, height) {
            out::err(&format!("{e}"));
            break;
        }
        progress(env, &mut w);
        if w.quit {
            launched = w.url.clone();
            break;
        }
        if event::poll(Duration::from_millis(400)).unwrap_or(false) {
            if let Ok(Event::Key(k)) = event::read() {
                if k.kind != KeyEventKind::Press {
                    continue;
                }
                key(env, &mut w, k.code);
            }
        }
    }
    let _ = execute!(stdout, terminal::LeaveAlternateScreen, Show);
    let _ = terminal::disable_raw_mode();
    // итоговое сообщение мастера (пресет сохранён / сервер уже работает /
    // ошибка последнего шага) — после выхода из alternate screen
    if w.quit && !w.msg.is_empty() {
        out::msg(&w.msg);
    }
    if launched.is_empty() && w.step == 4 {
        // q нажат во время запуска: сервер не останавливаем — он стартует в фоне
        out::msg(tr(
            &env.lang,
            "запуск продолжится в фоне — сервер работает без этого окна: монитор basalt monitor · остановить basalt launch --stop",
            "the launch continues in the background — the server runs without this window: monitor `basalt monitor` · stop `basalt launch --stop`",
        ));
    }
    if !launched.is_empty() {
        match monitor_tui::run(env, &launched, "overview", true) {
            Ok(c) => return c,
            Err(e) => {
                out::err(&format!("{e}"));
                return 1;
            }
        }
    }
    0
}

fn progress(env: &Env, w: &mut Wiz) {
    match w.step {
        0 => {
            let st = update::update_state(&env.app, &json!(null), &json!({}));
            let active = st.get("active").and_then(|v| v.as_bool()).unwrap_or(false);
            if !active && fork::engine_installed(&env.p) {
                w.step = 1;
                w.msg = tr(&env.lang, "движок установлен", "engine installed").to_string();
                w.err = false;
            }
        }
        1 => {
            if !w.dl_file.is_empty() {
                let rows = dl::dl_rows(&env.app);
                let row = rows.as_array().and_then(|a| {
                    a.iter().find(|r| r.get("file").and_then(|v| v.as_str()) == Some(w.dl_file.as_str()))
                });
                let done = row.map(|r| r.get("done").and_then(|v| v.as_bool()).unwrap_or(false)).unwrap_or(false);
                let err = row.and_then(|r| r.get("error").cloned()).and_then(|v| v.as_str().map(|s| s.to_string()));
                if let Some(e) = err {
                    w.dl_file = String::new();
                    w.msg = e;
                    w.err = true;
                } else if done || env.p.models.join(&w.dl_file).is_file() {
                    w.dl_file = String::new();
                    w.items = collect_items(env);
                    w.sel = w.sel.min(w.items.len().saturating_sub(1));
                    w.msg = tr(&env.lang, "модель скачана — к параметрам", "model downloaded — to settings").to_string();
                    w.err = false;
                    w.step = 2;
                }
            }
        }
        4 => {
            // настройки перечитываем: мастер мог сменить порт или ключ (LAN)
            let st2 = settings::load(&env.p.settings);
            let net2 = settings::net_settings(&st2, &env.p.key);
            let url = format!("http://127.0.0.1:{}", net2.port);
            if proc::health_ok(&url, Duration::from_millis(400), &net2.key) {
                w.url = url;
                w.quit = true;
            } else if let Some(t0) = w.t0 {
                if t0.elapsed().as_secs() > 240 {
                    w.step = 5;
                    w.msg = tr(
                        &env.lang,
                        "сервер не ответил за 4 минуты — смотрите журнал: basalt logs --follow",
                        "the server did not answer in 4 minutes — check the log: basalt logs --follow",
                    )
                    .to_string();
                    w.err = true;
                }
            }
        }
        _ => {}
    }
}

fn key(env: &Env, w: &mut Wiz, code: KeyCode) {
    let t = |ru: &str, en: &str| -> String { tr(&env.lang, ru, en).to_string() };
    match w.step {
        0 => match code {
            KeyCode::Up | KeyCode::Down => w.opt = 1 - w.opt,
            KeyCode::Enter => {
                if w.opt == 0 {
                    // проверка релизов, затем установка (тот же путь, что у панели)
                    let chk = update::check_route(&env.app, false);
                    let has = chk
                        .get("update")
                        .and_then(|u| u.get("asset"))
                        .and_then(|a| a.get("url"))
                        .and_then(|v| v.as_str())
                        .map(|s| !s.is_empty())
                        .unwrap_or(false);
                    if !has {
                        w.msg = t("в релизе нет подходящего архива для этой платформы", "no suitable archive for this platform in the release");
                        w.err = true;
                    } else {
                        let (ok, msg) = update::start_update(&env.app);
                        w.msg = msg;
                        w.err = !ok;
                    }
                } else {
                    w.step = 1;
                }
            }
            KeyCode::Char('q') | KeyCode::Esc => w.quit = true,
            _ => {}
        },
        1 => {
            if w.confirm {
                match code {
                    KeyCode::Enter => {
                        if let Some(it) = w.items.get(w.sel) {
                            let (ok, msg) = dl::start_download(&env.app, &it.file);
                            if ok {
                                w.dl_file = it.file.clone();
                                w.confirm = false;
                                w.msg = String::new();
                            } else {
                                w.confirm = false;
                                w.msg = msg;
                                w.err = true;
                            }
                        } else {
                            w.confirm = false;
                        }
                    }
                    KeyCode::Esc => {
                        w.confirm = false;
                        w.msg = String::new();
                    }
                    _ => {}
                }
                return;
            }
            match code {
                KeyCode::Up => w.sel = w.sel.saturating_sub(1),
                KeyCode::Down => w.sel = (w.sel + 1).min(w.items.len().saturating_sub(1)),
                KeyCode::Enter => {
                    if w.items.is_empty() {
                        w.msg = t("каталог пуст — «Обновить модели» в панели", "catalog is empty — use the panel's Update models");
                        w.err = true;
                    } else {
                        let sel = w.sel.min(w.items.len() - 1);
                        w.sel = sel;
                        if w.items[sel].installed {
                            w.step = 2;
                            if w.name.is_empty() {
                                w.name = preset_name(&w.items[sel].file);
                            }
                        } else {
                            w.confirm = true;
                        }
                    }
                }
                KeyCode::Char('q') | KeyCode::Esc => w.quit = true,
                _ => {}
            }
        }
        2 => match code {
            KeyCode::Up => w.prow = w.prow.saturating_sub(1),
            KeyCode::Down => w.prow = (w.prow + 1).min(4),
            KeyCode::Left | KeyCode::Right => {
                let d = if code == KeyCode::Right { 1 } else { -1 };
                match w.prow {
                    // индекс len — сентинел «как у модели»: clamp до len включительно,
                    // иначе к «как у модели» уже не вернуться (находка аудита 1.2)
                    0 => w.ctx = (w.ctx as i64 + d).clamp(0, CTX.len() as i64) as usize,
                    1 => w.kv = (w.kv as i64 + d).clamp(0, KV.len() as i64) as usize,
                    2 => w.vis = !w.vis,
                    3 => w.full = !w.full,
                    _ => w.lan = !w.lan,
                }
            }
            KeyCode::Enter => {
                w.step = 3;
                if w.name.is_empty() {
                    if let Some(it) = w.items.get(w.sel) {
                        w.name = preset_name(&it.file);
                    }
                }
            }
            // Esc — назад к списку моделей; q — выход
            KeyCode::Esc => w.step = 1,
            KeyCode::Char('q') => w.quit = true,
            _ => {}
        },
        3 => {
            if w.editing {
                match code {
                    KeyCode::Enter => w.editing = false,
                    KeyCode::Esc => {
                        w.editing = false;
                        w.msg = String::new();
                    }
                    KeyCode::Backspace => {
                        w.name.pop();
                    }
                    KeyCode::Char(c) if w.name.chars().count() < 40 && !c.is_whitespace() => {
                        w.name.push(c);
                    }
                    _ => {}
                }
                return;
            }
            match code {
                KeyCode::Up => w.schoice = w.schoice.saturating_sub(1),
                KeyCode::Down => w.schoice = (w.schoice + 1).min(2),
                KeyCode::Char('e') | KeyCode::Char('n') => w.editing = true,
                KeyCode::Enter => apply(env, w),
                // Esc — назад к параметрам; q — выход
                KeyCode::Esc => w.step = 2,
                KeyCode::Char('q') => w.quit = true,
                _ => {}
            }
        }
        4 => match code {
            // запуск уже начался: q просто отсоединяет (сервер продолжит)
            KeyCode::Char('q') | KeyCode::Esc => w.quit = true,
            _ => {}
        },
        _ => match code {
            KeyCode::Enter => {
                w.step = 3;
                w.err = false;
                w.msg = String::new();
            }
            KeyCode::Char('q') | KeyCode::Esc => w.quit = true,
            _ => {}
        },
    }
}

fn preset_name(file: &str) -> String {
    let stem = file.trim_end_matches(".basalt");
    stem.to_lowercase()
}

fn apply(env: &Env, w: &mut Wiz) {
    let t = |ru: &str, en: &str| -> String { tr(&env.lang, ru, en).to_string() };
    if w.items.is_empty() {
        w.msg = t("модель не выбрана", "no model selected");
        w.err = true;
        w.step = 5;
        return;
    }
    let Some(it) = w.items.get(w.sel) else {
        w.msg = t("модель не выбрана", "no model selected");
        w.err = true;
        w.step = 5;
        return;
    };
    let hr = match plan::headroom(if w.full { "full" } else { "reserve" }) {
        Ok(h) => h,
        Err(e) => {
            w.msg = e;
            w.err = true;
            w.step = 5;
            return;
        }
    };
    // сеть: LAN требует ключ — «on» сгенерирует его, если его нет, и
    // сохранит существующий (как диалог «Публичный доступ» в панели)
    if w.lan {
        let net = env.net();
        let body = json!({"mode": "lan", "port": net.port as i64, "key": "on"});
        let v = config::net_action(&env.app, &env.p, &body);
        if v.get("ok").and_then(|x| x.as_bool()) != Some(true) {
            w.msg = v.get("message").and_then(|m| m.as_str()).unwrap_or("настройки сети не применены").to_string();
            w.err = true;
            w.step = 5;
            return;
        }
    } else if env.net().mode == "lan" {
        // пользователь выключил сетевой доступ в мастере — возвращаем режим
        // на «только этот ПК» (иначе экран показывает одно, а сервер продолжает
        // слушать сеть). Ключ сохраняем: на localhost он не вредит.
        let net = env.net();
        let body = json!({"mode": "local", "port": net.port as i64});
        let v = config::net_action(&env.app, &env.p, &body);
        if v.get("ok").and_then(|x| x.as_bool()) != Some(true) {
            w.msg = v.get("message").and_then(|m| m.as_str()).unwrap_or("настройки сети не применены").to_string();
            w.err = true;
            w.step = 5;
            return;
        }
    }
    let body = plan::launch_body(
        &it.file,
        // индекс «auto» (последний) — контекст/KV не проставляем жёстко,
        // берутся значения конфига сервера («как у модели»)
        if w.ctx < CTX.len() { Some(CTX[w.ctx]) } else { None },
        if w.kv < KV.len() { Some(KV[w.kv]) } else { None },
        Some(w.vis),
        &hr,
        None,
    );
    let (ok, msg) = config::launch_config(&env.app, &env.p, &body);
    if !ok {
        w.msg = msg;
        w.err = true;
        w.step = 5;
        return;
    }
    if w.schoice > 0 {
        let name = if w.name.is_empty() { preset_name(&it.file) } else { w.name.clone() };
        let params = json!({
            "file": it.file,
            // «auto» — как у модели (launch-программа его понимает); vision —
            // строкой: бул-old-мастер сохранял bool, и resolve (читающий
            // строку) тихо терял настройку
            "context": if w.ctx < CTX.len() { fmt_ctx(CTX[w.ctx]) } else { "auto".to_string() },
            "kv": if w.kv < KV.len() { KV[w.kv] } else { "auto" },
            "vision": if w.vis { "on" } else { "off" },
            "vram": if w.full { "full" } else { "reserve" },
            "access": if w.lan { "lan" } else { "local" },
            "port": env.net().port as i64,
        });
        match presets::save(env, &name, &params) {
            Ok(path) => {
                w.msg = if env.lang == "ru" {
                    format!("пресет «{name}» сохранён: {}", path.display())
                } else {
                    format!("preset «{name}» saved: {}", path.display())
                };
                w.err = false;
            }
            Err(e) => {
                w.msg = e;
                w.err = true;
                w.step = 5;
                return;
            }
        }
    }
    if w.schoice == 2 {
        // «сохранить и выйти» — сервер не запускаем
        w.quit = true;
        return;
    }
    // сервер уже работает — не запускаем второй раз, сразу к монитору
    let st_now = settings::load(&env.p.settings);
    let net_now = settings::net_settings(&st_now, &env.p.key);
    let url_now = format!("http://127.0.0.1:{}", net_now.port);
    if proc::health_ok(&url_now, Duration::from_millis(500), &net_now.key) {
        w.msg = t("сервер уже работает — открываю монитор", "the server is already running — opening the monitor");
        w.err = false;
        w.url = url_now;
        w.quit = true;
        return;
    }
    let (ok, msg) = server::start_server(&env.app, &env.p);
    if !ok {
        w.msg = msg;
        w.err = true;
        w.step = 5;
        return;
    }
    w.t0 = Some(Instant::now());
    w.step = 4;
    w.msg = String::new();
    w.err = false;
}
