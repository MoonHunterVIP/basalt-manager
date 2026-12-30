//! Обновление движка: релизы форка под видеокарту этого ПК (Python: раздел 9).
//!
//! Репозиторий выбирает не пользователь, а карта: релизы берём из форка,
//! собранного под архитектуру этой видеокарты. Для «чужого» форка проверки
//! обновлений и детекция патча не выполняются вовсе — такой движок на этом ПК
//! не запустится.
//!
//! Кэш 6 часов (неаутентифицированный API GitHub — 60 запросов в час):
//! последний релиз лежит в `update-check.json`, установленное дерево (тег,
//! способ, форк) — в `installed-version.json`. Патч определяется сверкой
//! хэшей файлов-маркеров с git-деревом форка; дифференцирующий маркер
//! (`tools/model_file.py`) обязан быть СВЕРЕН, иначе неотличимые маркеры
//! «подтвердили» бы последний тег (ложный ada.6 на дереве ada.5 при сбое сети).
//!
//! Хуки окружения для чёрных тестов (как `BASALT_HF_BASE` у загрузчика):
//! `BASALT_GH_BASE` — база GitHub API, `BASALT_RAW_BASE` — база raw-файлов.

use crate::{dl, fork, paths, proc, payload, settings, sha, state, versions};
use crate::paths::current_paths;
use crate::util::now_f;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// Файлы, которые меняются с каждым патчем форка: по их хэшам определяем,
/// какой сборкой установлено дерево (бинарник и changelog номера патча не
/// несут). Порядок важен: различающие маркеры первыми — детекция отсеивает
/// неподходящие теги за минимум сетевых запросов.
const MARKER_FILES: [&str; 7] = [
    "tools/model_file.py",
    "bin/basalt-vision",
    "data/flags.toml",
    "serve/engine/process.py",
    "serve/engine/process_slots.py",
    "docs/configuration/index.md",
    "docs/configuration/basalt_config.schema.json",
];

/// Главный дифференцирующий маркер: меняется с каждым патчем и присутствует
/// в git-дереве репозитория. Тег считается подтверждённым, только если этот
/// маркер СВЕРЕН: при сбое сети раньше он пропускался, и неотличимые от
/// патча маркеры «подтверждали» последний тег.
const DISTINGUISHING: &str = "tools/model_file.py";

/// Срок жизни кэша детекции и проверки релизов (Python: DETECT_TTL, 6 часов).
const DETECT_TTL: f64 = 6.0 * 3600.0;

// -------------------------------------------------------------  состояние UPD

/// Python: глобальный UPD + UPD_LOCK (раздел 9). Поля `active/phase/got/total/
/// done/message` наполняет рабочий процесс закачки обновления (партия 5c);
/// здесь они живут в стартовом состоянии.
#[derive(Default)]
pub struct UpdState {
    pub active: bool,
    pub checking: bool,
    pub phase: Option<String>,
    pub got: i64,
    pub total: i64,
    pub error: Option<String>,
    pub done: bool,
    pub message: Option<String>,
    pub latest: Option<String>,
    pub asset: Option<Value>,
    pub checked: f64,
    pub installed_tag: Option<String>,
    pub unknown_build: bool,
    pub fork: Option<String>,
    pub fork_name: Option<String>,
    pub repo: Option<String>,
    pub needs_switch: bool,
    pub notify: Option<Value>,
}

pub(crate) fn upd_lock(app: &state::App) -> std::sync::MutexGuard<'_, UpdState> {
    app.upd.lock().unwrap_or_else(|e| e.into_inner())
}

// -------------------------------------------------------------  разбор тегов

/// Читает число с начала строки; возвращает (значение, позиция после цифр).
fn read_num(s: &str, mut pos: usize) -> Option<(u64, usize)> {
    let b = s.as_bytes();
    let start = pos;
    while pos < b.len() && b[pos].is_ascii_digit() {
        pos += 1;
    }
    if pos == start {
        return None;
    }
    Some((s[start..pos].parse().ok()?, pos))
}

/// Python: `_tag_base` — «v0.7.3-ada.5» -> (0, 7, 3) — базовая версия без
/// патча. Префикс v/V снимается ОДИН раз (как `[vV]?` в регулярке Python):
/// «vv0.7.3» базy не даёт.
pub(crate) fn tag_base(tag: &str) -> Option<[u64; 3]> {
    let t = tag.strip_prefix(['v', 'V']).unwrap_or(tag);
    let (a, mut p) = read_num(t, 0)?;
    if t.as_bytes().get(p) != Some(&b'.') {
        return None;
    }
    p += 1;
    let (b, mut p) = read_num(t, p)?;
    if t.as_bytes().get(p) != Some(&b'.') {
        return None;
    }
    p += 1;
    let (c, _) = read_num(t, p)?;
    Some([a, b, c])
}

/// Python: `_tag_tuple` — порядковый кортеж релиза для сравнения версий:
/// «v0.7.3-ada.5» и «v0.7.2-ampere.5» -> (0,7,3,5); «0.7.3» -> (0,7,3,0).
/// None если не распознано. Суффикс форка (-ada.N / -ampere.N / -blackwell.N)
/// различаем, но в кортеж его не добавляем: сравнивать версии между форками
/// нельзя, а внутри форка суффикс одинаковый, поэтому номер патча — четвёртый
/// элемент. Префиксы v/V срезаются все (Python: lstrip("vV")).
pub(crate) fn tag_tuple(tag: &str) -> Option<(u64, u64, u64, u64)> {
    let t = tag.trim_start_matches(['v', 'V']);
    let (a, mut p) = read_num(t, 0)?;
    if t.as_bytes().get(p) != Some(&b'.') {
        return None;
    }
    p += 1;
    let (b, mut p) = read_num(t, p)?;
    if t.as_bytes().get(p) != Some(&b'.') {
        return None;
    }
    p += 1;
    let (c, p) = read_num(t, p)?;
    // необязательная часть: [-.]?(ada|ampere|blackwell)[.-]?(\d+), без учёта регистра
    let rest = &t[p..];
    let rb = rest.as_bytes();
    let mut q = 0usize;
    if q < rb.len() && (rb[q] == b'-' || rb[q] == b'.') {
        q += 1;
    }
    let lower = rest[q..].to_ascii_lowercase();
    let mut patch = 0u64;
    for name in ["ada", "ampere", "blackwell"] {
        // сравнение по байтам: срез lower[..name.len()] паниковал бы на
        // не-char-boundary, если тег содержит многобайтные символы
        if lower.len() >= name.len() && &lower.as_bytes()[..name.len()] == name.as_bytes() {
            let mut r = q + name.len();
            if r < rb.len() && (rb[r] == b'-' || rb[r] == b'.') {
                r += 1;
            }
            // если цифр нет — вся необязательная группа не участвует, патч 0
            if let Some((n, _)) = read_num(&rest[r..], 0) {
                patch = n;
            }
            break;
        }
    }
    Some((a, b, c, patch))
}

// -------------------------------------------------------------  GitHub API

/// База GitHub API: хук `BASALT_GH_BASE` для чёрных тестов, иначе настоящий.
fn gh_base() -> String {
    std::env::var("BASALT_GH_BASE")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "https://api.github.com".to_string())
}

/// База raw-файлов git-деревьев: хук `BASALT_RAW_BASE` для чёрных тестов.
fn raw_base() -> String {
    std::env::var("BASALT_RAW_BASE")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "https://raw.githubusercontent.com".to_string())
}

/// Python: `releases_api` — URL GitHub API релизов конкретного форка.
/// Общий с versions.rs (список релизов для хранилища версий).
pub(crate) fn releases_api(repo: &str, suffix: &str) -> String {
    format!("{}/repos/{}/releases{}", gh_base(), repo, suffix)
}

/// Python: `raw_url` — URL файла из git-дерева конкретного форка (для сверки
/// хэшей-маркеров).
fn raw_url(repo: &str, tag: &str, marker: &str) -> String {
    format!("{}/{repo}/{tag}/{marker}", raw_base())
}

/// GET к GitHub API: общие заголовки (UA и Accept) и таймаут 15 с.
/// Общий для gh_json (обновления движка и версии) и manager.rs — там коды
/// HTTP отображаются в понятные человеку сообщения (лимит, закрытый репозиторий).
pub(crate) fn gh_get(url: &str) -> Result<ureq::Response, ureq::Error> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(15))
        .build();
    agent
        .get(url)
        .set("User-Agent", &format!("basalt-manager/{}", state::MANAGER_VERSION))
        .set("Accept", "application/vnd.github+json")
        .call()
}

/// Python: `_gh_json` — запрос к GitHub API (заголовки UA и Accept, таймаут 15 с).
/// Общий с versions.rs (список релизов для хранилища версий).
pub(crate) fn gh_json(url: &str) -> Result<Value, String> {
    let resp = gh_get(url).map_err(|e| dl::py_like_err(&e))?;
    let body = resp
        .into_string()
        .map_err(|e| format!("<urlopen error {e}>"))?;
    serde_json::from_str(&body).map_err(|e| format!("ValueError: {e}"))
}

/// Python: `_recent_tags` — теги релизов форка (без черновиков), свежие
/// первыми — как на GitHub.
fn recent_tags(repo: &str, limit: usize) -> Result<Vec<String>, String> {
    let rels = gh_json(&releases_api(repo, &format!("?per_page={limit}")))?;
    let mut out = Vec::new();
    for r in rels.as_array().map(|a| a.iter()).into_iter().flatten() {
        let Some(name) = r.get("tag_name").and_then(|v| v.as_str()) else { continue };
        if name.is_empty() {
            continue;
        }
        if r.get("draft").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        out.push(name.to_string());
    }
    Ok(out)
}

/// Python: `_file_sha` — sha256 файла (None — файл не читается).
/// Потоково: маркеры вроде bin/basalt-vision — сотни МБ, голый fs::read
/// выгребал их целиком в память на каждую детекцию (аудит 1.2).
fn file_sha(path: &Path) -> Option<String> {
    let mut f = fs::File::open(path).ok()?;
    let mut s = sha::Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = std::io::Read::read(&mut f, &mut buf).ok()?;
        if n == 0 {
            break;
        }
        s.update(&buf[..n]);
    }
    Some(sha::hex(&s.finish()))
}

/// Python: `_remote_sha` — хэш файла-маркера из git-дерева форка (None —
/// файла нет или сети нет).
fn remote_sha(repo: &str, tag: &str, marker: &str) -> Option<String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(15))
        .build();
    let resp = agent
        .get(&raw_url(repo, tag, marker))
        .set("User-Agent", &format!("basalt-manager/{}", state::MANAGER_VERSION))
        .call()
        .ok()?;
    let mut data = Vec::new();
    std::io::Read::read_to_end(&mut resp.into_reader(), &mut data).ok()?;
    Some(sha::hex(&sha::sha256(&data)))
}

// -------------------------------------------------------------  детекция патча

/// Python: `detect_installed_tag` — сверяет хэши файлов-маркеров с тегами
/// форка и находит установленный патч.
///
/// Теги берём только из репозитория форка этой видеокарты: маркеры соседнего
/// форка совпадут с локальными только «случайно», и дерево получили бы чужое.
pub(crate) fn detect_installed_tag(latest: Option<&str>, repo: Option<&str>) -> Option<String> {
    let repo = match repo.filter(|r| !r.is_empty()) {
        Some(r) => r.to_string(),
        None => {
            let p = current_paths();
            let st = settings::load(&p.settings);
            fork::fork_repo(current_fork(&p, &st).as_deref())?
        }
    };
    let p = current_paths();
    // локальные маркеры в порядке MARKER_FILES (Python-словарь сохраняет порядок)
    let local: Vec<(&str, String)> = MARKER_FILES
        .iter()
        .filter_map(|m| file_sha(&p.engine.join(m)).map(|h| (*m, h)))
        .collect();
    if local.is_empty() {
        return None;
    }
    let tags = recent_tags(&repo, 30).ok()?;
    // Python: base = _tag_base(latest) or _tag_base(installed_version())
    let base = latest
        .and_then(tag_base)
        .or_else(|| fork::installed_version(&p).as_deref().and_then(tag_base));
    let mut candidates: Vec<String> = tags
        .iter()
        .filter(|t| tag_base(t) == base)
        .take(8)
        .cloned()
        .collect();
    if let Some(l) = latest.filter(|l| !l.is_empty()) {
        if !candidates.iter().any(|c| c == l) {
            candidates.insert(0, l.to_string());
        }
    }
    for tag in &candidates {
        let mut ok = 0usize;
        let mut total = 0usize;
        let mut mismatch = false;
        let mut diff_verified = false; // сверен ли дифференцирующий маркер?
        for (m, lh) in &local {
            let rh = remote_sha(&repo, tag, m);
            match rh {
                None => {
                    if *m == DISTINGUISHING {
                        // не смогли скачать главный маркер — тег не подтвердить:
                        // пропуск позволял «подтвердить» последний тег
                        // неотличимыми маркерами (ложная ada.6 на дереве ada.5)
                        mismatch = true;
                        break;
                    }
                    continue;
                }
                Some(rh) => {
                    total += 1;
                    if rh != *lh {
                        mismatch = true; // маркер не совпал — дальше проверять
                                         // бессмысленно (экономия запросов)
                        break;
                    }
                    ok += 1;
                    if *m == DISTINGUISHING {
                        diff_verified = true;
                    }
                }
            }
        }
        // патч не подтвердить без сверки дифференцирующего маркера: остальные
        // маркеры одинаковы у соседних патчей
        if !mismatch && diff_verified && total >= 2 && ok == total {
            return Some(tag.clone());
        }
    }
    None
}

/// Python: `_recorded_fork` — описывает ли запись installed-version.json
/// дерево текущего форка. Запись переживает смену видеокарты, а относится
/// к прежней: после переезда на RTX 3000 кэш мог утверждать, что установлен
/// ada.6, — и карточка сравнивала бы версию Ada с последним релизом Ampere.
fn recorded_fork(info: &Value, cur_fork: Option<&str>) -> bool {
    info.get("fork").and_then(|v| v.as_str()) == cur_fork
}

/// Форк движка, который нужен видеокарте этого ПК (Python: `current_fork`).
fn current_fork(p: &paths::Paths, st: &Value) -> Option<String> {
    fork::gpu_fork(p, st, false)
        .get("fork")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

/// Python: `_remember_installed` — фиксирует, какое дерево сейчас в папке
/// движка: тег, форк и способ вывода («manager» — ставили сами, запись не
/// перепроверяем детекцией). Вызывается из установки/переключения версии
/// (партия 5c) и из versions::activate_worker.
/// Запомнить установленный тег движка (installed-version.json + форк дерева).
/// Публично: терминал восстанавливает потеренный sidecar-тег по дереву (env.rs).
pub fn remember_installed(app: &state::App, tag: &str) {
    let p = current_paths();
    let st = settings::load(&p.settings);
    let cur = current_fork(&p, &st);
    let _ = paths::write_json(
        &p.installed,
        &json!({"tag": tag, "method": "manager", "fork": cur, "ts": now_f()}),
    );
    // форк дерева: если тег узнаётся — от него, иначе от карты (Python:
    // record_tree_fork(fork_by_tag(tag) or current_fork()))
    let tf = fork::fork_by_tag(tag).map(|s| s.to_string()).or(cur);
    let _ = settings::save(&p.settings, &[("engine_fork", json!(tf))]);
    let mut u = upd_lock(app);
    u.installed_tag = Some(tag.to_string());
    u.needs_switch = false;
}

/// Python: `resolve_installed` — (тег или None, патч неизвестен). Кэш: запись
/// после обновления менеджером и результат детекции (TTL 6 часов), чтобы не
/// дёргать GitHub на каждый опрос. Запись другого форка (поменяли карту) не
/// используется — дерево переопределяем.
pub(crate) fn resolve_installed(latest: Option<&str>, force: bool) -> (Option<String>, bool) {
    let p = current_paths();
    let st = settings::load(&p.settings);
    let info = paths::read_json(&p.installed);
    let now = now_f();
    let fresh = now - info.get("ts").and_then(|v| v.as_f64()).unwrap_or(0.0) < DETECT_TTL;
    let tag0 = info.get("tag").and_then(|v| v.as_str()).map(|s| s.to_string());
    let method = info.get("method").and_then(|v| v.as_str()).map(|s| s.to_string());
    let cur = current_fork(&p, &st);
    let mut tag = if recorded_fork(&info, cur.as_deref()) { tag0 } else { None };
    // осмотрительность: changelog установленного дерева не может быть новее
    // записанного тега — иначе запись недостоверна (например, тестовый тег
    // отменённого обновления)
    if let Some(t) = tag.as_deref().filter(|t| !t.is_empty()) {
        if let Some(cv) = fork::installed_version(&p).as_deref().and_then(tag_base) {
            let tv = tag_base(t);
            if tv.is_none() || tv.unwrap() > cv {
                tag = None;
            }
        }
    }
    let has_tag = tag.as_deref().map(|t| !t.is_empty()).unwrap_or(false);
    if has_tag && method.as_deref() == Some("manager") {
        return (tag, false);
    }
    if has_tag && method.as_deref() == Some("detect") && fresh && !force {
        return (tag, false);
    }
    if let Some(detected) = detect_installed_tag(latest, None) {
        let _ = paths::write_json(
            &p.installed,
            &json!({"tag": detected, "method": "detect", "fork": cur, "ts": now}),
        );
        return (Some(detected), false);
    }
    if let Some(t) = tag {
        // детекция ничего не подтвердила, но запись уже была — доверяем ей
        return (Some(t), false);
    }
    let _ = paths::write_json(
        &p.installed,
        &json!({"tag": Value::Null, "method": "detect", "fork": cur, "ts": now}),
    );
    (None, true)
}

// -------------------------------------------------------------  проверка релизов

/// Python: `gh_check` — последний релиз форка этой видеокарты + определение
/// установленного патча; кэш 6 часов.
///
/// Релизы спрашиваем только у форка, собранного под карту этого ПК. Если карту
/// определить не удалось или она не поддерживается, в сеть не идём: сравнивать
/// «последнюю версию» не с чем, а карточка обязана показать причину, а не
/// «обновлений нет». При смене карты (в папке чужой форк) патч не определяем —
/// вместо этого карточка предлагает установить движок нужного форка.
pub fn gh_check(app: &state::App, force: bool) -> Value {
    let p = current_paths();
    let st = settings::load(&p.settings);
    let gf = fork::gpu_fork(&p, &st, false);
    let want = gf.get("fork").and_then(|v| v.as_str()).map(|s| s.to_string());
    let want_repo = gf.get("repo").and_then(|v| v.as_str()).map(|s| s.to_string());
    let mismatch = gf.get("state").and_then(|v| v.as_str()) == Some("mismatch");
    {
        let mut u = upd_lock(app);
        u.fork = want.clone();
        u.fork_name = gf.get("fork_name").and_then(|v| v.as_str()).map(|s| s.to_string());
        u.repo = want_repo.clone();
        u.needs_switch = mismatch;
    }
    let need_switch = mismatch;
    let Some(repo) = want_repo.filter(|r| !r.is_empty()) else {
        // карта не определена/не поддерживается: в сеть не идём, карточка
        // покажет причину из gf["message"]
        let msg = fork::message_text(&gf);
        let mut u = upd_lock(app);
        u.latest = None;
        u.asset = None;
        u.installed_tag = None;
        u.unknown_build = false;
        u.error = Some(msg);
        return json!({});
    };

    let now = now_f();
    let mut info = paths::read_json(&p.update_check);
    // кэш другого форка (или без метки форка) не годится: тег и архив оттуда свои
    let fresh = info
        .get("tag")
        .and_then(|v| v.as_str())
        .map(|t| !t.is_empty())
        .unwrap_or(false)
        && info.get("fork").and_then(|v| v.as_str()) == want.as_deref()
        && now - info.get("ts").and_then(|v| v.as_f64()).unwrap_or(0.0) < DETECT_TTL;

    let (tag, asset): (Option<String>, Option<Value>) = if fresh && !force {
        (
            info.get("tag").and_then(|v| v.as_str()).map(|s| s.to_string()),
            info.get("asset").cloned(),
        )
    } else {
        match gh_json(&releases_api(&repo, "/latest")) {
            Err(e) => {
                if !fresh {
                    let mut u = upd_lock(app);
                    u.error = Some(format!("GitHub недоступен: {e}"));
                    return info;
                }
                // сеть упала, но кэш свежий — работаем по кэшу
                (
                    info.get("tag").and_then(|v| v.as_str()).map(|s| s.to_string()),
                    info.get("asset").cloned(),
                )
            }
            Ok(rel) => {
                let tag = rel
                    .get("tag_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                // Python: .zip на Windows, .tar.gz на Linux
                #[cfg(windows)]
                let suffix = ".zip";
                #[cfg(unix)]
                let suffix = ".tar.gz";
                let mut asset: Option<Value> = None;
                for a in rel
                    .get("assets")
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter())
                    .into_iter()
                    .flatten()
                {
                    let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    if name.ends_with(&format!("-{}{suffix}", fork::arch_tag())) {
                        asset = Some(json!({
                            "name": name,
                            "url": a.get("browser_download_url").cloned().unwrap_or(Value::Null),
                            "size": a.get("size").and_then(|v| v.as_i64()).unwrap_or(0),
                        }));
                        break;
                    }
                }
                if tag.is_empty() || asset.is_none() {
                    let shown = if tag.is_empty() { repo.as_str() } else { tag.as_str() };
                    // Python: ({arch}, zip) на Windows, ({arch}, tar.gz) на Linux
                    #[cfg(windows)]
                    let arch_name = "zip";
                    #[cfg(unix)]
                    let arch_name = "tar.gz";
                    let mut u = upd_lock(app);
                    u.error = Some(format!(
                        "В релизе {shown} нет архива для этой платформы ({}, {arch_name})",
                        fork::arch_tag()
                    ));
                    return info;
                }
                info = json!({"ts": now, "fork": want, "tag": tag, "asset": asset});
                let _ = paths::write_json(&p.update_check, &info);
                (Some(tag), asset)
            }
        }
    };

    let (inst_tag, unknown) = if need_switch {
        // чужое дерево не «устанавливаем» заново
        (None, false)
    } else {
        resolve_installed(tag.as_deref(), force)
    };
    let checked = info.get("ts").and_then(|v| v.as_f64()).unwrap_or(now);
    let mut u = upd_lock(app);
    u.latest = tag;
    u.asset = asset;
    u.installed_tag = inst_tag;
    u.unknown_build = unknown;
    u.needs_switch = need_switch;
    u.checked = checked;
    u.error = None;
    info
}

/// Python: `update_available` — есть ли обновление: сравнение тегов; при
/// неизвестном патче — только по базе.
///
/// Чистая система (движок не установлен вовсе — installed_version() — None):
/// любой свежий релиз считаем доступным — это «установка», а не «обновление»;
/// кнопка на карточке становится «Установить движок». Тот же ответ и при смене
/// видеокарты: нужен движок другого форка, и кнопка ведёт именно на него.
pub(crate) fn update_available(app: &state::App, p: &paths::Paths) -> bool {
    let (latest, inst, unknown, need_switch) = {
        let u = upd_lock(app);
        (
            u.latest.clone(),
            u.installed_tag.clone(),
            u.unknown_build,
            u.needs_switch,
        )
    };
    if need_switch {
        return latest.as_deref().map(|l| !l.is_empty()).unwrap_or(false);
    }
    let Some(lt) = latest.as_deref().and_then(tag_tuple) else {
        return false;
    };
    if fork::installed_version(p).is_none() {
        return true; // движка нет: ставим первый (тот же поток, что и обновление)
    }
    if let Some(it) = inst.as_deref().and_then(tag_tuple) {
        return lt > it;
    }
    if unknown {
        // патч неизвестен: считаем обновление доступным, только если вышла
        // новая базовая версия
        return match (latest.as_deref().and_then(tag_base), fork::installed_version(p).as_deref().and_then(tag_base)) {
            (Some(b), Some(c)) => b > c,
            _ => false,
        };
    }
    false
}

/// Python: `_startup_update_check` — фоновая проверка обновлений при запуске
/// менеджера (только если галочка включена — решение принимает main). Кэш
/// 6 часов: свежий кэш не трогает сеть. Нашли обновление — одноразовое
/// уведомление для страницы (UPD["notify"]); ошибку GitHub тихо гасим —
/// карточка покажет её сама.
///
/// Уведомление — набор полей, а не готовая фраза: страницу переводят семь
/// языков, текст собирает JS по data-* шаблонам.
pub fn startup_check(app: &state::App) {
    {
        let mut u = upd_lock(app);
        u.checking = true;
    }
    // ошибки гасим тихо: gh_check кладёт их в UPD["error"], карточка покажет сама
    gh_check(app, false);
    let p = current_paths();
    if update_available(app, &p) {
        let mut u = upd_lock(app);
        let kind = if u.needs_switch {
            "switch" // карту сменили: нужен другой форк
        } else if fork::installed_version(&p).is_none() {
            "install" // движка нет вовсе
        } else {
            "update"
        };
        // уведомление — набор полей, а не готовая фраза: текст собирает JS
        u.notify = Some(json!({"kind": kind, "latest": u.latest,
                               "fork": u.fork_name, "repo": u.repo}));
    }
    let mut u = upd_lock(app);
    u.checking = false;
}

/// Раздел снимка `update` (Python: state() — копия UPD + available +
/// auto_check + подстановка форка из gpu_fork).
pub fn update_state(app: &state::App, gf: &Value, st: &Value) -> Value {
    let p = current_paths();
    let mut v = {
        let u = upd_lock(app);
        json!({
            "active": u.active, "checking": u.checking, "phase": u.phase,
            "got": u.got, "total": u.total, "error": u.error, "done": u.done,
            "message": u.message, "latest": u.latest,
            "installed_tag": u.installed_tag, "unknown_build": u.unknown_build,
            "checked": u.checked, "fork": u.fork, "fork_name": u.fork_name,
            "repo": u.repo, "needs_switch": u.needs_switch, "notify": u.notify,
        })
    };
    v["available"] = json!(update_available(app, &p));
    // авто-проверка обновлений движка: по умолчанию выключена (включают явно)
    v["auto_check"] = json!(
        st.get("auto_update_check")
            .cloned()
            .unwrap_or(json!(false))
            .as_bool()
            .unwrap_or(false)
    );
    // сверка видеокарты с форком: карточка подставляет текущий репозиторий,
    // если сам UPD ещё ничего не проверял (Python: upd["repo"] = upd["repo"] or gf["repo"])
    for (key, src) in [("repo", "repo"), ("fork", "fork"), ("fork_name", "fork_name")] {
        let empty = v[key].as_str().unwrap_or("").is_empty();
        if empty {
            v[key] = gf.get(src).cloned().unwrap_or(Value::Null);
        }
    }
    v
}

/// Полная копия UPD для ответа маршрута (Python: `dict(UPD)`) + available.
/// Отличается от снимка наличием `asset` и отсутствием `auto_check`.
pub(crate) fn route_upd(app: &state::App) -> Value {
    let p = current_paths();
    let mut v = {
        let u = upd_lock(app);
        json!({
            "active": u.active, "checking": u.checking, "phase": u.phase,
            "got": u.got, "total": u.total, "error": u.error, "done": u.done,
            "message": u.message, "latest": u.latest, "asset": u.asset,
            "checked": u.checked, "installed_tag": u.installed_tag,
            "unknown_build": u.unknown_build, "fork": u.fork,
            "fork_name": u.fork_name, "repo": u.repo,
            "needs_switch": u.needs_switch, "notify": u.notify,
        })
    };
    v["available"] = json!(update_available(app, &p));
    v
}

/// Python-ное `f"{x}"` для Option: None → «None» (для дословного совпадения
/// сообщений маршрута).
fn py_str(v: Option<&Value>) -> String {
    v.and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "None".to_string())
}

/// Ответ маршрута `/api/update-check` (Python: ветка в `_api`).
pub fn check_route(app: &state::App, force: bool) -> Value {
    gh_check(app, force);
    let upd = route_upd(app);
    let repo = upd.get("repo").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if let Some(err) = upd.get("error").and_then(|v| v.as_str()) {
        return json!({"ok": false, "message": err, "update": upd});
    }
    if upd
        .get("needs_switch")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        // Python: upd['fork_name'] or upd['fork'] — пустая строка тоже «нет»
        let shown = upd
            .get("fork_name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| upd.get("fork").and_then(|v| v.as_str()).filter(|s| !s.is_empty()))
            .map(|s| s.to_string())
            .unwrap_or_else(|| "None".to_string());
        return json!({
            "ok": true,
            "message": format!("Видеокарте нужен {shown} ({repo}): доступен релиз {}",
                               py_str(upd.get("latest"))),
            "update": upd,
        });
    }
    let message = match upd.get("latest").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        Some(l) => format!("Последний релиз {l} ({repo})"),
        None => "Нет данных о релизах".to_string(),
    };
    json!({"ok": true, "message": message, "update": upd})
}

// -------------------------------------------------------------  закачка обновления

/// Python: `start_update` — запускает обновление/установку последним
/// проверенным релизом форка этой видеокарты (UPD заполняет gh_check).
pub fn start_update(app: &Arc<state::App>) -> (bool, String) {
    let p = current_paths();
    let st = settings::load(&p.settings);
    let (asset, latest, inst, need_switch) = {
        let mut u = upd_lock(app);
        if u.active {
            return (false, "Обновление уже идёт".into());
        }
        // Занятие флага СРАЗУ под тем же локом, где проверка (аудит 1.2): между
        // проверкой и spawn есть сеть (fork_gate, health) — два параллельных
        // запроса обошли бы проверку и запустили два swap-воркера движка.
        u.active = true;
        u.phase = Some("download".into());
        u.got = 0;
        u.total = 0;
        u.error = None;
        u.done = false;
        u.message = None;
        (u.asset.clone(), u.latest.clone(), u.installed_tag.clone(), u.needs_switch)
    };
    // откат занятия на любой ранний выход до spawn
    let release = || {
        let mut u = upd_lock(app);
        if u.active {
            u.active = false;
            u.phase = None;
        }
    };
    let (ok, why) = fork::fork_gate(&p, &st, "install", "установка движка");
    if !ok {
        release();
        return (false, why.unwrap_or_default());
    }
    // тот же принцип, что и в update: блокирует только процесс Basalt
    // (pidfile/внешний по командной строке), а не любой ответ на порту
    if proc::server_pid(&p).is_some() {
        release();
        return (false, "Остановите сервер Basalt перед обновлением".into());
    }
    let has_url = asset
        .as_ref()
        .and_then(|a| a.get("url"))
        .and_then(|v| v.as_str())
        .map(|s| !s.is_empty())
        .unwrap_or(false);
    if !has_url {
        release();
        return (false, "Сначала проверьте обновления".into());
    }
    let url = asset.as_ref().and_then(|a| a.get("url")).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let name = asset.as_ref().and_then(|a| a.get("name")).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let size = asset.as_ref().and_then(|a| a.get("size")).and_then(|v| v.as_i64()).unwrap_or(0);
    let lt = latest.as_deref().and_then(tag_tuple);
    let it = inst.as_deref().and_then(tag_tuple);
    if let (Some(lt), Some(it)) = (lt, it) {
        if lt <= it && !need_switch {
            release();
            return (false, "Уже установлена эта версия".into());
        }
    }
    // если патч неизвестен — обновление не блокируем: пользователь решает сам
    {
        let mut u = upd_lock(app);
        u.total = size;
    }
    let app2 = Arc::clone(app);
    let latest2 = latest.clone().unwrap_or_default();
    let _ = std::thread::Builder::new()
        .name("engine-update".into())
        .spawn(move || update_worker(&app2, &name, &url, size, &latest2));
    // Python: repo = UPD["repo"] or current_repo() or "?"
    let repo = {
        let u = upd_lock(app);
        u.repo
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| fork::fork_repo(current_fork(&p, &st).as_deref()))
            .unwrap_or_else(|| "?".to_string())
    };
    let what = if need_switch {
        let shown = {
            let u = upd_lock(app);
            u.fork_name.clone().filter(|s| !s.is_empty())
        };
        format!(
            "смена движка на {}",
            shown.unwrap_or_else(|| fork::fork_name(current_fork(&p, &st).as_deref()))
        )
    } else if fork::installed_version(&p).is_some() {
        "обновление".to_string()
    } else {
        "установка движка".to_string()
    };
    let latest_shown = latest.unwrap_or_else(|| "None".to_string());
    (true, format!("Начато {what} из {repo} ({latest_shown})"))
}

/// Python: `update_worker` — фоновый поток обновления/установки движка.
///
/// Скачать архив → распаковать → проверить архитектуру бинарника → подменить
/// «полезную нагрузку» (swap_payload) → положить архив в хранилище версий →
/// при изменении зависимостей синхронизировать окружение. На чистой системе
/// (движка ещё нет) тот же поток работает как установка первого движка, а при
/// смене видеокарты — как переустановка на нужный её форк.
///
/// Модели, конфиги и локальное окружение не двигаются: swap_payload заменяет
/// только файлы самого архива. Старая версия остаётся откатываемой — её архив
/// лежит в хранилище версий (храним не больше VER_KEEP штук на форк).
fn update_worker(app: &Arc<state::App>, name: &str, url: &str, total: i64, latest: &str) {
    // имя ассета с GitHub — только имя файла (гигиена M2): разделители и «..»
    // в join не попадают; дальше имя используется и для записи, и для чистки
    let name = &crate::fmt::safe_file_name(name).unwrap_or_else(|| "release-archive".to_string());
    let p = current_paths();
    let phase = |ph: &str| {
        let mut u = upd_lock(app);
        u.phase = Some(ph.to_string());
    };
    let res = (|| -> Result<(), String> {
        let _ = fs::create_dir_all(&p.update_dir);
        let dest = p.update_dir.join(name);
        phase("download");
        let total_i = total;
        payload::http_download(url, &dest, &|got| {
            let mut u = upd_lock(app);
            u.got = got;
            // Python: UPD["total"] = total or got
            u.total = if total_i > 0 { total_i } else { got };
        })?;
        phase("extract");
        let tmp = payload::new_tree_dir(&p.engine);
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).map_err(|e| format!("{e}"))?;
        payload::extract_safe(&dest, &tmp)?;
        // единственный каталог верхнего уровня архива — и есть дерево
        let kids: Vec<PathBuf> = fs::read_dir(&tmp)
            .map_err(|e| format!("{e}"))?
            .flatten()
            .map(|e| e.path())
            .collect();
        let root = if kids.len() == 1 && kids[0].is_dir() {
            kids[0].clone()
        } else {
            tmp.clone()
        };
        if !root.join("bin").is_dir() && !root.join("serve").is_dir() {
            return Err("архив не похож на дерево Basalt (нет bin/ или serve/)".into());
        }
        let st = settings::load(&p.settings);
        let gf = fork::gpu_fork(&p, &st, false);
        if let Some(why) = payload::tree_matches_gpu(&gf, &root) {
            return Err(format!("установить нельзя: {why}"));
        }
        phase("swap");
        // занятость решаем по процессу Basalt (pidfile + внешний с путём движка
        // в командной строке): на том же порту может отвечать чужое приложение
        // (другой движок, самопальный сервер) — файлы движка при этом свободны,
        // и блокировать обновление по одному лишь ответу на /health нельзя
        if proc::server_pid(&p).is_some() {
            return Err("сервер Basalt запущен — остановите его и повторите".into());
        }
        let had_old = p.engine.join("bin").is_dir();
        let old_lock = payload::env_lock(&p.engine);
        let _ = fs::create_dir_all(&p.engine);
        payload::swap_payload(&root, &p.engine)?; // модели/конфиги/окружение не трогаем
        let _ = fs::remove_dir_all(&tmp);
        if !p.engine.join("bin").is_dir() {
            return Err("в новом дереве нет bin/".into());
        }
        payload::write_run_scripts(&p.engine).map_err(|e| format!("{e}"))?; // в архивах релиза их нет
        remember_installed(app, latest);
        // архив новой версии — в хранилище версий (откат к предыдущим)
        versions::store_version(latest, &dest).map_err(|e| format!("{e}"))?;
        let mut msg = if !had_old {
            format!("Движок установлен: {latest} (папка {}).", p.engine.display())
        } else {
            format!("Обновлено до {latest}. Предыдущая версия остаётся в хранилище для отката.")
        };
        // зависимости изменились (или это чистая установка / переустановка под
        // другую карту) — синхронизируем локальное окружение (uv, пакеты, cuBLAS)
        if !had_old || payload::env_lock(&p.engine) != old_lock || !payload::env_ready(&p.engine) {
            phase("env");
            let (ok, env_msg) = payload::ensure_uv(&p.engine, &p.update_dir);
            let (ok, env_msg) = if ok { payload::sync_env(&p.engine) } else { (ok, env_msg) };
            if !ok {
                msg += &format!(" Окружение не обновлено: {env_msg}");
            }
        }
        let pruned = versions::prune_store(&p, &gf, &[latest.to_string()]);
        if !pruned.is_empty() {
            msg += &format!(" Удалены из хранилища самые старые: {}.", pruned.join(", "));
        }
        let mut u = upd_lock(app);
        u.active = false;
        u.done = true;
        u.phase = None;
        u.message = Some(msg);
        Ok(())
    })();
    if let Err(e) = res {
        // закачка/распаковка не случились — недокачанный файл не нужен:
        // убираем, чтобы не занимать место в update_dir и не «видеть» его
        // при следующем заходе
        let _ = fs::remove_file(p.update_dir.join(name));
        let mut u = upd_lock(app);
        u.active = false;
        u.error = Some(e);
        u.phase = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Векторы сняты запуском самой Python-панели (_tag_base/_tag_tuple).
    #[test]
    fn разбор_тегов_как_у_python() {
        assert_eq!(tag_base("v0.7.3-ada.5"), Some([0, 7, 3]));
        assert_eq!(tag_base("0.7.3"), Some([0, 7, 3]));
        assert_eq!(tag_base("V1.2.3"), Some([1, 2, 3]));
        assert_eq!(tag_base("10.20.30-blackwell.7"), Some([10, 20, 30]));
        assert_eq!(tag_base("x0.7.3"), None, "префикс кроме v/V — не тег");
        assert_eq!(tag_base(""), None);
        assert_eq!(tag_base("v0.7"), None);
        assert_eq!(tag_base("vv0.7.3-ada.1"), None, "[vV]? снимает ОДИН префикс");

        assert_eq!(tag_tuple("v0.7.3-ada.5"), Some((0, 7, 3, 5)));
        assert_eq!(tag_tuple("0.7.3"), Some((0, 7, 3, 0)));
        assert_eq!(tag_tuple("vv0.7.3-ada.1"), Some((0, 7, 3, 1)), "lstrip снимает все v/V");
        assert_eq!(tag_tuple("v0.7.3-blackwell.12"), Some((0, 7, 3, 12)));
        assert_eq!(tag_tuple("0.7.3-ADA.2"), Some((0, 7, 3, 2)), "регистр не важен");
        assert_eq!(tag_tuple("0.7.3-foo.5"), Some((0, 7, 3, 0)), "чужой суффикс — патча нет");
        assert_eq!(tag_tuple("0.7.3-ada5"), Some((0, 7, 3, 5)), "отделитель необязателен");
        assert_eq!(tag_tuple("0.7.3-ampere.10"), Some((0, 7, 3, 10)));
        assert_eq!(tag_tuple("x0.7.3"), None);

        // сравнение версий: патч — четвёртый элемент
        assert!(tag_tuple("v0.7.3-ada.5").unwrap() > tag_tuple("v0.7.3-ada.4").unwrap());
        assert!(tag_tuple("v0.7.4-ada.0").unwrap() > tag_tuple("v0.7.3-ada.9").unwrap());
    }

    #[test]
    fn запись_другого_форка_не_считается() {
        let info = json!({"tag": "v0.7.3-ada.6", "method": "manager", "fork": "ada"});
        assert!(recorded_fork(&info, Some("ada")));
        assert!(!recorded_fork(&info, Some("blackwell")), "после смены карты запись чужая");
        assert!(!recorded_fork(&info, None), "карта не определена");
        assert!(recorded_fork(&json!({}), None), "пустая запись и карта None — «свой»");
    }

    #[test]
    fn py_str_как_f_строка() {
        assert_eq!(py_str(Some(&json!("v1.2.3"))), "v1.2.3");
        assert_eq!(py_str(None), "None");
        assert_eq!(py_str(Some(&json!(null))), "None");
    }
}