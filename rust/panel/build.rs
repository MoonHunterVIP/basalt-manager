//! Сборочный скрипт: готовит ассеты для встраивания в бинарь — `assets.rs`
//! читает всё из `OUT_DIR`.
//!
//! * Веб-интерфейс 2.0 (`assets/web/**`): одна страница `app.html`, стили,
//!   модули `js/`, словари `i18n/`. Все файлы укладываются в один блок
//!   `web.bundle` (сначала несжатые тела, затем gzip), а `web.index.json`
//!   описывает, где какое тело лежит и какой у него `Content-Type`. Такой
//!   формат выбран вместо генерации Rust-кода: новый файл интерфейса — это
//!   просто файл в `assets/web`, правок в скрипте и в `assets.rs` он не
//!   требует. Вложенность папок любая, имена путей — с `/` (в веб-адресе они
//!   такие же).
//!   В `js/logos.js` перед сжатием подставляется `assets/logos.json` в
//!   плейсхолдер `/*__LOGOS__*/{}` (значки клиентов — base64 data-URI,
//!   Python-версия: `LOGOS`).
//! * `catalog-<lang>.json`, `alias-by-file.json`, `mark.svg`, `ui-langs.json`
//!   — копируются как есть: их читает не браузер, а сама панель.
//!
//! Словари каталога раньше клал `tools/extract-pages.py`; вместе с семью
//! копиями страницы он больше не нужен.

use std::{
    collections::BTreeMap,
    env, fs,
    io::Write,
    path::{Path, PathBuf},
};

/// Файлы интерфейса: расширение → `Content-Type`. Неизвестное расширение —
/// ошибка сборки: браузер получит `application/octet-stream` и не выполнит
/// скрипт, а молчать об этом незачем.
const TYPES: [(&str, &str); 6] = [
    ("html", "text/html; charset=utf-8"),
    ("css", "text/css; charset=utf-8"),
    ("js", "text/javascript; charset=utf-8"),
    ("json", "application/json; charset=utf-8"),
    ("svg", "image/svg+xml"),
    ("txt", "text/plain; charset=utf-8"),
];

/// Плейсхолдер для блока логотипов (тот же, что был в страницах 1.x).
const LOGO_PLACEHOLDER: &str = "/*__LOGOS__*/{}";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let assets = manifest.join("assets");
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR не задан"));

    // ------------------------------- веб-интерфейс
    let logos_path = assets.join("logos.json");
    let logos = fs::read_to_string(&logos_path).unwrap_or_else(|e| fail(&logos_path, &e));
    println!("cargo:rerun-if-changed={}", logos_path.display());

    let web = assets.join("web");
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    collect(&web, Path::new(""), &logos, &mut files);
    if files.is_empty() {
        panic!("в {} пусто — веб-интерфейс 2.0 должен лежать здесь", web.display());
    }

    let mut bundle: Vec<u8> = Vec::new();
    let mut index: Vec<u8> = Vec::from("[");
    for (n, (path, body)) in files.iter().enumerate() {
        let ext = path.rsplit('.').next().unwrap_or("");
        let ctype = TYPES
            .iter()
            .find(|(e, _)| *e == ext)
            .map(|(_, c)| *c)
            .unwrap_or_else(|| panic!("{}: расширение .{ext} не описано в TYPES", path));
        let plain_off = bundle.len();
        bundle.extend_from_slice(body);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        gz.write_all(body).unwrap_or_else(|e| panic!("gzip {path}: {e}"));
        let gz = gz.finish().unwrap_or_else(|e| panic!("gzip {path}: {e}"));
        let gz_off = bundle.len();
        bundle.extend_from_slice(&gz);
        if n > 0 {
            index.push(b',');
        }
        // Смещение кода языка в `<html lang="…">` — страница одна на все языки,
        // и панель меняет эти два байта под язык запроса (см. `assets::page`).
        let lang_at = html_lang_at(path, body);
        // JSON здесь пишется вручную: файл интерфейса не может содержать " и \
        // в имени, иначе он в веб-адресе не работает
        write!(index, "{{\"path\":\"{path}\",\"ctype\":\"{ctype}\",\"plain\":[{plain_off},{len}],\"gzip\":[{gz_off},{gzlen}]{lang}}}",
            len = body.len(),
            gzlen = gz.len(),
            lang = lang_at.map(|at| format!(",\"langAt\":{at}")).unwrap_or_default())
            .unwrap();
    }
    index.push(b']');
    write_file(&out.join("web.bundle"), &bundle);
    write_file(&out.join("web.index.json"), &index);

    // ------------------------------- данные, которые читает панель
    for name in ["alias-by-file.json", "mark.svg", "ui-langs.json"] {
        copy(&assets.join(name), &out);
    }
    for lang in ["ru", "en", "es", "it", "ko", "tr", "zh"] {
        copy(&assets.join(format!("catalog-{lang}.json")), &out);
    }
}

/// Обход `assets/web`: относительный путь (через `/`) → тело файла. В
/// `js/logos.js` подставляется блок логотипов, страницы проверяются на
/// целостность (`check_html`).
fn collect(dir: &Path, rel: &Path, logos: &str, files: &mut BTreeMap<String, Vec<u8>>) {
    let entries = fs::read_dir(dir).unwrap_or_else(|e| fail(dir, &e));
    let mut names: Vec<_> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    names.sort();
    for path in names {
        let meta = path.metadata().unwrap_or_else(|e| fail(&path, &e));
        if meta.is_dir() {
            collect(&path, &rel.join(path.file_name().unwrap()), logos, files);
            continue;
        }
        let mut body = fs::read(&path).unwrap_or_else(|e| fail(&path, &e));
        let name = rel.join(path.file_name().unwrap());
        let name = name.to_string_lossy().replace('\\', "/");
        println!("cargo:rerun-if-changed={}", path.display());
        if name.ends_with(".js") {
            let text = String::from_utf8(body)
                .unwrap_or_else(|e| panic!("{}: не UTF-8 ({e})", path.display()));
            body = if name == "js/logos.js" {
                text.replace(LOGO_PLACEHOLDER, &logos).into_bytes()
            } else if text.contains(LOGO_PLACEHOLDER) {
                panic!("{}: плейсхолдер логотипов нужен только в js/logos.js", path.display());
            } else {
                text.into_bytes()
            };
        }
        if name.ends_with(".html") {
            let text = String::from_utf8(body.clone())
                .unwrap_or_else(|e| panic!("{}: не UTF-8 ({e})", path.display()));
            check_html(&path, &text);
        }
        files.insert(name, body);
    }
}

/// Целостность страницы. Незакрытый `<script>` или обрезанный конец файла
/// браузер переваривает молча: вместо интерфейса остаётся пустой экран и одна
/// строчка в консоли, поэтому ломается это на этапе сборки, а не в браузере.
fn check_html(path: &Path, text: &str) {
    let (open, close) = (text.matches("<script").count(), text.matches("</script>").count());
    assert_eq!(open, close, "{}: незакрытый <script> — открытых {open}, закрытых {close}", path.display());
    assert!(text.trim_end().ends_with("</html>"), "{}: страница не заканчивается тегом </html>", path.display());
}

/// Смещение кода языка внутри `<html lang="…">` — или `None`, если файл не
/// страница. Панель отдаёт одну страницу на все языки и меняет в ней только
/// эти два байта, поэтому код обязан быть ровно из двух символов: это верно
/// для всех семи языков интерфейса (ru, en, es, it, ko, tr, zh) и проверяется
/// здесь, а не в браузере.
fn html_lang_at(path: &str, body: &[u8]) -> Option<usize> {
    if !path.ends_with(".html") {
        return None;
    }
    const MARK: &[u8] = b"<html lang=\"";
    let at = body
        .windows(MARK.len())
        .position(|w| w == MARK)
        .unwrap_or_else(|| panic!("{path}: в странице нет <html lang=\"…\"> — панель не сможет подставить язык"));
    let code = at + MARK.len();
    let end = code + 2;
    assert!(
        end < body.len()
            && body[code..end].iter().all(u8::is_ascii_alphabetic)
            && body[end] == b'"',
        "{path}: код языка в <html lang=…> должен быть из двух букв — панель правит ровно два байта"
    );
    Some(code)
}

fn write_file(path: &Path, body: &[u8]) {
    fs::write(path, body).unwrap_or_else(|e| panic!("не удалось записать {}: {e}", path.display()));
}

fn copy(src: &Path, out: &Path) {
    println!("cargo:rerun-if-changed={}", src.display());
    let dst = out.join(src.file_name().unwrap());
    fs::copy(src, &dst).unwrap_or_else(|e| fail(src, &e));
}

fn fail(path: &Path, e: &std::io::Error) -> ! {
    panic!("ассет {} не читается ({e})", path.display())
}
