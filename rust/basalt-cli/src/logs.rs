//! `basalt logs` — журнал сервера Basalt (state-каталог менеджера,
//! server.log): хвост или слежение. Тот же журнал, что показывает карточка
//! «Журнал» панели; сервер, запущенный извне (терминал или run.sh), пишет туда
//! же, если его запускала панель или `basalt launch`. `basalt serve` печатает
//! вывод в своё окно и журнал не пишет.

use crate::{args, env::Env, i18n::tr, out};
use basalt_manager_panel::state;
use std::io::{Read, Seek, SeekFrom};
use std::time::Duration;

const VALUE_FLAGS: &[&str] = &["lines"];

pub fn help(lang: &str) -> String {
    let t = |ru: &str, en: &str| -> String { tr(lang, ru, en).to_string() };
    format!(
        "usage: basalt logs [--follow] [--lines N]\n\
         \n\
         {f}{tail}\n\
         {f}{follow}\n\
         {f}{lines}\n",
        f = "  ",
        tail = t("без флагов         последние строки журнала (по умолчанию 40)",
                 "no flags           the last log lines (default 40)"),
        follow = t("--follow           следить: новые строки по мере появления (Ctrl+C — выход)",
                   "--follow           watch: new lines as they appear (Ctrl+C to exit)"),
        lines = t("--lines N           сколько строк показать (по умолчанию 40)",
                  "--lines N          how many lines to show (default 40)"),
    )
}

pub fn run(env: &Env, argv: &[String]) -> i32 {
    let a = args::Args::parse(argv, VALUE_FLAGS);
    if a.has("help") || a.has("h") {
        print!("{}", help(&env.lang));
        return 0;
    }
    let unknown = a.unknown_flags(&["lines", "follow", "help", "h"]);
    if !unknown.is_empty() {
        out::err(&format!(
            "basalt logs: неизвестный флаг {} — см. `basalt logs --help`",
            unknown.join(", ")
        ));
        return 2;
    }
    let lines: usize = match a.value("lines") {
        Some(s) => match s.trim().parse::<usize>() {
            Ok(n) if n > 0 => n,
            _ => {
                out::err("--lines: ожидается положительное число");
                return 2;
            }
        },
        None => 40,
    };
    if !env.p.log.is_file() {
        out::msg(tr(&env.lang,
            "журнал пуст — сервер ещё не запускался из этого места",
            "the log is empty — the server has not run from here yet"));
        return 0;
    }
    if a.has("follow") {
        return follow(env, lines);
    }
    print!("{}", state::log_tail_lines(&env.p.log, lines));
    0
}

/// Следжение: дописывать новые байты файла; при обрезке (ротации) —
/// перечитать хвост.
fn follow(env: &Env, lines: usize) -> i32 {
    let mut pos = std::fs::metadata(&env.p.log).map(|m| m.len()).unwrap_or(0);
    // первый кадр — хвост, как без --follow
    print!("{}", state::log_tail_lines(&env.p.log, lines));
    loop {
        std::thread::sleep(Duration::from_millis(700));
        let Ok(mut f) = std::fs::File::open(&env.p.log) else { continue };
        let Ok(len) = f.metadata().map(|m| m.len()) else { continue };
        if len < pos {
            // файл обрезали/ротировали — новый хвост целиком
            pos = 0;
            print!("{}", state::log_tail_lines(&env.p.log, lines));
            continue;
        }
        if len == pos {
            continue;
        }
        if f.seek(SeekFrom::Start(pos)).is_err() {
            continue;
        }
        let mut buf = Vec::new();
        if f.read_to_end(&mut buf).is_err() {
            continue;
        }
        pos = len;
        // печатаем целыми строками (недописанный хвост подождёт до следующего кадра)
        let text = String::from_utf8_lossy(&buf);
        let mut printed = 0usize;
        for line in text.split_inclusive('\n') {
            print!("{line}");
            let _ = std::io::Write::flush(&mut std::io::stdout());
            printed += line.len();
        }
        let _ = printed;
    }
}