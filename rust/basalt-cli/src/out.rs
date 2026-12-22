//! Вывод команд: JSON, сообщения, таблицы и полоса прогресса закачки.
//!
//! Человекочитаемый вывод — без ANSI-цветов (его читают и агенты, и старые
//! консоли Windows); прогресс закачки — однострочное обновление через `\r`
//! с затиркой пробелами (ANSI-очистка строки есть не во всех консолях).

use serde_json::Value;
use std::io::Write;

/// Отпечатать JSON (pretty, как `--output json` у strata).
pub fn json(v: &Value) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string()));
}

/// Строка успеха в stdout (с переводом строки).
pub fn msg(s: &str) {
    println!("{s}");
}

/// Ошибка в stderr (код возврата ставит диспетчер).
pub fn err(s: &str) {
    eprintln!("{s}");
}

/// Таблица: заголовки и строки колонок; ширины — по максимуму.
pub fn table(headers: &[&str], rows: &[Vec<String>]) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let mut widths: Vec<usize> = headers.iter().map(|h| h.chars().count()).collect();
    for r in rows {
        for (i, c) in r.iter().enumerate() {
            if i < widths.len() {
                widths[i] = widths[i].max(c.chars().count());
            }
        }
    }
    let mut out = String::new();
    let head: Vec<String> = headers
        .iter()
        .zip(widths.iter())
        .map(|(h, w)| pad(h, *w))
        .collect();
    out.push_str(&head.join("  ").trim_end());
    out.push('\n');
    for r in rows {
        let line: Vec<String> = r
            .iter()
            .zip(widths.iter())
            .map(|(c, w)| pad(c, *w))
            .collect();
        out.push_str(&line.join("  ").trim_end());
        out.push('\n');
    }
    out
}

fn pad(s: &str, w: usize) -> String {
    let n = s.chars().count();
    let mut out = s.to_string();
    for _ in n..w {
        out.push(' ');
    }
    out
}

/// Полоса прогресса закачки: одна строка, обновляется через `\r`; хвост
/// предыдущего кадра затирается пробелами (безопасно для любой консоли).
pub struct Progress {
    width: usize,
    last_len: usize,
    active: bool,
}

impl Progress {
    pub fn new(width: usize) -> Progress {
        Progress { width, last_len: 0, active: false }
    }

    /// Кадр: `[#####-----]  42 % · 18.4 МБ/с · 11.6 ГБ / 27.5 ГБ`.
    pub fn draw(&mut self, got: u64, total: u64, rate: f64) {
        let frac = if total > 0 {
            (got as f64 / total as f64).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let filled = (frac * self.width as f64) as usize;
        let mut bar = String::from("[");
        for i in 0..self.width {
            bar.push(if i < filled { '#' } else { '-' });
        }
        bar.push(']');
        let line = format!(
            "{bar} {:>3} % · {} · {} / {}",
            (frac * 100.0) as u64,
            human_rate(rate),
            human_bytes(got),
            human_bytes(total),
        );
        if self.active {
            let _ = write!(std::io::stdout(), "\r{}", " ".repeat(self.last_len));
        }
        let _ = write!(std::io::stdout(), "\r{line}");
        let _ = std::io::stdout().flush();
        self.last_len = line.chars().count();
        self.active = true;
    }

    /// Закрыть строку переводом; повторный вызов ничего не печатает.
    pub fn finish(&mut self) {
        if self.active {
            println!();
            self.active = false;
        }
    }
}

/// «18.4 МБ/с» — скорость закачки.
pub fn human_rate(x: f64) -> String {
    if x <= 0.0 {
        return "—".to_string();
    }
    if x >= 1_073_741_824.0 {
        format!("{:.1} ГБ/с", x / 1_073_741_824.0)
    } else if x >= 1_048_576.0 {
        format!("{:.1} МБ/с", x / 1_048_576.0)
    } else if x >= 1024.0 {
        format!("{:.0} КБ/с", x / 1024.0)
    } else {
        format!("{x:.0} Б/с")
    }
}

/// «27.5 ГБ» — размер файла (одна единица, один знак после запятой).
pub fn human_bytes(n: u64) -> String {
    human_bytes_l(n, "ru")
}

/// Как human_bytes, но единицы по языку: английский GB/TB/MB/KB/B,
/// русский ГБ/ТБ/МБ/КБ/Б (для TUI-монитора с переключением языка).
pub fn human_bytes_l(n: u64, lang: &str) -> String {
    let en = lang != "ru";
    let f = n as f64;
    if f >= 1_099_511_627_776.0 {
        format!("{:.1} {}", f / 1_099_511_627_776.0, if en { "TB" } else { "ТБ" })
    } else if f >= 1_073_741_824.0 {
        format!("{:.1} {}", f / 1_073_741_824.0, if en { "GB" } else { "ГБ" })
    } else if f >= 1_048_576.0 {
        format!("{:.1} {}", f / 1_048_576.0, if en { "MB" } else { "МБ" })
    } else if f >= 1024.0 {
        format!("{:.0} {}", f / 1024.0, if en { "KB" } else { "КБ" })
    } else {
        format!("{n} {}", if en { "B" } else { "Б" })
    }
}

/// Спросить да/нет у пользователя (stdin); без интерактива — «нет».
pub fn confirm(question: &str) -> bool {
    print!("{question} [y/N] ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).unwrap_or(0) == 0 {
        return false;
    }
    matches!(line.trim().to_lowercase().as_str(), "y" | "yes" | "д" | "да")
}