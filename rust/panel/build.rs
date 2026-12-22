//! Сборочный скрипт: готовит ассеты для встраивания в бинарь — `assets.rs`
//! читает всё из `OUT_DIR`.
//!
//! * Страницы (семь языков, `assets/pages/page-<lang>.html`): подстановка
//!   блока логотипов — `assets/logos.json` (base64 data-URI значков
//!   клиентов, Python-версия: `LOGOS`) — в плейсхолдер `/*__LOGOS__*/{}`,
//!   результат кладётся как `.plain` и сжимается gzip в `.gz` (сервер
//!   выбирает по `Accept-Encoding` — как в Python-версии).
//! * `catalog-<lang>.json`, `alias-by-file.json`, `mark.svg`, `ui-langs.json`
//!   — копируются как есть.
//!
//! Страницы и каталоги кладёт `tools/extract-pages.py`; если файлов нет —
//! сообщение укажет на него.

use std::{env, fs, io::Write, path::{Path, PathBuf}};

const LANGS: [&str; 7] = ["ru", "en", "es", "it", "ko", "tr", "zh"];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let assets = manifest.join("assets");
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR не задан"));

    // Блок логотипов для страниц (Python: LOGOS — base64 data-URI).
    let logos_path = assets.join("logos.json");
    let logos = fs::read_to_string(&logos_path)
        .unwrap_or_else(|e| fail(&logos_path, &e));
    println!("cargo:rerun-if-changed={}", logos_path.display());

    // Страницы: логотипы + gzip.
    for lang in LANGS {
        let src = assets.join("pages").join(format!("page-{lang}.html"));
        let html = fs::read_to_string(&src)
            .unwrap_or_else(|e| fail(&src, &e));
        let html = html.replace("/*__LOGOS__*/{}", &logos);
        let plain = out.join(format!("page-{lang}.html.plain"));
        fs::write(&plain, html.as_bytes())
            .unwrap_or_else(|e| panic!("не удалось записать {}: {e}", plain.display()));
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        gz.write_all(html.as_bytes())
            .unwrap_or_else(|e| panic!("gzip page-{lang}: {e}"));
        let gz = gz.finish()
            .unwrap_or_else(|e| panic!("gzip page-{lang}: {e}"));
        fs::write(out.join(format!("page-{lang}.html.gz")), &gz)
            .unwrap_or_else(|e| panic!("не удалось записать page-{lang}.html.gz: {e}"));
        println!("cargo:rerun-if-changed={}", src.display());
    }

    // Каталоги, словарь псевдонимов, значок, список языков — как есть.
    let mut names: Vec<String> = LANGS.iter().map(|l| format!("catalog-{l}.json")).collect();
    names.extend(["alias-by-file.json", "mark.svg", "ui-langs.json"].into_iter().map(String::from));
    for name in names {
        let src = assets.join(&name);
        fs::copy(&src, out.join(&name))
            .unwrap_or_else(|e| fail(&src, &e));
        println!("cargo:rerun-if-changed={}", src.display());
    }
}

fn fail(path: &Path, e: &std::io::Error) -> ! {
    panic!(
        "ассет {} не читается ({e}); страницы и каталоги кладёт `python3 tools/extract-pages.py`",
        path.display()
    )
}
