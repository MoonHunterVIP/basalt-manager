//! TUI-монитор `basalt monitor` (crossterm): шесть видов, клавиши 1–6 и ←→,
//! `l` — выбор языка (ru/en), `?` — справка, `q`/Esc — диалог выхода (как у
//! Strata: «просто закрыть» или «закрыть и выгрузить модель»). Обновление —
//! раз в секунду.
//!
//! Раскладка и графика — в грамматике Strata, но с оранжевой палитрой Basalt:
//! шапка «BASALT · вид · адрес · модель · ● состояние», под ней строка
//! вкладок и правило `─`; контент отступом в один пробел; показатели —
//! карточками `╭─ Заголовок ─╮ │ … │ ╰───╯` сеткой в ряд (значение, подпись,
//! график), полосы — блоками `█░`, спарклайны — `▁▂▃▄▅▆▇█`, полоса активности
//! и таблицы как в обзоре Strata.
//!
//! Видов ровно столько, сколько данных у Basalt: обзор (железо + движок +
//! эксперты), сервер (модель, состояние, контекст), запросы (ток/с,
//! sparklines), железо (подробно), журнал (хвост server.log),
//! подключение (адрес, ключ, конфиги клиентов). Сервер монитор не запускал и
//! при выходе не останавливает.

use crate::env::Env;
use crate::i18n::tr;
use crate::monitor::{collect, gib, Snapshot};
use basalt_manager_panel::hw;
use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use crossterm::style::Print;
use crossterm::terminal::{self, Clear, ClearType};
use crossterm::{execute, queue};
use serde_json::Value;
use std::collections::VecDeque;
use std::io::{self, Write};
use std::time::Duration;

// Шесть видов: обзор (железо+движок+эксперты), сервер (модель/состояние/
// контекст), запросы (ток/с, sparklines), железо (подробно), журнал (хвост
// server.log), подключение (адрес, ключ, конфиги клиентов). «Движок»
// отдельным видом не дублируется — обзор и есть полный монитор.
const VIEWS: [&str; 6] = [
    "overview",
    "serving",
    "requests",
    "hardware",
    "logs",
    "connect",
];
const TICK: Duration = Duration::from_secs(1);
const HIST: usize = 120;

/// Локализованные единицы показателей — по тому же правилу ru/en, что и подписи
/// (иначе на английском интерфейсе проступают «ГБ/Вт/ток/с»).
fn gib_u(lang: &str) -> &'static str {
    if lang == "ru" { "ГБ" } else { "GB" }
}
fn tok_u(lang: &str) -> &'static str {
    if lang == "ru" { "ток/с" } else { "tok/s" }
}
fn watt_u(lang: &str) -> &'static str {
    if lang == "ru" { "Вт" } else { "W" }
}

// Палитра Basalt (ANSI RGB): акцент, приглушённый, успех, предупреждение, ошибка.
const RESET: &str = "\x1b[0m";
const ACCENT: &str = "\x1b[38;2;242;102;43m";
const MUTED: &str = "\x1b[38;2;148;165;186m";
const OKC: &str = "\x1b[38;2;65;215;135m";
const WARNC: &str = "\x1b[38;2;255;180;84m";
const BAD: &str = "\x1b[38;2;255;96;96m";

/// История для спарклайнов карточек: токены, чтение, загрузка GPU,
/// температура GPU, загрузка ЦП. Заносится каждым тиком монитора.
#[derive(Default)]
struct Hists {
    tok: VecDeque<f64>,
    pre: VecDeque<f64>,
    gpu: VecDeque<f64>,
    tmp: VecDeque<f64>,
    cpu: VecDeque<f64>,
}

fn push_opt(hist: &mut VecDeque<f64>, v: Option<f64>) {
    if let Some(v) = v {
        hist.push_back(v);
        while hist.len() > HIST {
            hist.pop_front();
        }
    }
}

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
    let mut hist = Hists::default();
    let mut quit = false;
    let mut was_running = false;
    let mut draw_err: Option<io::Error> = None;

    while !quit {
        let (snap, cpu) = collect(env, url, prev_cpu);
        prev_cpu = Some(cpu);
        was_running = snap.running;
        push_hist(&mut hist.tok, &snap, "tok_s");
        push_hist(&mut hist.pre, &snap, "prefill_tok_s");
        push_opt(&mut hist.gpu, snap.gpu_util);
        push_opt(&mut hist.tmp, snap.gpu_temp);
        push_opt(&mut hist.cpu, Some(snap.cpu));

        let local = url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost");
        let can_stop = ask_quit && snap.running && local;
        let n_opts = if can_stop { 3 } else { 1 };
        if let Some(d) = dialog.as_mut() {
            if *d >= n_opts {
                *d = n_opts - 1;
            }
        }

        let (w, h) = terminal::size().unwrap_or((80, 24));
        let lines = render(
            &snap, view, help, &hist, &lang, w as usize, h as usize, dialog, can_stop,
        );
        if let Err(e) = draw(&mut stdout, &lines, h as usize) {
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

/// Полный перерисов кадра: курсор в левый верхний угол, стирание, строки за
/// строкой. Тот же приём, что у Strata-монитора (Textual перерисовывает экран
/// целиком): экран монитора конечен, точечная дифф-отриска не нужна.
fn draw(stdout: &mut io::Stdout, lines: &[String], height: usize) -> io::Result<()> {
    queue!(stdout, MoveTo(0, 0), Clear(ClearType::All))?;
    for (i, l) in lines.iter().take(height).enumerate() {
        if i > 0 {
            queue!(stdout, MoveTo(0, i as u16))?;
        }
        queue!(stdout, Print(l))?;
    }
    stdout.flush()
}

fn shift(view: &str, delta: i32) -> &'static str {
    let i = VIEWS.iter().position(|v| *v == view).unwrap_or(0);
    let n = VIEWS.len() as i32;
    let j = (i as i32 + delta).rem_euclid(n) as usize;
    VIEWS[j]
}

fn push_hist(hist: &mut VecDeque<f64>, snap: &Snapshot, key: &str) {
    push_opt(
        hist,
        snap.metrics
            .as_ref()
            .and_then(|m| m.get(key))
            .and_then(|v| v.as_f64()),
    );
}

// ---------------------------------------------------------------- отрисовка

fn render(
    snap: &Snapshot,
    view: &str,
    help: bool,
    hist: &Hists,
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

    // Шапка как у Strata: BASALT · вид · адрес · модель · ● состояние, с
    // меткой [живой] у правого края
    let vidx = VIEWS.iter().position(|v| *v == view).unwrap_or(0);
    let state = if snap.running {
        format!("{OKC}● {}{RESET}", t("сервер работает", "server running"))
    } else {
        format!("{BAD}● {}{RESET}", t("сервер не запущен", "server not running"))
    };
    let m = snap.metrics.clone().unwrap_or_default();
    let model = match &snap.model {
        Some(mdl) => {
            let ctx = m.get("context").and_then(|v| v.as_i64());
            match ctx {
                Some(c) => format!("{mdl} {}", human_ctx(c)),
                None => mdl.clone(),
            }
        }
        None => "—".to_string(),
    };
    let view_name = t(view_ru(view), view_en(view));
    let head_full = format!(
        "{ACCENT}BASALT{RESET}  {ACCENT}{view_name}{RESET}   {MUTED}{}{RESET}   {model}   {state}",
        snap.url
    );
    let head_short = format!("{ACCENT}BASALT{RESET}  {ACCENT}{view_name}{RESET}   {state}");
    let head_mini = format!("{ACCENT}BASALT{RESET}  {ACCENT}{view_name}{RESET}");
    // в тесном терминале шапка теряет части по порядку (адрес, потом статус):
    // адрес и модель видны в карточках вида, а обрывать «http://127.0.0.1:8»
    // или «сервер не запуще» нельзя
    let head = if vis(&head_full) <= width {
        head_full
    } else if vis(&head_short) <= width {
        head_short
    } else {
        head_mini
    };
    if snap.running {
        let tag = format!("{MUTED}[{}] {RESET}", t("живой", "live"));
        if vis(&head) + vis(&tag) <= width {
            let pad = width - vis(&head) - vis(&tag);
            lines.push(format!("{head}{}{tag}", " ".repeat(pad)));
        } else {
            // метка «[живой]» втиснутая обрывалась скобкой — без неё лучше
            lines.push(head);
        }
    } else {
        lines.push(head);
    }
    // Вкладки — сразу под шапкой (как у Strata), контент с отступом в пробел
    lines.push(format!(" {}", nav_tabs(vidx, width.saturating_sub(1), lang)));
    lines.push(format!(" {}", rule(width.saturating_sub(1))));

    let mut body: Vec<String> = Vec::new();
    match view {
        "serving" => serving_view(&mut body, snap, &m, &t, lang, width),
        "requests" => requests_view(&mut body, snap, &m, hist, &t, lang, width),
        "hardware" => hardware_view(&mut body, snap, &t, lang, width),
        "logs" => logs_view(&mut body, snap, &t, width),
        "connect" => connect_view(&mut body, snap, &t, width),
        _ => overview_view(&mut body, snap, &m, hist, &t, lang, width),
    }
    for l in body {
        lines.push(if l.is_empty() { String::new() } else { format!(" {l}") });
    }

    // Футер на постоянном месте: тело дополняется или обрезается до постоянной
    // высоты (шапка + вкладки + правило сверху, подсказки и адрес LAN снизу),
    // поэтому вкладки и подсказки не скачут при переключении видов. Та же
    // идея, что у Strata (render.py резервирует место футера).
    if height > 0 {
        let target = height.saturating_sub(5);
        while lines.len() < target {
            lines.push(String::new());
        }
        if lines.len() > target {
            // обрыв посреди карточки выглядит как незакрытая рамка — режем
            // тело по последней пустой строке перед границей и доводим до неё
            let clean = (0..target).rev().find(|&i| lines[i].is_empty()).unwrap_or(target);
            lines.truncate(clean);
            while lines.len() < target {
                lines.push(String::new());
            }
        }
    }

    // Подсказки клавиш и адрес LAN — двумя строками в конце (как у Strata:
    // «1-7 views  / filter  … q quit» и «LAN http://… | 7 Connect»). В узком
    // терминале берём короткую версию: длинная обрезалась бы на середине слова.
    let hint_long = if can_stop {
        t("l язык · ? справка · q — выход со спросом", "l language · ? help · q asks: keep or stop")
    } else {
        t("l язык · ? справка · q выход", "l language · ? help · q quit")
    };
    let hint = if vis(&hint_long) + 1 <= width {
        hint_long
    } else {
        t("l язык · ? справка · q выход", "l language · ? help · q quit")
    };
    lines.push(format!(" {MUTED}{hint}{RESET}"));
    let lan = match &snap.lan_ip {
        Some(ip) => format!("{MUTED}LAN {ip}{RESET}"),
        None => format!("{MUTED}LAN —{RESET}"),
    };
    let key = if snap.key_on {
        format!("{} {}", t("ключ", "key"), format!("{OKC}{}{RESET}", t("включён", "on")))
    } else {
        format!("{} {}", t("ключ", "key"), format!("{MUTED}{}{RESET}", t("выключен", "off")))
    };
    lines.push(format!(" {lan}   ·   {key}"));

    // Справка — рамка по центру под правилом, та же грамматика, что у диалога
    // выхода: вписывать её в тело нельзя, иначе сквозь текст просвечивают
    // карточки вида.
    if help {
        let title = t("Справка", "Help");
        let rows: Vec<String> = vec![
            t(
                "1–6 — виды · ←/→ — переключение · l — язык (ru/en) · ? — справка · q/Esc — выход",
                "1–6 — views · ←/→ — switch · l — language (en/ru) · ? — help · q/Esc — quit",
            ),
            t(
                "Виды: 1 обзор · 2 сервер · 3 запросы · 4 железо · 5 журнал · 6 подключение",
                "Views: 1 overview · 2 server · 3 requests · 4 hardware · 5 logs · 6 connect",
            ),
            t(
                "Монитор не запускает и не останавливает сервер; журнал — server.log менеджера.",
                "The monitor neither starts nor stops the server; the log is the manager's server.log.",
            ),
        ];
        let inner = (width.saturating_sub(8)).clamp(28, 88);
        let bw = rows.iter().map(|r| vis(r)).max().unwrap_or(20).min(inner) + 4;
        let inner_w = bw.saturating_sub(4);
        let row = |s: &str| -> String {
            let fill = " ".repeat(inner_w.saturating_sub(vis(s)));
            format!("{ACCENT}│{RESET} {s}{fill} {ACCENT}│{RESET}")
        };
        let mut box_lines: Vec<String> = Vec::new();
        box_lines.push(format!("{}┌{}┐{}", ACCENT, "─".repeat(bw - 2), RESET));
        box_lines.push(row(&format!("{ACCENT}{title}{RESET}")));
        box_lines.push(row(""));
        for r in &rows {
            for w in wrap_words(r, inner_w) {
                box_lines.push(row(&format!("{MUTED}{w}{RESET}")));
            }
        }
        box_lines.push(row(""));
        box_lines.push(format!("{}└{}┘{}", ACCENT, "─".repeat(bw - 2), RESET));
        lines = stamp(lines, width, 3, width.saturating_sub(bw) / 2, &box_lines);
    }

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
        return stamp(lines, width, top, width.saturating_sub(bw) / 2, &box_lines);
    }

    lines.iter().map(|l| trunc(l, width)).collect()
}

/// Кадр поверх экрана: строки `box_lines` ставятся с строки `top` и колонки
/// `left`, нехватившие строки дополняются пустыми. Используется справкой и
/// диалогом выхода — оба оверлеи, а не часть тела вида.
fn stamp(lines: Vec<String>, width: usize, top: usize, left: usize, box_lines: &[String]) -> Vec<String> {
    let fill = " ".repeat(left);
    let mut out: Vec<String> = lines.iter().map(|l| trunc(l, width)).collect();
    while out.len() < top + box_lines.len() {
        out.push(String::new());
    }
    for (i, bl) in box_lines.iter().enumerate() {
        let row = top + i;
        if row < out.len() {
            out[row] = format!("{fill}{}", trunc(bl, width.saturating_sub(left)));
        }
    }
    out
}

/// Перенос строки по словам на видимую ширину `w` (справка: терминал бывает
/// узким). Строка подаётся без ANSI, цвет навешивает вызывающий.
fn wrap_words(s: &str, w: usize) -> Vec<String> {
    let w = w.max(1);
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in s.split(' ') {
        if cur.is_empty() {
            cur.push_str(word);
        } else if vis(&cur) + 1 + vis(word) <= w {
            cur.push(' ');
            cur.push_str(word);
        } else {
            out.push(std::mem::take(&mut cur));
            cur.push_str(word);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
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

    // Ширина набора вкладок [lo..=hi] с разделителем sep (по видимым символам).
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
    let hist = Hists::default();
    // высота 0 — без дополнения: снимок для пайпа/файла компактный, без
    // пустых строк до футера
    render(snap, view, false, &hist, lang, width, 0, None, false)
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

// ------------------------------------------------------------------ карточки

/// Одна карточка: заголовок в верхнем правиле (`╭─ Title ──╮`) и строки
/// содержимого (значение, подпись, график) — грамматика карточек Strata.
struct Card {
    title: String,
    rows: Vec<String>,
}

impl Card {
    fn new(title: String, rows: Vec<String>) -> Card {
        Card { title, rows }
    }
}

/// Карточки сеткой в ряд (до четырёх, как в обзоре Strata); следующая
/// четвёрка — новым рядом. Все карточки ряда одинаковой ширины и высоты.
fn card_row(cards: &[Card], width: usize) -> Vec<String> {
    let mut out = Vec::new();
    if cards.is_empty() {
        return out;
    }
    let per = (width / 26).clamp(1, 4).min(cards.len());
    for chunk in cards.chunks(per) {
        let n = chunk.len();
        let cw = ((width.saturating_sub(n - 1)) / n).max(14);
        let inner = cw.saturating_sub(4);
        let h = chunk.iter().map(|c| c.rows.len()).max().unwrap_or(3).max(3);
        out.push(
            chunk
                .iter()
                .map(|c| card_top(&c.title, cw))
                .collect::<Vec<_>>()
                .join(" "),
        );
        for r in 0..h {
            let cells: Vec<String> = chunk
                .iter()
                .map(|c| {
                    let txt = c.rows.get(r).cloned().unwrap_or_default();
                    let txt = trunc(&txt, inner);
                    let pad = inner.saturating_sub(vis(&txt));
                    format!("{MUTED}│{RESET} {txt}{} {MUTED}│{RESET}", " ".repeat(pad))
                })
                .collect();
            out.push(cells.join(" "));
        }
        out.push(
            chunk
                .iter()
                .map(|_| format!("{MUTED}╰{}╯{RESET}", "─".repeat(cw - 2)))
                .collect::<Vec<_>>()
                .join(" "),
        );
        out.push(String::new());
    }
    // последний пустый разделитель рядов не нужен
    if out.last().map(String::is_empty).unwrap_or(false) {
        out.pop();
    }
    out
}

/// Верх карточки: левая часть правила — акцентом и с заголовком, остаток —
/// приглушённым: `╭─ Скорость ─────╮` (грамматика правила Strata).
fn card_top(title: &str, w: usize) -> String {
    let label = format!("─ {title} ");
    let rest = w.saturating_sub(label.chars().count() + 2);
    format!(
        "{ACCENT}╭{label}{RESET}{MUTED}{}╮{RESET}",
        "─".repeat(rest.max(1))
    )
}

// -------------------------------------------------------------------- виды

/// Обзор: карточки показателей (движок + GPU + ЦП) — как верхняя сетка
/// обзора Strata; ниже — полоса состояния движка, эксперты и запросы.
fn overview_view(
    body: &mut Vec<String>,
    snap: &Snapshot,
    m: &Value,
    hist: &Hists,
    t: &dyn Fn(&str, &str) -> String,
    lang: &str,
    width: usize,
) {
    let tok = m.get("tok_s").and_then(|v| v.as_f64());
    let pre = m.get("prefill_tok_s").and_then(|v| v.as_f64());
    let done = m.get("requests").and_then(|v| v.as_i64());

    let mut cards = vec![
        Card::new(
            t("Скорость", "Speed"),
            vec![
                match tok {
                    Some(v) => format!("{ACCENT}{} {}{RESET}", fmt1(v), tok_u(lang)),
                    None => t("ожидает запроса", "waiting for a request").into(),
                },
                t("завершённых", "completed") + &format!(
                    " {}",
                    done.map(|n| num(n, lang)).unwrap_or_else(|| "—".into())
                ),
                history_spark(m, "history_tok_s", &hist.tok, width / 4),
            ],
        ),
        Card::new(
            t("Чтение", "Reading"),
            vec![
                match pre {
                    Some(v) => format!("{} {}", fmt1(v), tok_u(lang)),
                    None => "—".into(),
                },
                t("предзаполнение промпта", "prompt prefill"),
                history_spark(m, "history_prefill", &hist.pre, width / 4),
            ],
        ),
        Card::new(
            t("Загрузка GPU", "GPU load"),
            vec![
                match snap.gpu_util {
                    Some(v) => format!("{} %", fmt1(v)),
                    None => "—".into(),
                },
                snap.gpu_name.clone().unwrap_or_else(|| "—".into()),
                bar(snap.gpu_util, width / 4),
            ],
        ),
        Card::new(
            t("VRAM", "VRAM"),
            vec![
                match (snap.gpu_mem_used, snap.gpu_mem_total) {
                    (Some(u), Some(tt)) => format!("{:.1} / {:.1} {}", gib(u), gib(tt), gib_u(lang)),
                    _ => "—".into(),
                },
                m.get("expert_cache_gib")
                    .and_then(|v| v.as_f64())
                    .map(|v| format!("{} · {v:.0} {}", t("эксперты", "experts"), gib_u(lang)))
                    .unwrap_or_else(|| t("эксперты", "experts").into()),
                match (snap.gpu_mem_used, snap.gpu_mem_total) {
                    (Some(u), Some(tt)) if tt > 0 => bar(Some(u as f64 * 100.0 / tt as f64), width / 4),
                    _ => " ".repeat(1),
                },
            ],
        ),
        Card::new(
            t("Температура GPU", "GPU temp"),
            vec![
                match snap.gpu_temp {
                    Some(v) => format!("{} °C", fmt1(v)),
                    None => "—".into(),
                },
                String::new(),
                spark(&hist.tmp, width / 4),
            ],
        ),
        Card::new(
            t("Мощность GPU", "GPU power"),
            vec![
                match snap.gpu_power {
                    Some(v) => format!("{} {}", fmt1(v), watt_u(lang)),
                    None => "—".into(),
                },
                String::new(),
                String::new(),
            ],
        ),
        Card::new(
            t("ЦП", "CPU"),
            vec![
                format!("{} %", fmt1(snap.cpu)),
                format!(
                    "{} {:.1} / {:.0} {}",
                    t("память", "memory"),
                    gib(snap.ram_total.saturating_sub(snap.ram_free)),
                    gib(snap.ram_total),
                    gib_u(lang)
                ),
                bar(Some(snap.cpu), width / 4),
            ],
        ),
    ];
    // Эксперты: сколько слотов экспертов в памяти движка (данные самого
    // движка — expert_slots/expert_total из /metrics)
    let (eslots, etotal) = (
        m.get("expert_slots").and_then(|v| v.as_i64()),
        m.get("expert_total").and_then(|v| v.as_i64()),
    );
    cards.push(Card::new(
        t("Эксперты", "Experts"),
        vec![
            match (eslots, etotal) {
                (Some(s), Some(tt)) if tt > 0 => format!("{}/{}", num(s, lang), num(tt, lang)),
                _ => "—".into(),
            },
            format!(
                "{} {}{} · {} {}{}",
                t("VRAM", "VRAM"),
                m.get("expert_cache_gib").and_then(|v| v.as_f64()).map(fmt1).unwrap_or_else(|| "—".into()),
                if m.get("expert_cache_gib").and_then(|v| v.as_f64()).is_some() { format!(" {}", gib_u(lang)) } else { String::new() },
                t("ОЗУ", "RAM"),
                m.get("ram_experts_gib").and_then(|v| v.as_f64()).map(fmt1).unwrap_or_else(|| "—".into()),
                if m.get("ram_experts_gib").and_then(|v| v.as_f64()).is_some() { format!(" {}", gib_u(lang)) } else { String::new() },
            ),
            match (eslots, etotal) {
                (Some(s), Some(tt)) if tt > 0 => bar(Some(s as f64 * 100.0 / tt as f64), width / 4),
                _ => " ".repeat(1),
            },
        ],
    ));
    body.extend(card_row(&cards, width));

    // Состояние движка — как строка «Model state» Strata: подпись и полоса
    // из блоков; полосу считает сам движок (load), readiness — состояние ready
    let state = m.get("state").and_then(|v| v.as_str()).unwrap_or("—");
    body.push(
        t("Состояние движка", "Engine state")
            + &format!(
                "  {state}{}  {}",
                match m.get("phase").and_then(|v| v.as_str()) {
                    Some(p) if !p.is_empty() => format!(" · {p}"),
                    _ => String::new(),
                },
                bar(
                    m.get("load").and_then(|v| v.as_f64()).or(match state {
                        "ready" => Some(100.0),
                        "loading" => Some(0.0),
                        _ => None,
                    }),
                    40
                )
            ),
    );
}

/// Вид «сервер»: карточка модели/контекста и полоса состояния (как Serving).
fn serving_view(
    body: &mut Vec<String>,
    snap: &Snapshot,
    m: &Value,
    t: &dyn Fn(&str, &str) -> String,
    lang: &str,
    width: usize,
) {
    let ctx = m.get("context").and_then(|v| v.as_i64());
    let state = m.get("state").and_then(|v| v.as_str()).unwrap_or("—");
    body.extend(card_row(
        &[
            Card::new(
                t("Модель", "Model"),
                vec![
                    format!("{ACCENT}{}{RESET}", snap.model.clone().unwrap_or_else(|| "—".into())),
                    format!(
                        "{} {}",
                        t("контекст", "context"),
                        ctx.map(|c| human_ctx(c)).unwrap_or_else(|| "—".into())
                    ),
                    String::new(),
                ],
            ),
            Card::new(
                t("Состояние", "State"),
                vec![
                    t_state(state, lang).into(),
                    bar(
                        m.get("load").and_then(|v| v.as_f64()).or(match state {
                            "ready" => Some(100.0),
                            _ => None,
                        }),
                        20
                    ),
                    t("завершённых", "completed") + &format!(
                        " {}",
                        m.get("requests")
                            .and_then(|v| v.as_i64())
                            .map(|n| num(n, lang))
                            .unwrap_or_else(|| "—".into())
                    ),
                ],
            ),
        ],
        width,
    ));
    // В узком терминале информационные строки распадаются пополам: иначе
    // «режим эт…» или IP обрезаются на середине и данные теряются.
    let mode = if snap.mode == "remote" {
        t("по сети", "over network")
    } else {
        t("этот компьютер", "this computer")
    };
    let addr = format!("{}: {}", t("адрес", "address"), snap.url);
    let mode_line = format!("{} {}", t("режим", "mode"), mode);
    let both = format!("{addr}   {mode_line}");
    if vis(&both) <= width {
        body.push(both);
    } else {
        body.push(addr);
        body.push(mode_line);
    }
    let key_line = format!(
        "{}: {}",
        t("ключ доступа", "access key"),
        if snap.key_on {
            format!("{OKC}{}", t("включён", "on"))
        } else {
            format!("{MUTED}{}", t("выключен", "off"))
        }
    );
    let lan_line = format!(
        "{} {}",
        t("по сети", "over LAN"),
        match &snap.lan_ip {
            Some(ip) => ip.clone(),
            None => "—".to_string(),
        }
    );
    let both = format!("{key_line}   {lan_line}");
    if vis(&both) <= width {
        body.push(both);
    } else {
        body.push(key_line);
        body.push(lan_line);
    }
}

/// Вид «запросы»: крупные показатели как у Strata (спидометр цифрами в
/// карточках) + таблица последних.
fn requests_view(
    body: &mut Vec<String>,
    _snap: &Snapshot,
    m: &Value,
    hist: &Hists,
    t: &dyn Fn(&str, &str) -> String,
    lang: &str,
    width: usize,
) {
    let tok = m.get("tok_s").and_then(|v| v.as_f64());
    let pre = m.get("prefill_tok_s").and_then(|v| v.as_f64());
    let best = m.get("best_decode").and_then(|v| v.as_f64());
    let best_pre = m.get("best_prefill").and_then(|v| v.as_f64());
    let (cur, cap) = (
        m.get("expert_slots").and_then(|v| v.as_i64()),
        m.get("expert_total").and_then(|v| v.as_i64()),
    );
    let mut cards = vec![
        Card::new(
            t("Генерация", "Generation"),
            vec![
                match tok {
                    Some(v) => format!("{ACCENT}{}{RESET}", fmt1(v)),
                    None => "—".into(),
                },
                t("токенов в секунду", "tokens per second"),
                history_spark(m, "history_tok_s", &hist.tok, width / 3),
            ],
        ),
        Card::new(
            t("Чтение", "Reading"),
            vec![
                match pre {
                    Some(v) => format!("{ACCENT}{}{RESET}", fmt1(v)),
                    None => "—".into(),
                },
                t("токенов в секунду", "tokens per second"),
                history_spark(m, "history_prefill", &hist.pre, width / 3),
            ],
        ),
        Card::new(
            t("Рекорды", "Best"),
            vec![
                match best {
                    Some(v) => format!("{} {} {}", t("генерация", "decode"), fmt1(v), tok_u(lang)),
                    None => t("генерация", "decode") + " —",
                },
                match best_pre {
                    Some(v) => format!("{} {} {}", t("чтение", "prefill"), fmt1(v), tok_u(lang)),
                    None => t("чтение", "prefill") + " —",
                },
                String::new(),
            ],
        ),
    ];
    if let (Some(s), Some(tt)) = (cur, cap) {
        if tt > 0 {
            cards.push(Card::new(
                t("Эксперты", "Experts"),
                vec![
                    format!("{} {}", num(s, lang), num(tt, lang)),
                    t("слотов в памяти", "slots in memory"),
                    bar(Some(s as f64 * 100.0 / tt as f64), width / 3),
                ],
            ));
        }
    }
    body.extend(card_row(&cards, width));
}

/// Вид «железо»: карточки GPU/ЦП/памяти/диска с полосами и спарклайнами.
fn hardware_view(
    body: &mut Vec<String>,
    snap: &Snapshot,
    t: &dyn Fn(&str, &str) -> String,
    lang: &str,
    width: usize,
) {
    body.extend(card_row(
        &[
            Card::new(
                t("Загрузка GPU", "GPU load"),
                vec![
                    match snap.gpu_util {
                        Some(v) => format!("{} %", fmt1(v)),
                        None => "—".into(),
                    },
                    snap.gpu_name.clone().unwrap_or_else(|| "—".into()),
                    bar(snap.gpu_util, 20),
                ],
            ),
            Card::new(
                t("VRAM", "VRAM"),
                vec![
                    match (snap.gpu_mem_used, snap.gpu_mem_total) {
                        (Some(u), Some(tt)) => format!("{:.1} / {:.1} {}", gib(u), gib(tt), gib_u(lang)),
                        _ => "—".into(),
                    },
                    String::new(),
                    match (snap.gpu_mem_used, snap.gpu_mem_total) {
                        (Some(u), Some(tt)) if tt > 0 => {
                            bar(Some(u as f64 * 100.0 / tt as f64), 20)
                        }
                        _ => " ".repeat(1),
                    },
                ],
            ),
            Card::new(
                t("Температура", "Temperature"),
                vec![
                    match snap.gpu_temp {
                        Some(v) => format!("GPU {} °C", fmt1(v)),
                        None => "GPU —".into(),
                    },
                    match snap.gpu_power {
                        Some(v) => format!("{} {}", fmt1(v), watt_u(lang)),
                        None => format!("— {}", watt_u(lang)),
                    },
                    String::new(),
                ],
            ),
            Card::new(
                t("ЦП", "CPU"),
                vec![
                    format!("{} %", fmt1(snap.cpu)),
                    format!("{} × {}", snap.cpu_model, snap.cpu_count),
                    bar(Some(snap.cpu), 20),
                ],
            ),
        ],
        width,
    ));
    let ram_used = snap.ram_total.saturating_sub(snap.ram_free);
    let cards2 = [
        Card::new(
            t("Память", "Memory"),
            vec![
                format!("{} / {:.0} {}", fmt1(gib(ram_used)), gib(snap.ram_total), gib_u(lang)),
                t("занято из общего объёма", "used of the total"),
                if snap.ram_total > 0 {
                    bar(Some(ram_used as f64 * 100.0 / snap.ram_total as f64), 20)
                } else {
                    " ".repeat(1)
                },
            ],
        ),
        Card::new(
            t("Диск моделей", "Model disk"),
            vec![
                match snap.disk_free {
                    Some(v) => format!("{} {} {}", t("свободно", "free"), fmt1(gib(v)), gib_u(lang)),
                    None => format!("{MUTED}{}{RESET}", t("данные недоступны", "data unavailable")),
                },
                t("свободно в каталоге моделей", "free in the models folder"),
                String::new(),
            ],
        ),
        Card::new(
            t("Система", "System"),
            vec![
                snap.os.clone(),
                snap.kernel.clone(),
                String::new(),
            ],
        ),
    ];
    body.extend(card_row(&cards2, width));
    let _ = lang;
}

/// Вид «журнал»: хвост server.log — с отступом и подсветкой WARN/ERROR.
fn logs_view(body: &mut Vec<String>, snap: &Snapshot, t: &dyn Fn(&str, &str) -> String, _w: usize) {
    let lines: Vec<&str> = snap.log_tail.lines().collect();
    if lines.is_empty() {
        body.push(format!(
            "{MUTED}{}{RESET}",
            t("в журнале пока ничего нет", "the log is empty so far")
        ));
        return;
    }
    for line in lines {
        let colored = if line.contains("ERROR") || line.contains("CRITICAL") {
            format!("{BAD}{line}{RESET}")
        } else if line.contains("WARNING") || line.contains("WARN") {
            format!("{WARNC}{line}{RESET}")
        } else {
            format!("{MUTED}{line}{RESET}")
        };
        body.push(colored);
    }
}

/// Вид «подключение»: адрес, ключ, конфиги клиентов (как Connect у Strata).
fn connect_view(body: &mut Vec<String>, snap: &Snapshot, t: &dyn Fn(&str, &str) -> String, w: usize) {
    let key_state = if snap.key_on {
        format!("{OKC}{}{RESET}", t("включён", "on"))
    } else {
        format!("{MUTED}{}{RESET}", t("выключен", "off"))
    };
    body.extend(card_row(
        &[
            Card::new(
                t("Сервер", "Server"),
                vec![
                    format!("{ACCENT}{}{RESET}", snap.url),
                    match &snap.lan_ip {
                        Some(ip) => format!("{}  http://{ip}{}", t("по сети", "over LAN"), url_port(&snap.url)),
                        None => t("по сети", "over LAN") + " —",
                    },
                    t("режим", "mode")
                        + &format!(
                            " {}",
                            if snap.mode == "remote" {
                                t("по сети", "over network")
                            } else {
                                t("этот компьютер", "this computer")
                            }
                        ),
                ],
            ),
            Card::new(
                t("Ключ доступа", "Access key"),
                vec![
                    key_state,
                    t("нужен для обращений к серверу", "required to reach the server"),
                    String::new(),
                ],
            ),
        ],
        w,
    ));
    for c in &snap.clients {
        let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("?");
        let path = c.get("where").and_then(|v| v.as_str()).unwrap_or("?");
        let written = c.get("written").and_then(|v| v.as_bool()).unwrap_or(false);
        let mark = if written {
            format!("{OKC}[{}] {RESET}", t("настроен", "configured"))
        } else {
            format!("{MUTED}[{}] {RESET}", t("нет файла", "no file"))
        };
        body.push(format!("{name}  {path}  {mark}"));
    }
}

/// Порт из адреса сервера (`http://host:8080` → `:8080`), пусто если не именуется.
fn url_port(url: &str) -> String {
    let tail = url.rsplit('/').next().unwrap_or("");
    match tail.rsplit_once(':') {
        Some((_, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => format!(":{p}"),
        _ => String::new(),
    }
}

// ------------------------------------------------------------------ графики

/// Спарклайн из истории самого движка (`history_tok_s`/`history_prefill` из
/// /metrics); если движок историю не отдаёт — из собственных замеров монитора.
fn history_spark(m: &Value, key: &str, local: &std::collections::VecDeque<f64>, width: usize) -> String {
    let arr: Vec<f64> = m
        .get(key)
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_f64()).collect())
        .unwrap_or_default();
    if arr.is_empty() {
        return spark(local, width);
    }
    spark_slice(&arr, width)
}

/// Спарклайн из блока `▁…█` (как спарклайны Strata). Нет данных — прочерк.
fn spark(vals: &std::collections::VecDeque<f64>, width: usize) -> String {
    let v: Vec<f64> = vals.iter().cloned().collect();
    spark_slice(&v, width)
}

fn spark_slice(v: &[f64], width: usize) -> String {
    const RAMP: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    if v.is_empty() {
        return format!("{MUTED}{}{RESET}", "—");
    }
    let take = v.len().min(width.max(8));
    let tail = &v[v.len() - take..];
    let min = tail.iter().cloned().fold(f64::INFINITY, f64::min);
    let max = tail.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let mut s = String::new();
    for x in tail {
        let idx = if max > min {
            (((x - min) / (max - min)) * 7.0).round() as usize
        } else {
            4
        };
        s.push(RAMP[idx.min(7)]);
    }
    format!("{ACCENT}{s}{RESET}")
}

/// Полоса из блоков `█` поверх `░` (как бары Strata). Нет значения — прочерк.
fn bar(value: Option<f64>, width: usize) -> String {
    let width = width.max(8);
    match value {
        Some(v) => {
            let filled = ((v.clamp(0.0, 100.0) / 100.0) * width as f64).round() as usize;
            format!(
                "{ACCENT}{}{RESET}{MUTED}{}{RESET}",
                "█".repeat(filled),
                "░".repeat(width - filled)
            )
        }
        None => format!("{MUTED}{}{RESET}", "░".repeat(width)),
    }
}

// -------------------------------------------------------------- форматирование

/// Контекст человека: 131072 → «128K», 4096 → «4K».
fn human_ctx(tokens: i64) -> String {
    if tokens >= 1024 {
        let k = tokens / 1024;
        format!("{k}K")
    } else {
        tokens.to_string()
    }
}

fn t_state(state: &str, lang: &str) -> String {
    if lang != "ru" {
        return state.to_string();
    }
    match state {
        "ready" => "готов".into(),
        "loading" => "загрузка модели".into(),
        "generating" => "генерация".into(),
        "processing" => "обработка".into(),
        "idle" => "ожидание".into(),
        _ => "—".into(),
    }
}

/// Видимая длина строки без ANSI-последовательностей.
fn vis(s: &str) -> usize {
    let mut n = 0;
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\x1b' {
            if it.peek() == Some(&'[') {
                it.next();
                for c2 in it.by_ref() {
                    if (c2 as u32) >= 64 && (c2 as u32) <= 126 {
                        break;
                    }
                }
            }
            continue;
        }
        n += 1;
    }
    n
}

/// Обрезка по видимой ширине с сохранением ANSI-последовательностей.
fn trunc(s: &str, width: usize) -> String {
    if vis(s) <= width {
        return s.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\x1b' {
            out.push(c);
            if it.peek() == Some(&'[') {
                out.push(it.next().unwrap());
                for c2 in it.by_ref() {
                    out.push(c2);
                    if (c2 as u32) >= 64 && (c2 as u32) <= 126 {
                        break;
                    }
                }
            }
            continue;
        }
        if used >= width {
            break;
        }
        out.push(c);
        used += 1;
    }
    out
}

fn fmt1(v: f64) -> String {
    if v >= 10.0 {
        format!("{:.0}", v)
    } else {
        format!("{v:.1}")
    }
}

/// Целое с разделителем разрядов как в панели: 1460 → «1 460» (ru) / «1,460» (en).
fn num(n: i64, lang: &str) -> String {
    let digits = n.to_string();
    let sep = if lang == "ru" { ' ' } else { ',' };
    let mut out = String::new();
    for (i, c) in digits.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(sep);
        }
        out.push(c);
    }
    out.chars().rev().collect()
}
   
#[cfg(test)]
mod tests {
    use super::*;

    /// Снимок-заглушка: живой сервер тестам не нужен, проверяем отрисовку.
    fn snap() -> Snapshot {
        Snapshot {
            url: "http://127.0.0.1:8137".into(),
            running: true,
            model: Some("Model-7B.basalt".into()),
            cpu: 12.5,
            cpu_model: "Test CPU".into(),
            cpu_count: 8,
            ram_total: 16 << 30,
            ram_free: 8 << 30,
            gpu_name: Some("Test GPU".into()),
            gpu_util: Some(42.0),
            gpu_mem_total: Some(12 << 30),
            gpu_mem_used: Some(4 << 30),
            gpu_temp: Some(61.0),
            gpu_power: Some(120.0),
            disk_free: Some(100 << 30),
            os: "Linux".into(),
            kernel: "6.0".into(),
            lan_ip: Some("192.168.1.1".into()),
            mode: "local".into(),
            key_on: false,
            metrics: None,
            log_tail: String::new(),
            clients: Vec::new(),
        }
    }

    #[test]
    fn wrap_words_stays_within_width() {
        let lines = wrap_words("альфа бета гамма дельта эталон", 10);
        assert!(lines.len() > 1);
        assert!(lines.iter().all(|l| vis(l) <= 10), "{lines:?}");
        assert_eq!(lines.join(" "), "альфа бета гамма дельта эталон");
    }

    #[test]
    fn help_overlay_is_a_box_within_width() {
        for width in [100usize, 60] {
            let lines = render(&snap(), "overview", true, &Hists::default(), "ru", width, 30, None, false);
            assert!(lines.iter().any(|l| l.contains("Справка")));
            assert!(lines.iter().any(|l| l.contains('┌') && l.contains('┐')));
            assert!(lines.iter().all(|l| vis(l) <= width), "ширина {width}: {:?}", lines.iter().map(|l| vis(l)).collect::<Vec<_>>());
        }
    }

    #[test]
    fn help_overlay_does_not_move_tabs_or_footer() {
        let off = render(&snap(), "overview", false, &Hists::default(), "ru", 100, 30, None, false);
        let on = render(&snap(), "overview", true, &Hists::default(), "ru", 100, 30, None, false);
        assert_eq!(off[1], on[1], "строка вкладок не должна двигаться");
        assert_eq!(off.last(), on.last(), "футер не должен двигаться");
    }
}
