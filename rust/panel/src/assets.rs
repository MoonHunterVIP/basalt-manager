//! Статические ассеты: веб-интерфейс 2.0, значок панели, каталоги моделей и
//! словарь псевдонимов.
//!
//! Интерфейс 2.0 — один набор файлов (`assets/web/**`), а не семь копий
//! страницы по числу языков: язык переключает клиент, подгружая словарь
//! `i18n/<язык>.json`. Страница, стили и модули при этом остаются одной и той
//! же парой байт для любого языка, поэтому и в бинарнике они лежат один раз
//! (в 1.x каждая копия весела ~200 КБ, и семикратный размер платился за текст,
//! который можно было перевести на клиенте).
//!
//! `build.rs` укладывает все файлы в один блок `web.bundle` и описывает его в
//! `web.index.json` (путь → `Content-Type` и границы несжатого и gzip-тел).
//! Формат выбран вместо генерации Rust-кода: добавить файл интерфейса — это
//! просто файл в `assets/web`, правок в коде не требуется. Байты готовы к
//! отдаче, в том числе с `Content-Encoding: gzip` (выбор по `Accept-Encoding`,
//! как в Python-версии).

use std::collections::HashMap;
use std::io::Write;
use std::sync::OnceLock;

const WEB_BUNDLE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/web.bundle"));
const WEB_INDEX: &str = include_str!(concat!(env!("OUT_DIR"), "/web.index.json"));

/// Каталог моделей по языкам: `catalog-<язык>.json` — его читает сама панель
/// (`/api/state`), а не браузер, поэтому он вне веб-блока.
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

/// Файл веб-интерфейса в двух видах: обычном и gzip.
pub struct Web {
    pub ctype: &'static str,
    pub plain: &'static [u8],
    pub gzip: &'static [u8],
    /// Смещение кода языка в `<html lang="…">` (только у страницы, см. `page`).
    lang_at: Option<usize>,
}

/// Разбор реестра выполняется один раз на весь процесс: блок лежит в бинарнике,
/// значит и набор файлов неизменяем.
static WEB: OnceLock<HashMap<&'static str, Web>> = OnceLock::new();

/// Число/строка из своего же реестра: отсутствие поля — ошибка сборки, а не
/// пользовательская, поэтому паника с текстом допустима.
fn field<'a>(e: &'a serde_json::Value, key: &str, file: &str) -> &'a serde_json::Value {
    e.get(key).unwrap_or_else(|| panic!("web.index.json: у записи «{file}» нет поля {key} (сборка build.rs)"))
}
fn web_map() -> &'static HashMap<&'static str, Web> {
    WEB.get_or_init(|| {
        let index: serde_json::Value = serde_json::from_str(WEB_INDEX)
            .unwrap_or_else(|e| panic!("web.index.json испорчен (сборка build.rs): {e}"));
        let entries = index.as_array().unwrap_or_else(|| panic!("web.index.json — не массив"));
        let mut map = HashMap::with_capacity(entries.len());
        for e in entries {
            let path = field(e, "path", "?").as_str().unwrap_or("?");
            let ctype = field(e, "ctype", path).as_str().unwrap_or("text/plain; charset=utf-8");
            // границы тел проверяются здесь же: испорченный реестр должен быть
            // слышно по имени файла, а не по панике при первом запросе
            let slice = |key: &str| -> &'static [u8] {
                let r = field(e, key, path).as_array().unwrap_or_else(|| panic!("web.index.json: {path}.{key} — не пара чисел"));
                let (off, len) = (r[0].as_u64().unwrap_or(0) as usize, r[1].as_u64().unwrap_or(0) as usize);
                WEB_BUNDLE.get(off..off + len)
                    .unwrap_or_else(|| panic!("{path}: границы {off}+{len} вышли за web.bundle"))
            };
            // в реестре пути без ведущего слэша — так они выглядят как имена
            // файлов в assets/web; в адресе слэш есть
            let url: &'static str = Box::leak(format!("/{path}").into_boxed_str());
            let lang_at = e.get("langAt").and_then(|v| v.as_u64()).map(|v| v as usize);
            map.insert(url, Web { ctype: Box::leak(ctype.to_string().into_boxed_str()), plain: slice("plain"), gzip: slice("gzip"), lang_at });
        }
        map
    })
}

/// Файл веб-интерфейса по адресу запроса. Корень и `/index.html` — это
/// `app.html`; `/` — единственное исключение, где адрес не совпадает с именем
/// файла. Подняться выше корня ассетов нельзя (`../` и `%2e%2e` сюда не
/// доходят: запросы за пределы встроенного набора просто не имеют записи).
pub fn web(path: &str) -> Option<&'static Web> {
    let map = web_map();
    let file = match path {
        "/" | "/index.html" | "/app.html" => return map.get("/app.html"),
        other => other,
    };
    if !file.starts_with('/') || file.contains("..") {
        return None;
    }
    map.get(file)
}

/// Страница на языке: те же байты `app.html`, что отдаёт `web("/")`, но в
/// `<html lang="…">` стоит код запрошенного языка. Интерфейс один на все
/// языки, поэтому меняются ровно два байта (коды языков панели — двухбуквенные,
/// это проверяет `build.rs`), а gzip пересобирается здесь: семь копий страницы
/// в бинарнике стоили бы ~0.6 МБ, как в 1.x. Готовый вариант хранится на язык,
/// страница отдаётся раз на открытие окна.
pub fn page(lang: &str) -> Option<&'static Web> {
    const LANGS: [&str; 7] = ["ru", "en", "es", "it", "ko", "tr", "zh"];
    static CACHE: [OnceLock<&'static Web>; 7] = [
        OnceLock::new(), OnceLock::new(), OnceLock::new(), OnceLock::new(),
        OnceLock::new(), OnceLock::new(), OnceLock::new(),
    ];
    let i = LANGS.iter().position(|c| *c == lang)?;
    Some(CACHE[i].get_or_init(|| {
        let f = web("/").expect("страница встроена в сборку (build.rs)");
        let at = f.lang_at.expect("build.rs не нашёл в странице <html lang=…>");
        let mut plain = f.plain.to_vec();
        plain[at..at + 2].copy_from_slice(lang.as_bytes());
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        gz.write_all(&plain).expect("gzip страницы");
        let gz = gz.finish().expect("gzip страницы");
        Box::leak(Box::new(Web {
            ctype: f.ctype,
            plain: Box::leak(plain.into_boxed_slice()),
            gzip: Box::leak(gz.into_boxed_slice()),
            lang_at: f.lang_at,
        }))
    }))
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

/// Принимает ли браузер gzip (`Accept-Encoding`), — файл лежит уже сжатым,
/// см. `build.rs`. Язык так не выбираем: в Python он берётся из `?lang=` и
/// настроек, и мы держим ту же логику.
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
    fn интерфейс_отдаётся_из_одного_набора_файлов() {
        let index = web("/").expect("корневая страница не найдена");
        assert!(index.ctype.starts_with("text/html"), "у корня не HTML");
        assert!(index.plain.len() > 10_000, "страница подозрительно маленькая");
        assert!(&index.gzip[..2] == &[0x1f, 0x8b], "gzip-тело не gzip");
        assert!(index.gzip.len() * 2 < index.plain.len(), "gzip не жмётся");
        for path in ["/app.css", "/js/core.js", "/js/logos.js"] {
            let f = web(path).unwrap_or_else(|| panic!("{path} не отдаётся"));
            assert!(!f.plain.is_empty(), "{path} пустой");
            assert!(!f.gzip.is_empty(), "{path}: нет gzip");
        }
        // язык больше не выбирается на сервере: словарь есть для каждого языка
        for code in crate::settings::UI_LANGS.iter().filter(|c| **c != "ru") {
            let f = web(&format!("/i18n/{code}.json")).unwrap_or_else(|| panic!("словарь {code} не найден"));
            assert!(f.plain.starts_with(b"{"), "{code}: словарь не JSON-объект");
        }
    }

    /// Язык в разметке: панель меняет в `<html lang=…>` ровно два байта, поэтому
    /// страница любого языка обязана совпадать с эталонной побайтово, кроме этих
    /// двух, а её gzip — распаковываться в исправленное тело.
    #[test]
    fn страница_на_языке_отличается_только_кодом_языка() {
        use std::io::Read;
        let base = web("/").expect("корневая страница не найдена");
        let at = base.lang_at.expect("build.rs не записал смещение кода языка");
        for code in crate::settings::UI_LANGS {
            let p = page(code).unwrap_or_else(|| panic!("нет страницы для {code}"));
            assert_eq!(p.plain.len(), base.plain.len(), "{code}: длина страницы изменилась");
            let diff: Vec<usize> =
                (0..p.plain.len()).filter(|i| p.plain[*i] != base.plain[*i]).collect();
            assert!(
                diff.iter().all(|i| (at..at + 2).contains(i)),
                "{code}: меняются байты вне кода языка — {diff:?}"
            );
            let text = String::from_utf8(p.plain.to_vec()).expect("страница не UTF-8");
            assert!(
                text.contains(&format!("<html lang=\"{code}\"")),
                "{code}: в разметке нет <html lang=\"{code}\">"
            );
            let mut out = Vec::new();
            flate2::read::GzDecoder::new(&p.gzip[..])
                .read_to_end(&mut out)
                .expect("gzip страницы не читается");
            assert_eq!(out, p.plain, "{code}: gzip не совпадает с телом");
        }
        assert!(page("de").is_none(), "языка панели нет — и страницы нет");
    }

    #[test]
    fn за_пределы_ассетов_не_выйти() {
        assert!(web("/../etc/passwd").is_none());
        assert!(web("app.html").is_none(), "адрес без ведущего слэша — не файл");
        assert!(web("/js/../../Cargo.toml").is_none());
        assert!(web("/нет-такого").is_none());
    }

    /// «Понимает ли пак картинки» — факт модели, а не перевода: флаг обязан
    /// быть во всех семи каталогах и совпадать для одного и того же файла.
    /// Без этого интерфейс решает по тексту описания и ошибается: в китайском
    /// описании Qwen3.8-FN слова «vision» нет, и переключатель гас на том же
    /// самом паке, где в русском и английском он включён.
    #[test]
    fn vision_одинаков_во_всех_каталогах() {
        let base: Vec<serde_json::Value> =
            serde_json::from_str(catalog("ru")).expect("каталог ru не JSON");
        assert!(!base.is_empty(), "каталог пуст");
        let flag = |p: &serde_json::Value| p.get("vision").and_then(|v| v.as_bool());
        for code in crate::settings::UI_LANGS {
            let cat: Vec<serde_json::Value> =
                serde_json::from_str(catalog(code)).unwrap_or_else(|e| panic!("каталог {code}: {e}"));
            assert_eq!(cat.len(), base.len(), "{code}: число паков отличается");
            for (a, b) in base.iter().zip(&cat) {
                assert_eq!(a["file"], b["file"], "{code}: порядок паков поехал");
                assert!(
                    flag(a).is_some(),
                    "у пака {} нет булева флага vision",
                    a["file"]
                );
                assert_eq!(
                    flag(a),
                    flag(b),
                    "{}: флаг vision у пака {} не совпадает с русским каталогом",
                    code,
                    a["file"]
                );
            }
        }
    }

    #[test]
    fn блок_логотипов_подставлен() {
        let js = std::str::from_utf8(web("/js/logos.js").unwrap().plain).unwrap();
        assert!(!js.contains("/*__LOGOS__*/{}"), "плейсхолдер логотипов не заменён");
        assert!(js.contains("data:image"), "в logos.js нет ни одного знака");
    }

    #[test]
    fn каталоги_не_пустые() {
        for code in crate::settings::UI_LANGS.iter() {
            assert!(catalog(code).trim_start().starts_with('['), "{code}: каталог не массив");
        }
        assert_eq!(catalog("de"), CATALOG_RU, "неизвестный язык должен отдавать русский");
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
