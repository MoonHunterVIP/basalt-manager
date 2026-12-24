//! Мелкие форматтеры, повторяющие поведение Python (единицы 1000, «18.4 ГБ»).
/// Единицы для языка: русские — кириллица, остальные — латиница.
fn units(lang: &str) -> [&'static str; 5] {
    if lang == "ru" {
        ["Б", "КБ", "МБ", "ГБ", "ТБ"]
    } else {
        ["B", "KB", "MB", "GB", "TB"]
    }
}

/// Python: `human()` — «18 425 226 881» → «18.4 ГБ». Байты без дробей.
pub fn human(n: i64, lang: &str) -> String {
    let u = units(lang);
    let mut v = n as f64;
    for (i, unit) in u.iter().enumerate() {
        if v.abs() < 1000.0 || i == u.len() - 1 {
            return if i == 0 {
                format!("{v:.0} {unit}")
            } else {
                format!("{v:.1} {unit}")
            };
        }
        v /= 1000.0;
    }
    format!("{v:.1} {}", u[4])
}

/// Python: `round(x, 1)`. Полшага Python округляет к чётному, Rust — от нуля;
/// расходится только на точных «.x5», на долях процента этого не бывает.
pub fn round1(x: f64) -> f64 {
    if !x.is_finite() {
        return 0.0;
    }
    (x * 10.0).round() / 10.0
}

/// Имя файла, безопасное для склейки с папкой: только последняя компонента
/// пути (разделители и «..» отбрасываются). Для имён, приходящих из запросов
/// (удаление модели, добавление пака в каталог): они складываются с папкой
/// моделей и не должны уводить её за пределы. Пустое/«..» — None.
pub(crate) fn safe_file_name(s: &str) -> Option<String> {
    let t = s.trim();
    let name = std::path::Path::new(t).file_name().and_then(|n| n.to_str())?;
    if name.is_empty() || name == ".." {
        return None;
    }
    Some(name.to_string())
}

/// Число в JSON: NaN и бесконечность `json.dumps` печатает как `NaN`/`Infinity`,
/// `serde_json` на них роняет сериализацию. Деления в снимке накрыты этим.
pub fn num(x: f64) -> serde_json::Value {
    if x.is_finite() {
        serde_json::Value::from(x)
    } else {
        serde_json::Value::Null
    }
}

/// Python: `slug` — суффикс `.basalt` (без учёта регистра) срезается, затем
/// всё вне `[0-9A-Za-zА-Яа-я]` становится дефисами. Ё/ё в класс НЕ входят —
/// как и в Python-символьном классе.
pub fn slug(name: &str) -> String {
    let mut s = name;
    let b = s.as_bytes();
    // сравнение побайтовое: срез по «len-7» может попасть внутрь символа,
    // если строка не заканчивается на .basalt
    if b.len() >= 7 && b[b.len() - 7..].eq_ignore_ascii_case(b".basalt") {
        // отбрасываем ровно 7 ASCII-байт — граница символа гарантирована
        s = std::str::from_utf8(&b[..b.len() - 7]).unwrap_or(name);
    }
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() || ('А'..='я').contains(&ch) {
            out.extend(ch.to_lowercase());
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    let s = out.trim_matches('-').to_string();
    if s.is_empty() {
        "model".to_string()
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::slug;

    #[test]
    fn слаг_как_у_python() {
        // Векторы получены запуском Python-панели (tools/extract-pages.py
        // импортирует модуль в песочнице)
        assert_eq!(slug("Zzz-Test-7B.basalt"), "zzz-test-7b");
        assert_eq!(slug("Ёлка-Модель.BASALT"), "лка-модель", "Ё вне класса, суффикс режется");
        assert_eq!(slug("модель-ёжка"), "модель-жка", "ё вне класса");
        assert_eq!(slug("Qwen4-35B.basalt"), "qwen4-35b");
        assert_eq!(slug(".basalt"), "model");
        assert_eq!(slug(""), "model");
    }
}
