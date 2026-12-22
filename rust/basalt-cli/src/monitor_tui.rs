//! TUI-монитор `basalt monitor` (crossterm): семь видов, клавиши 1–7 и ←→,
//! `l` — выбор языка (ru/en), `?` — справка, `q`/Esc — диалог выхода (как у
//! Strata: «просто закрыть» или «закрыть и выгрузить модель»). Обновление —
//! раз в секунду. Раскладка — под грамматику Strata: заголовок «BASALT · вид ·
//! состояние · адрес», линия-разделитель `─`, строка вкладок `[1 Обзор] 2 …`
//! в футере, подсказки клавиш; палитра — оранжевая Basalt (не зелёная Strata).
//!
//! Видов ровно столько, сколько данных у Basalt: обзор (железо + движок),
//! сервер (модель, состояние, контекст), запросы (ток/с, sparklines), движок
//! (эксперты VRAM/ОЗУ, слоты), железо (подробно), журнал (хвост server.log),
//! подключение (адрес, ключ, конфиги клиентов). Сервер монитор не запускал и
//! при выходе не останавливает.

use crate::env::Env;
use crate::i18n::tr;
use crate::monitor::{collect, gib, Snapshot};
use basalt_manager_panel::hw;
use crossterm::cursor::{Hide, Show};
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use crossterm::style::Print;
use crossterm::terminal::{self, ClearType};
use crossterm::{execute, queue};
use serde_json::Value;
use std::collections::VecDeque;
use std::io::{self, Write};
use std::time::Duration;

// Семь видов — как у Strata (overview/serving/requests/engine/hardware/logs/
// connect). Данные Basalt покрывают все: обзор (железо+движок), сервер
// (модель/состояние/контекст), запросы (ток/с, sparklines), движок (эксперты),
// железо, журнал, подключение.
// Шесть видов: «движок» (эксперты) слит в «обзор» — обзор и есть полный
// монитор ЦП/ОЗУ/GPU/диск + движок + эксперты.
const VIEWS: [&str; 6] = [
    "overview",
    "serving",
    "requests",
    "hardware",
    "logs",
    "connect",
];
const TICK: Duration = Duration::from_secs(1);
const HIST: usize = 60;

// Палитра Basalt (ANSI RGB): акцент, приглушённый, успех, предупреждение, ошибка.
const RESET: &str = "\x1b[0m";
const ACCENT: &str = "\x1b[38;2;242;102;43m";
const MUTED: &str = "\x1b[38;2;148;165;186m";
const OKC: &str = "\x1b[38;2;65;215;135m";
const WARNC: &str = "\x1b[38;2;255;180;84m";
const BAD: &str = "\x1b[38;2;255;96;96m";

pub fn run(env: &Env, url: &str, start_view: &str, ask_quit: bool) -> io::Result<i32> {
    let mut lang = env.lang.clone();
    let mut view = if VIEWS.contains(&start_view) {
        start_view
    } else {
        "overview"
    };
    let mut help = false;
    /* Диалог выхода как у Strata (launch-монитор): «просто закрыть», «закрыть
       и выгрузить модель» или остаться. Обычный монитор (ask_quit=false) по-q
       лишь отсоединяется — сервер продолжает работать. */
    let mut dialog: Option<usize> = None;
    let mut do_stop = false;

    terminal::enable_raw_mode()?;
    let mut stdout = io::stdout();
    let setup = execute!(stdout, terminal::EnterAlternateScreen, Hide);
    if setup.is_err() {
        let _ = terminal::disable_raw_mode();
        return setup.map(|_| 0);
    }

    let mut prev_cpu: Option<hw::CpuSnap> = None;
    let mut hist_tok: VecDeque<f64> = VecDeque::new();
    let mut hist_pre: VecDeque<f64> = VecDeque::new();
    let mut quit = false;
    let mut was_running = false;
    let mut draw_err: Option<io::Error> = None;

    while !quit {
        let (snap, cpu) = collect(env, url, prev_cpu);
        prev_cpu = Some(cpu);
        was_running = snap.running;
        push_hist(&mut hist_tok, &snap, "tok_s");
        push_hist(&mut hist_pre, &snap, "prefill_tok_s");

        let local = url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost");
        let can_stop = ask_quit && snap.running && local;
        let n_opts = if can_stop { 3 } else { 1 };
        if let Some(d) = dialog.as_mut() {
            if *d >= n_opts {
                *d = n_opts - 1;
            }
        }

        let (w, h) = terminal::size().unwrap_or((80, 24));
        let lines = render(&snap, view, help, &hist_tok, &hist_pre, &lang, w as usize, h as usize, dialog, can_stop);
        if let Err(e) = draw(&mut stdout, &lines, h) {
            draw_err = Some(e);
            break;
        }

        if event::poll(TICK)? {
            match event::read()? {
                Event::Key(k) if k.kind == KeyEventKind::Press => {
                    if let Some(d) = dialog.as_mut() {
                        match k.code {
                            KeyCode::Up | KeyCode::BackTab => {
                                *d = (*d + n_opts - 1) % n_opts;
                            }
                            KeyCode::Down | KeyCode::Tab => {
                                *d = (*d + 1) % n_opts;
                            }
                            KeyCode::Esc | KeyCode::Char('q') => dialog = None,
                            KeyCode::Enter => {
                                let pick = *d;
                                dialog = None;
                                if pick == 1 {
                                    do_stop = true;
                                }
                                quit = true;
                            }
                            _ => {}
                        }
                        continue;
                    }
                    match k.code {
                        KeyCode::Char('1') => view = "overview",
                        KeyCode::Char('2') => view = "serving",
                        KeyCode::Char('3') => view = "requests",
                        KeyCode::Char('4') => view = "hardware",
                        KeyCode::Char('5') => view = "logs",
                        KeyCode::Char('6') => view = "connect",
                        KeyCode::Char('?') => help = !help,
                        // Выбор языка прямо в TUI: переключение ru <-> en (по
                        // умолчанию язык из --lang/ui_lang, клавиша меняет его на
                        // время текущего показа)
                        KeyCode::Char('l') => {
                            lang = if lang == "ru" { "en".to_string() } else { "ru".to_string() };
                        }
                        KeyCode::Left => view = shift(view, -1),
                        KeyCode::Right => view = shift(view, 1),
                        KeyCode::Char('q') | KeyCode::Esc => {
                            if help {
                                help = false;
                            } else if can_stop {
                                dialog = Some(0);
                            } else {
                                quit = true;
                            }
                        }
                        _ => {}
                    }
                }
                // Resize: следующий кадр перерисуется сам
                _ => {}
            }
        }
    }

    let _ = execute!(stdout, terminal::LeaveAlternateScreen, Show);
    let _ = terminal::disable_raw_mode();
    if do_stop {
        let (ok, msg) = basalt_manager_panel::server::stop_server(&env.app, &env.p, 20, 5);
        let (ru, en) = if ok {
            (
                format!("Остановлено: модель выгружена, память свободна. {msg}"),
                format!("Stopped: the model is unloaded and the memory is free. {msg}"),
            )
        } else {
            (
                format!("Не удалось остановить сервер: {msg}"),
                format!("Could not stop the server: {msg}"),
            )
        };
        let text = if lang == "ru" { &ru } else { &en };
        if ok {
            crate::out::msg(text);
        } else {
            crate::out::err(text);
        }
    } else if quit && ask_quit && was_running {
        let ru = format!("Сервер продолжает работать: {url}. Снова открыть: basalt monitor · остановить: basalt launch --stop");
        let en = format!("Still serving at {url}. Watch again: basalt monitor · stop: basalt launch --stop");
        crate::out::msg(if lang == "ru" { &ru } else { &en });
    }
    match draw_err {
        Some(e) => Err(e),
        None => Ok(0),
    }
}

fn shift(view: &str, delta: i32) -> &'static str {
    let i = VIEWS.iter().position(|v| *v == view).unwrap_or(0);
    let n = VIEWS.len() as i32;
    let j = (i as i32 + delta).rem_euclid(n) as usize;
    VIEWS[j]
}

fn push_hist(hist: &mut VecDeque<f64>, snap: &Snapshot, key: &str) {
    let v = snap
        .metrics
        .as_ref()
        .and_then(|m| m.get(key))
        .and_then(|v| v.as_f64());
    if let Some(v) = v {
        hist.push_back(v);
        while hist.len() > HIST {
            hist.pop_front();
        }
    }
}

// ---------------------------------------------------------------- отрисовка

fn render(
    snap: &Snapshot,
    view: &str,
    help: bool,
    hist_tok: &VecDeque<f64>,
    hist_pre: &VecDeque<f64>,
    lang: &str,
    width: usize,
    height: usize,
    dialog: Option<usize>,
    can_stop: bool,
) -> Vec<String> {
    let t = |ru: &str, en: &str| -> String { tr(lang, ru, en).to_string() };
    let mut lines = Vec::new();

    // Неизвестный вид (например, --view engine — больше не отдельный вид, а
    // слит в обзор) → обзор: заголовок, вкладки и контент согласованы
    let view = if VIEWS.contains(&view) { view } else { "overview" };

    // Заголовок (как у Strata): BASALT · вид · состояние · адрес
    let vidx = VIEWS.iter().position(|v| *v == view).unwrap_or(0);
    let state = if snap.running {
        format!("{OKC}{}{RESET}", t("сервер работает", "server running"))
    } else {
        format!("{BAD}{}{RESET}", t("сервер не запущен", "server not running"))
    };
    lines.push(format!(
        "{MUTED}BASALT{RESET}  {ACCENT}{}{RESET}  ·  {state}  ·  {MUTED}{}{RESET}",
        t(view_ru(view), view_en(view)),
        snap.url
    ));
    lines.push(rule(width));
    // строка модели всегда присутствует («—», когда сервер не запущен), чтобы
    // верхний блок имел постоянную высоту
    match &snap.model {
        Some(m) => lines.push(format!("{}: {m}", t("модель", "model"))),
        None => lines.push(format!("{}: {}", t("модель", "model"), "—")),
    }
    lines.push(String::new());

    match view {
        "serving" => serving_view(&mut lines, snap, &t),
        "requests" => requests_view(&mut lines, snap, hist_tok, hist_pre, &t),
        "hardware" => hardware_view(&mut lines, snap, &t, lang),
        "logs" => logs_view(&mut lines, snap, &t),
        "connect" => connect_view(&mut lines, snap, &t),
        _ => overview_view(&mut lines, snap, &t, lang),
    }

    if help {
        lines.push(String::new());
        lines.push(format!("{ACCENT}{}{RESET}", t("Справка", "Help")));
        lines.push(t(
            "  1–7 — виды · ←/→ — переключение · l — язык (ru/en) · ? — справка · q/Esc — выход",
            "  1–7 — views · ←/→ — switch · l — language (en/ru) · ? — help · q/Esc — quit",
        ));
        lines.push(t(
            "  монитор не запускает и не останавливает сервер; журнал — server.log менеджера",
            "  the monitor neither starts nor stops the server; the log is the manager's server.log",
        ));
    }

    // Футер на постоянном месте: тело дополняется или обрезается до постоянной
    // высоты (высота терминала минус 4 строки футера), поэтому строка вкладок
    // и подсказки клавиш не скачут при переключении видов. Та же идея, что у
    // Strata (render.py резервирует место футера и дополняет контент до него).
    if height > 0 {
        let target = height.saturating_sub(4);
        while lines.len() < target {
            lines.push(String::new());
        }
        lines.truncate(target);
    }

    // Футер (как у Strata): разделитель, строка вкладок, подсказки клавиш
    lines.push(String::new());
    lines.push(rule(width));
    lines.push(nav_tabs(vidx, width, lang));
    lines.push(format!(
        "{MUTED}{}{RESET}",
        if can_stop {
            t("l язык · ? справка · q — выход со спросом", "l language · ? help · q asks: keep or stop")
        } else {
            t("l язык · ? справка · q выход", "l language · ? help · q quit")
        }
    ));

    // Диалог выхода (как у Strata launch-монитора): оверлей по центру экрана
    if let Some(sel) = dialog {
        let mut opts: Vec<String> = vec![t(
            "просто закрыть — сервер продолжит работать",
            "quit only — the server keeps running",
        )];
        if can_stop {
            opts.push(t(
                "закрыть и выгрузить модель — остановить сервер",
                "quit and unload the model — stop the server",
            ));
            opts.push(t("остаться в мониторе", "stay in the monitor"));
        }
        let title = t("выйти из монитора?", "leave the monitor?");
        let hint = t("↑/↓ выбор · Enter подтвердить · Esc отмена", "↑/↓ choose · Enter confirm · Esc cancel");
        // видимая ширина: ANSI-последовательности не занимают места на экране
        let vis = |s: &str| -> usize {
            let mut n = 0usize;
            let mut it = s.chars().peekable();
            while let Some(c) = it.next() {
                if c == '\x1b' {
                    for c2 in it.by_ref() {
                        if c2 == 'm' {
                            break;
                        }
                    }
                    continue;
                }
                n += 1;
            }
            n
        };
        let bw = (opts
            .iter()
            .map(|o| vis(o) + 2)
            .max()
            .unwrap_or(20)
            .max(vis(&title) + 2)
            .min(width.saturating_sub(4).max(24)))
            + 4;
        let row = |s: &str| -> String {
            let fill = " ".repeat(bw.saturating_sub(4).saturating_sub(vis(s)));
            format!("{ACCENT}│{RESET} {s}{fill} {ACCENT}│{RESET}")
        };
        let mut box_lines: Vec<String> = Vec::new();
        box_lines.push(format!("{}┌{}┐{}", ACCENT, "─".repeat(bw.saturating_sub(2)), RESET));
        box_lines.push(row(&format!("{ACCENT}{title}{RESET}")));
        box_lines.push(row(""));
        for (i, o) in opts.iter().enumerate() {
            let mark = if i == sel { format!("{ACCENT}❯{RESET} ") } else { "  ".to_string() };
            box_lines.push(row(&format!("{mark}{o}")));
        }
        box_lines.push(row(""));
        box_lines.push(row(&format!("{MUTED}{hint}{RESET}")));
        box_lines.push(format!("{}└{}┘{}", ACCENT, "─".repeat(bw - 2), RESET));
        let top = height.saturating_sub(box_lines.len()) / 2;
        let left = width.saturating_sub(bw) / 2;
        let fill = " ".repeat(left);
        let mut out: Vec<String> = lines.iter().map(|l| trunc(l, width)).collect();
        // пустые строки под оверлеем и сам оверлей поверх
        while out.len() < top + box_lines.len() {
            out.push(String::new());
        }
        for (i, bl) in box_lines.iter().enumerate() {
            let row = top + i;
            if row < out.len() {
                out[row] = format!("{fill}{bl}");
            }
        }
        return out;
    }

    lines.iter().map(|l| trunc(l, width)).collect()
}

/// Линия-разделитель `─` на всю ширину (как у Strata: «the same ─ rule»).
fn rule(width: usize) -> String {
    "─".repeat(width.max(1))
}

/// Строка вкладок видов как у Strata (nav.py): выбранный — в скобках и акцентом,
/// остальные — «N Имя». Полные имена, если влезают; иначе короткие; иначе окно
/// вокруг текущего с `<`/`>` для скрытых.
fn nav_tabs(current: usize, width: usize, lang: &str) -> String {
    let n = VIEWS.len();
    let ru = lang == "ru";
    let full: Vec<&str> = VIEWS.iter().map(|v| if ru { view_ru(v) } else { view_en(v) }).collect();
    let short: Vec<&str> = VIEWS
        .iter()
        .map(|v| if ru { view_short_ru(v) } else { view_short_en(v) })
        .collect();

    // Widina набора вкладок [lo..=hi] с разделителем sep (по видимым символам).
    let measure = |labels: &Vec<&str>, sep: &str, lo: usize, hi: usize| -> usize {
        let mut w = 0usize;
        for i in lo..=hi {
            if i > lo {
                w += sep.chars().count();
            }
            let label = format!("{} {}", i + 1, labels[i]);
            // Скобки у выбранной вкладки добавляют 2 символа.
            w += label.chars().count() + if i == current { 2 } else { 0 };
        }
        w
    };
    let build = |labels: &Vec<&str>, sep: &str, lo: usize, hi: usize| -> String {
        let mut out = String::new();
        for i in lo..=hi {
            if i > lo {
                out.push_str(sep);
            }
            let label = format!("{} {}", i + 1, labels[i]);
            if i == current {
                out.push_str(&format!("{ACCENT}[{label}]{RESET}"));
            } else {
                out.push_str(&label);
            }
        }
        out
    };

    if measure(&full, "  ", 0, n - 1) <= width {
        return build(&full, "  ", 0, n - 1);
    }
    if measure(&short, " ", 0, n - 1) <= width {
        return build(&short, " ", 0, n - 1);
    }
    // Узко: окно вокруг текущей вкладки, `<`/`>` — скрытые сбоку (как Strata).
    let mut lo = current;
    let mut hi = current;
    loop {
        let mut grew = false;
        if hi + 1 < n && measure(&short, " ", lo, hi + 1) + 2 <= width {
            hi += 1;
            grew = true;
        }
        if lo > 0 && measure(&short, " ", lo - 1, hi) + 2 <= width {
            lo -= 1;
            grew = true;
        }
        if !grew {
            break;
        }
    }
    let mut out = String::new();
    if lo > 0 {
        out.push_str(&format!("{MUTED}< {RESET}"));
    }
    out.push_str(&build(&short, " ", lo, hi));
    if hi + 1 < n {
        out.push_str(&format!("{MUTED} >{RESET}"));
    }
    out
}

/// Текстовый снимок для `--once` и фолбэка без сырого режима: та же
/// раскладка, что у TUI для запрошенного вида, но без ANSI-цветов.
pub fn plain_lines(snap: &Snapshot, view: &str, lang: &str, width: usize) -> Vec<String> {
    let empty = VecDeque::new();
    // высота 0 — без дополнения: снимок для пайпа/файла компактный, без
    // пустых строк до футера
    render(snap, view, false, &empty, &empty, lang, width, 0, None, false)
        .iter()
        .map(|l| strip_ansi(l))
        .collect()
}

/// Вырезать ANSI-escape-последовательности (ESC [ … m) — снимок уходит в
/// пайп или файл, цвета ему не нужны.
fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\x1b' {
            if it.peek() == Some(&'[') {
                it.next();
                for c2 in it.by_ref() {
                    if c2 == 'm' {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

fn view_ru(v: &str) -> &'static str {
    match v {
        "serving" => "сервер",
        "requests" => "запросы",
        "engine" => "движок",
        "hardware" => "железо",
        "logs" => "журнал",
        "connect" => "подключение",
        _ => "обзор",
    }
}
fn view_en(v: &str) -> &'static str {
    match v {
        "serving" => "serving",
        "requests" => "requests",
        "engine" => "engine",
        "hardware" => "hardware",
        "logs" => "logs",
        "connect" => "connect",
        _ => "overview",
    }
}

// Короткие имена вкладок для узкого терминала (паритет с Strata nav.SHORT).
fn view_short_ru(v: &str) -> &'static str {
    match v {
        "serving" => "серв",
        "requests" => "запр",
        "engine" => "движ",
        "hardware" => "жел",
        "logs" => "журн",
        "connect" => "подк",
        _ => "обз",
    }
}
fn view_short_en(v: &str) -> &'static str {
    match v {
        "serving" => "serve",
        "requests" => "reqs",
        "engine" => "eng",
        "hardware" => "hw",
        "logs" => "logs",
        "connect" => "conn",
        _ => "over",
    }
}

fn overview_view(lines: &mut Vec<String>, s: &Snapshot, t: &dyn Fn(&str, &str) -> String, lang: &str) {
    let ram_used = s.ram_total.saturating_sub(s.ram_free);
    lines.push(format!(
        "{} {:>3.0} %{}  ({} {}, {})",
        t("ЦП  ", "CPU "),
        s.cpu,
        RESET,
        s.cpu_count,
        t("ядра", "cores"),
        s.cpu_model
    ));
    lines.push(format!(
        "{} {}{}  {:.1}/{:.1} {} ({})",
        t("ОЗУ ", "RAM "),
        bar(ram_used, s.ram_total, 24),
        RESET,
        gib(ram_used),
        gib(s.ram_total),
        t("ГБ", "GB"),
        pct_s(ram_used, s.ram_total)
    ));
    match (&s.gpu_name, s.gpu_mem_total, s.gpu_mem_used, s.gpu_util) {
        (Some(name), Some(total), Some(used), Some(util)) => lines.push(format!(
            "{} {}{}  {:.1}/{:.1} {} ({}) · {} {} · {name}",
            t("GPU ", "GPU "),
            bar(used, total, 24),
            RESET,
            gib(used),
            gib(total),
            t("ГБ", "GB"),
            pct_s(used, total),
            t("загрузка", "load"),
            format!("{util:.0} %")
        )),
        (Some(name), Some(total), _, _) => lines.push(format!(
            "{} {}{}  {:.1} {} · {name}",
            t("GPU ", "GPU "),
            bar(0, total.max(1), 24),
            RESET,
            gib(total),
            t("ГБ", "GB")
        )),
        _ => lines.push(format!("{} — {}", t("GPU ", "GPU "), t("не определена", "not detected"))),
    }
    if let Some(d) = s.disk_free {
        lines.push(format!(
            "{} {} {}",
            t("Диск", "Disk"),
            out_free(d, lang),
            t("свободно в папке моделей", "free in the models folder")
        ));
    }
    lines.push(String::new());
    engine_summary(lines, s, t);
}

fn engine_summary(lines: &mut Vec<String>, s: &Snapshot, t: &dyn Fn(&str, &str) -> String) {
    match &s.metrics {
        None => lines.push(format!(
            "{}: {}",
            t("Движок", "Engine"),
            if s.running {
                t("метрики недоступны", "metrics unavailable")
            } else {
                t("сервер не запущен — метрик нет", "server not running — no metrics")
            }
        )),
        Some(m) => {
            let g = |k: &str| m.get(k).cloned().unwrap_or(Value::Null);
            let mut parts = Vec::new();
            if let Some(x) = g("tok_s").as_f64() {
                parts.push(format!("{} {x:.0} {}", t("генерация", "generation"), t("ток/с", "tok/s")));
            }
            if let Some(x) = g("prefill_tok_s").as_f64() {
                parts.push(format!("{} {x:.0} {}", t("чтение", "prefill"), t("ток/с", "tok/s")));
            }
            if let Some(x) = g("requests").as_i64() {
                parts.push(format!("{}: {x}", t("запросов", "requests")));
            }
            if !parts.is_empty() {
                lines.push(format!("{}: {}", t("Движок", "Engine"), parts.join(" · ")));
            }
            let evram = g("expert_cache_gib").as_f64().unwrap_or(0.0);
            let eram = g("ram_experts_gib").as_f64().unwrap_or(0.0);
            if evram > 0.0 || eram > 0.0 {
                // Эксперты слиты в обзор (бывший вид «движок»): полоса слотов
                // VRAM + две строки — обзор и есть полный монитор
                let slots = match (g("expert_slots").as_i64(), g("expert_total").as_i64()) {
                    (Some(a), Some(b)) if b > 0 => format!(
                        " {}{}  {} {a}/{b}",
                        bar(a as u64, b as u64, 24),
                        RESET,
                        t("слотов", "slots")
                    ),
                    _ => String::new(),
                };
                lines.push(format!(
                    "{}: {:.1} {} VRAM{slots}",
                    t("Эксперты VRAM", "Experts VRAM "),
                    evram,
                    t("ГБ", "GB")
                ));
                // ОЗУ-эксперты — так же, как VRAM: полоса доли Experts RAM в
                // общем ОЗУ (симметрично полосе слотов VRAM выше)
                let eram_bytes = (eram * 1073741824.0) as u64;
                let ram_part = if eram > 0.0 && s.ram_total > 0 {
                    format!(
                        " {}{}  {} от {:.1} {}",
                        bar(eram_bytes, s.ram_total, 24),
                        RESET,
                        pct_s(eram_bytes, s.ram_total),
                        gib(s.ram_total),
                        t("ГБ", "GB")
                    )
                } else {
                    String::new()
                };
                lines.push(format!(
                    "{}: {:.1} {} {}{ram_part}",
                    t("Эксперты ОЗУ ", "Experts RAM  "),
                    eram,
                    t("ГБ", "GB"),
                    t("ОЗУ", "RAM")
                ));
            }
        }
    }
}

/// Вид «сервер» (Strata serving): что сервится — модель, состояние, контекст,
/// фаза, загрузка.
fn serving_view(lines: &mut Vec<String>, s: &Snapshot, t: &dyn Fn(&str, &str) -> String) {
    let m = s.metrics.clone().unwrap_or_default();
    let g = |k: &str| m.get(k).cloned().unwrap_or(Value::Null);
    // Модель уже в общей строке заголовка (snap.model) — здесь только состояние
    // сервинга, чтобы не дублировать «модель:».
    let ctx = g("context").as_i64().map(|c| c.to_string()).unwrap_or_else(|| "—".into());
    let state_v = g("state");
    let state = state_v.as_str().unwrap_or("—");
    let phase_v = g("phase");
    let phase = phase_v.as_str().unwrap_or("—");
    lines.push(format!(
        "{}: {ctx} · {}: {state} · {}: {phase} · {}: {}%",
        t("контекст", "context"),
        t("состояние", "state"),
        t("фаза", "phase"),
        t("загрузка", "load"),
        g("load").as_f64().map(|x| format!("{x:.0}")).unwrap_or_else(|| "0".into())
    ));
}

/// Вид «запросы» (Strata requests): активность запросов — ток/с, спарклайны,
/// счётчики.
fn requests_view(
    lines: &mut Vec<String>,
    s: &Snapshot,
    hist_tok: &VecDeque<f64>,
    hist_pre: &VecDeque<f64>,
    t: &dyn Fn(&str, &str) -> String,
) {
    let m = s.metrics.clone().unwrap_or_default();
    let g = |k: &str| m.get(k).cloned().unwrap_or(Value::Null);
    let num = |k: &str| -> String {
        g(k)
            .as_f64()
            .map(|x| format!("{x:.0}"))
            .unwrap_or_else(|| "—".into())
    };
    // Спарклайны: сначала собственная история движка (history_tok_s /
    // history_prefill — есть сразу при старте монитора), если её нет —
    // накопленная монитором
    let hist_metric = |key: &str| -> VecDeque<f64> {
        m.get(key)
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_f64()).collect())
            .unwrap_or_default()
    };
    let htok = hist_metric("history_tok_s");
    let hpre = hist_metric("history_prefill");
    let spark_tok: &VecDeque<f64> = if htok.is_empty() { hist_tok } else { &htok };
    let spark_pre: &VecDeque<f64> = if hpre.is_empty() { hist_pre } else { &hpre };
    lines.push(format!(
        "{} {} {}{}   {}",
        t("Генерация     ", "Generation   "),
        num("tok_s"),
        t("ток/с", "tok/s"),
        RESET,
        spark(spark_tok, 40)
    ));
    lines.push(format!(
        "{} {} {}   {}",
        t("Лучшая        ", "Best         "),
        num("best_decode"),
        t("ток/с", "tok/s"),
        RESET
    ));
    lines.push(format!(
        "{} {} {}{}   {}",
        t("Чтение промпта", "Prompt read  "),
        num("prefill_tok_s"),
        t("ток/с", "tok/s"),
        RESET,
        spark(spark_pre, 40)
    ));
    if let Some(x) = g("requests").as_i64() {
        lines.push(format!("{} {x}", t("Запросов       ", "Requests       ")));
    }
}

fn hardware_view(lines: &mut Vec<String>, s: &Snapshot, t: &dyn Fn(&str, &str) -> String, lang: &str) {
    lines.push(format!("{}: {} · {}", t("ОС", "OS"), s.os, s.kernel));
    lines.push(format!(
        "{}: {} · {} {} · {} {:>3.0} %",
        t("ЦП", "CPU"),
        s.cpu_model,
        s.cpu_count,
        t("ядер", "cores"),
        t("загрузка", "load"),
        s.cpu
    ));
    lines.push(format!(
        "{}: {:.1} {} · {} {:.1} {}",
        t("ОЗУ", "RAM"),
        gib(s.ram_total),
        t("ГБ", "GB"),
        t("свободно", "free"),
        gib(s.ram_free),
        t("ГБ", "GB"),
    ));
    match (&s.gpu_name, s.gpu_mem_total, s.gpu_mem_used, s.gpu_util) {
        (Some(name), Some(total), Some(used), Some(util)) => lines.push(format!(
            "{}: {name} · {:.1} {} · {} {:.1} {} ({}) · {} {}",
            t("GPU", "GPU"),
            gib(total),
            t("ГБ", "GB"),
            t("занято", "used"),
            gib(used),
            t("ГБ", "GB"),
            pct_s(used, total),
            t("загрузка", "load"),
            format!("{util:.0} %")
        )),
        _ => lines.push(format!("{}: {}", t("GPU", "GPU"), t("не определена", "not detected"))),
    }
    if let Some(d) = s.disk_free {
        lines.push(format!(
            "{}: {} {}",
            t("Диск (папка моделей)", "Disk (models folder)"),
            out_free(d, lang),
            t("свободно", "free")
        ));
    }
    let net = match &s.lan_ip {
        Some(ip) => format!("{}: {ip}", t("LAN-адрес", "LAN address")),
        None => t("LAN-адрес: не определён", "LAN address: not detected").to_string(),
    };
    lines.push(format!(
        "{net} · {}: {} · {}: {}",
        t("сервер", "server"),
        if s.mode == "lan" {
            t("домашняя сеть", "home network")
        } else {
            t("локально", "local")
        },
        t("ключ", "key"),
        if s.key_on {
            format!("{OKC}{}{RESET}", t("включён", "on"))
        } else {
            format!("{MUTED}{}{RESET}", t("выключен", "off"))
        }
    ));
}

fn logs_view(lines: &mut Vec<String>, s: &Snapshot, t: &dyn Fn(&str, &str) -> String) {
    let tail: Vec<&str> = s.log_tail.lines().collect();
    for line in &tail {
        lines.push(format!("{MUTED}{line}{RESET}"));
    }
    // Пояснение — только когда журнал пуст. Точный текст: server.log пишет
    // сервер, запущенный менеджером (basalt launch или панель); basalt serve
    // и run.bat выводят в своё окно, поэтому в этом журнале их нет.
    if tail.is_empty() {
        lines.push(String::new());
        lines.push(format!(
            "{WARNC}{}{RESET}",
            t(
                "Журнал пуст. В server.log пишет сервер, запущенный менеджером —",
                "The journal is empty. server.log is written by the server started through"
            )
        ));
        lines.push(format!(
            "{WARNC}  {}{RESET}",
            t(
                "basalt launch или панель. У basalt serve и run.bat вывод в их окне.",
                "the manager (basalt launch or the panel). basalt serve and run.sh print to their window."
            )
        ));
    }
}

fn connect_view(lines: &mut Vec<String>, s: &Snapshot, t: &dyn Fn(&str, &str) -> String) {
    lines.push(format!(
        "{}: {} · {}: {} · {}: {}",
        t("Адрес", "Address"),
        s.url,
        t("режим", "mode"),
        if s.mode == "lan" {
            t("домашняя сеть", "home network")
        } else {
            t("локально", "local")
        },
        t("ключ", "key"),
        if s.key_on {
            format!("{OKC}{}{RESET}", t("включён", "on"))
        } else {
            format!("{MUTED}{}{RESET}", t("выключен", "off"))
        }
    ));
    lines.push(String::new());
    for c in &s.clients {
        let id = c.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let where_ = c.get("where").and_then(|v| v.as_str()).unwrap_or("");
        let written = c.get("written").and_then(|v| v.as_bool()).unwrap_or(false);
        let mark = if written {
            format!("{OKC}{}{RESET}", t("записан", "written"))
        } else {
            format!("{MUTED}{}{RESET}", t("нет", "no"))
        };
        lines.push(format!("{}{RESET}  {where_}  {mark}", id));
    }
    lines.push(String::new());
    lines.push(t(
        "записать конфиг: basalt connect APP --write · проверить сервер: basalt connect APP --check",
        "write a config: basalt connect APP --write · check the server: basalt connect APP --check",
    ));
}

// ---------------------------------------------------------------- примитивы

/// Полоса `[#####-------]` из ACCENT-сегмента.
fn bar(used: u64, total: u64, width: usize) -> String {
    let frac = if total > 0 {
        (used as f64 / total as f64).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let filled = (frac * width as f64) as usize;
    let mut s = String::from("[");
    for i in 0..width {
        if i < filled {
            s.push_str(&format!("{ACCENT}#{RESET}"));
        } else {
            s.push('-');
        }
    }
    s.push(']');
    s
}

/// Спарклайния: блоки ▁▂▃▄▅▆▇█ по нормированной истории.
fn spark(vals: &VecDeque<f64>, width: usize) -> String {
    if vals.is_empty() {
        return String::new();
    }
    let max = vals.iter().copied().fold(0.0f64, f64::max);
    let chars = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let mut s = String::new();
    let start = vals.len().saturating_sub(width);
    for v in vals.iter().skip(start) {
        let idx = if max > 0.0 {
            ((v / max) * 7.0).round() as usize
        } else {
            0
        };
        s.push(chars[idx.min(7)]);
    }
    s
}

fn pct_s(part: u64, total: u64) -> String {
    if total == 0 {
        "—".into()
    } else {
        format!("{:.0} %", (part as f64 / total as f64) * 100.0)
    }
}

fn out_free(d: u64, lang: &str) -> String {
    crate::out::human_bytes_l(d, lang)
}

/// Обрезать строку до ширины терминала, считая только видимые символы
/// (ANSI-последовательности сохраняются целиком и в ширину не идут).
fn trunc(line: &str, width: usize) -> String {
    let mut out = String::new();
    let mut visible = 0usize;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // наша SGR-последовательность: ESC … 'm' — копируем целиком
            out.push('\x1b');
            for c2 in chars.by_ref() {
                out.push(c2);
                if c2 == 'm' {
                    break;
                }
            }
            continue;
        }
        out.push(c);
        visible += 1;
        if visible >= width {
            break;
        }
    }
    out.push_str(RESET);
    out
}

fn draw(stdout: &mut impl Write, lines: &[String], height: u16) -> io::Result<()> {
    queue!(stdout, terminal::Clear(ClearType::All))?;
    for (i, line) in lines.iter().take(height as usize).enumerate() {
        queue!(stdout, crossterm::cursor::MoveTo(0, i as u16), Print(line.as_str()))?;
    }
    queue!(stdout, crossterm::cursor::MoveTo(0, height.saturating_sub(1)))?;
    stdout.flush()
}