//! Сборка ассетов: страницы готовы к отдаче сразу из бинарника.
//!
//! Две вещи, которые нельзя сделать во время выполнения без потерь:
//!   1. подставить логотипы в метку `/*__LOGOS__*/{}` — ровно той же строкой,
//!      что и Python (`page_for(lang).replace(метка, json.dumps(LOGOS))`), чтобы
//!      байты страницы совпадали;
//!   2. сжать страницу gzip'ом. В браузере страница весит 154 КиБ, в gzip —
//!      около 40 КиБ, и жать её на каждом запросе смысла нет (см. раздел 8
//!      аудита). Флаг `-1` (лучшее сжатие, mtime в заголовке обнулён) делает
//!      сборку детерминированной.

use flate2::{write::GzEncoder, Compression};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Языки интерфейса — тот же список, что `UI_LANGS` и `assets.rs`.
const LANGS: [&str; 7] = ["ru", "en", "es", "it", "ko", "tr", "zh"];

/// Метка, на место которой Python ставит логотипы клиентов.
const LOGO_MARK: &[u8] = b"/*__LOGOS__*/{}";

fn asset(assets: &Path, rel: &str) -> PathBuf {
    let path = assets.join(rel);
    if !path.is_file() {
        panic!("нет ассета {} — запустите `python3 tools/extract-pages.py`", path.display());
    }
    path
}

/// one-in-a-row замена всех вхождений `mark` на `repl` (байты, без декодирования).
fn replace_all(hay: &[u8], mark: &[u8], repl: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(hay.len() + repl.len());
    let mut rest = hay;
    loop {
        match rest.windows(mark.len()).position(|w| w == mark) {
            Some(i) => {
                out.extend_from_slice(&rest[..i]);
                out.extend_from_slice(repl);
                rest = &rest[i + mark.len()..];
            }
            None => {
                out.extend_from_slice(rest);
                return out;
            }
        }
    }
}

fn main() -> std::io::Result<()> {
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets");
    println!("cargo:rerun-if-changed={}", assets.display());
    println!("cargo:rerun-if-changed=build.rs");

    let logos = fs::read(asset(&assets, "logos.json"))?;
    for name in ["mark.svg", "ui-langs.json", "alias-by-file.json"] {
        fs::copy(asset(&assets, name), out.join(name))?;
    }

    for lang in LANGS {
        let stem = format!("page-{lang}.html");
        let html = fs::read(asset(&assets, &format!("pages/{stem}")))?;
        if !html.windows(LOGO_MARK.len()).any(|w| w == LOGO_MARK) {
            panic!("в {} нет метки логотипов — ассеты устарели", stem);
        }
        let page = replace_all(&html, LOGO_MARK, &logos);
        fs::write(out.join(format!("{stem}.plain")), &page)?;

        let mut gz = GzEncoder::new(Vec::with_capacity(page.len() / 3), Compression::best());
        gz.write_all(&page)?;
        fs::write(out.join(format!("{stem}.gz")), gz.finish()?)?;

        let catalog = format!("catalog-{lang}.json");
        fs::copy(asset(&assets, &catalog), out.join(&catalog))?;
    }
    Ok(())
}
