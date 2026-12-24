//! Статические ассеты: семь страниц интерфейса, значок панели, каталоги
//! моделей и словарь псевдонимов.
//!
//! Страницы кладёт сюда `build.rs`: он подставляет блок логотипов и жмёт gzip,
//! поэтому в бинарнике лежат уже готовые к отдаче байты — обычная версия и
//! версия с `Content-Encoding: gzip` (выбор по `Accept-Encoding`, как в
//! Python-версии, где страница тоже уходит сжатой, если браузер его принимает).

/// Одна страница в двух видах: обычном и gzip (байты из `OUT_DIR`).
macro_rules! page {
    ($code:literal, $plain:ident, $gz:ident) => {
        const $plain: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/page-", $code, ".html.plain"));
        const $gz: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/page-", $code, ".html.gz"));
    };
}

page!("ru", PAGE_RU, PAGE_RU_GZ);
page!("en", PAGE_EN, PAGE_EN_GZ);
page!("es", PAGE_ES, PAGE_ES_GZ);
page!("it", PAGE_IT, PAGE_IT_GZ);
page!("ko", PAGE_KO, PAGE_KO_GZ);
page!("tr", PAGE_TR, PAGE_TR_GZ);
page!("zh", PAGE_ZH, PAGE_ZH_GZ);

/// Каталог моделей по языкам: `catalog-<язык>.json` кладёт `tools/extract-pages.py`.
macro_rules! catalog {
    ($code:literal, $name:ident) => {
        const $name: &str = include_str!(concat!(env!("OUT_DIR"), "/catalog-", $code, ".json"));
    };
}

catalog!("ru", CATALOG_RU);
catalog!("en", CATALOG_EN);
catalog!("es", CATALOG_ES);
catalog!("it", CATALOG_IT);
catalog!("ko", CATALOG_KO);
catalog!("tr", CATALOG_TR);
catalog!("zh", CATALOG_ZH);

/// «файл модели -> псевдоним» — словарь `CATALOG_BY_FILE` Python-версии.
const ALIAS_BY_FILE: &str = include_str!(concat!(env!("OUT_DIR"), "/alias-by-file.json"));

const ICON_SVG: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mark.svg"));

/// Языки интерфейса: код, подпись для переключателя, имя файла страницы.
/// Порядок и набор совпадают с `UI_LANGS` и `const LANGS` из JS Python-версии
/// (проверяет тест `языков_семь_и_они_те_же`). Подписи страниц не используют —
/// они уже вшиты в HTML; понадобятся меню трейя в партии 6.
#[allow(dead_code)]
pub const LANGS: [(&str, &str, &str); 7] = [
    ("ru", "Русский", "page-ru.html"),
    ("en", "English", "page-en.html"),
    ("es", "Español", "page-es.html"),
    ("it", "Italiano", "page-it.html"),
    ("ko", "한국어", "page-ko.html"),
    ("tr", "Türkçe", "page-tr.html"),
    ("zh", "中文", "page-zh.html"),
];

/// Страница языка в двух видах: (обычная, gzip). Неизвестный язык — русский.
pub fn page(lang: &str) -> (&'static [u8], &'static [u8]) {
    match lang {
        "en" => (PAGE_EN, PAGE_EN_GZ),
        "es" => (PAGE_ES, PAGE_ES_GZ),
        "it" => (PAGE_IT, PAGE_IT_GZ),
        "ko" => (PAGE_KO, PAGE_KO_GZ),
        "tr" => (PAGE_TR, PAGE_TR_GZ),
        "zh" => (PAGE_ZH, PAGE_ZH_GZ),
        _ => (PAGE_RU, PAGE_RU_GZ),
    }
}

/// Каталог моделей на языке (JSON-массив в строке).
pub fn catalog(lang: &str) -> &'static str {
    match lang {
        "en" => CATALOG_EN,
        "es" => CATALOG_ES,
        "it" => CATALOG_IT,
        "ko" => CATALOG_KO,
        "tr" => CATALOG_TR,
        "zh" => CATALOG_ZH,
        _ => CATALOG_RU,
    }
}

/// Полный словарь «файл на диске -> запись каталога» (Python: `CATALOG_BY_FILE`):
/// нужны байты паков для проверки «докачан ли файл» (партия 3).
pub(crate) fn by_file_raw() -> &'static str {
    ALIAS_BY_FILE
}

/// Значок панели (SVG).
pub(crate) fn icon() -> &'static [u8] {
    ICON_SVG
}

/// Принимает ли браузер gzip (`Accept-Encoding`), — страница лежит уже
/// сжатой, см. `build.rs`. Язык так не выбираем: в Python он берётся из
/// `?lang=` и настроек, и мы держим ту же логику.
pub(crate) fn accepts_gzip(accept_encoding: Option<&str>) -> bool {
    accept_encoding
        .unwrap_or("")
        .split(',')
        .map(|s| s.trim().split(';').next().unwrap_or("").trim())
        .any(|t| t.eq_ignore_ascii_case("gzip"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn языков_семь_и_они_те_же() {
        let codes: Vec<&str> = LANGS.iter().map(|l| l.0).collect();
        assert_eq!(codes, crate::settings::UI_LANGS.to_vec());
    }

    #[test]
    fn страницы_и_каталоги_не_пустые() {
        for (code, _, _) in LANGS.iter() {
            let (plain, gz) = page(code);
            let (n, g) = (plain.len(), gz.len());
            assert!(n > 50_000, "{code}: страница {n} байт");
            assert!(g > 1_000, "{code}: gzip {g} байт");
            assert!(catalog(code).trim_start().starts_with('['), "{code}: каталог не массив");
        }
        // сжатая версия действительно меньше и это настоящий gzip (1f 8b)
        let (plain, gz) = page("ru");
        assert!(gz.len() * 2 < plain.len(), "gzip не жмётся: {} против {}", gz.len(), plain.len());
        assert_eq!(&gz[..2], &[0x1f, 0x8b]);
    }

    #[test]
    fn неизвестный_язык_это_русский() {
        // Сравниваем содержимое, а не адрес: const-срезы PAGE_RU компилятор
        // вправе продублировать в каждой точке использования.
        assert_eq!(page("kk").0, PAGE_RU, "kk должен отдавать русский");
        assert_eq!(catalog("de"), CATALOG_RU);
    }

    #[test]
    fn accept_encoding() {
        assert!(accepts_gzip(Some("gzip, deflate, br")));
        assert!(accepts_gzip(Some("GZIP;q=1.0")));
        assert!(!accepts_gzip(Some("identity")));
        assert!(!accepts_gzip(None));
        assert!(!accepts_gzip(Some("br,zstd")), "не знакомый кодек — отдаём как есть");
    }
}
