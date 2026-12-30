//! Хранилище версий движка: архивы по форкам, откат, чистка (Python: раздел 9b).
//!
//! Каждая версия движка, установленная или скачанная через менеджер, хранится
//! архивом в VERSIONS_DIR/<форк>/<тег>/release.tar.gz|zip — это и есть
//! «версии на диске» (не больше VER_KEEP штук на форк). Активное дерево
//! (BASALT) живёт своим ходом: смена версии подменяет только «полезную
//! нагрузку» архива, а модели, конфиги и локальное окружение остаются
//! нетронутыми.
//!
//! Архивы раскладываются по форкам (Ampere / Ada / Blackwell) по двум
//! причинам: теги между форками не уникальны, а после смены видеокарты чужие
//! архивы нельзя ни установить, ни откатить — они просто занимают место. UI и
//! чистка работают с папкой нужного форка; папки остальных форков не удаляем
//! (пользователь может вернуть прежнюю карту), но и не показываем.
//!
//! Под-партия 5b: список, чистка, удаление, кэш списка релизов. Закачка и
//! переключение (актиизация) — под-партия 5c.

use crate::{fork, paths, payload, proc, settings, state, update};
use crate::paths::current_paths;
use crate::util::now_f;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::UNIX_EPOCH;

/// Python: VER_KEEP — сколько архивов нужного форка храним.
const VER_KEEP: usize = 3;

// -------------------------------------------------------------  состояние VER

/// Python: глобальный VER + VER_LOCK — операции с хранилищем версий (скачивание
/// любой версии / откат). Отдельное состояние от UPD: карточка «Версии движка»
/// в настройках показывает свой прогресс.
#[derive(Default)]
pub struct VerState {
    pub active: bool,
    pub op: Option<String>,
    pub tag: Option<String>,
    pub phase: Option<String>,
    pub got: i64,
    pub total: i64,
    pub error: Option<String>,
    pub done: bool,
    pub message: Option<String>,
}

pub(crate) fn ver_lock(app: &state::App) -> std::sync::MutexGuard<'_, VerState> {
    app.ver.lock().unwrap_or_else(|e| e.into_inner())
}

/// Раздел снимка `versions`: что лежит на диске и ход текущей операции.
pub(crate) fn store_snapshot(app: &state::App, p: &paths::Paths, gf: &Value) -> Value {
    let store = store_list(p, gf);
    let v = ver_lock(app);
    let op = json!({"active": v.active, "op": v.op, "tag": v.tag, "phase": v.phase,
                    "got": v.got, "total": v.total, "error": v.error, "done": v.done,
                    "message": v.message});
    json!({"store": store, "op": op})
}

// -------------------------------------------------------------  раскладка

/// Python: `_safe_tag` — тег как безопасное имя каталога (TAG_RE: первая
/// буква/цифра, дальше [A-Za-z0-9._+-], весь тег целиком).
pub(crate) fn safe_tag(tag: &str) -> Option<String> {
    let t = tag.trim();
    let b = t.as_bytes();
    if b.is_empty() || !b[0].is_ascii_alphanumeric() {
        return None;
    }
    if b[1..]
        .iter()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'+' | b'-'))
    {
        Some(t.to_string())
    } else {
        None
    }
}

/// Python: `version_dir` — папка версии в хранилище: VERSIONS_DIR/<форк>/<тег>.
pub(crate) fn version_dir(p: &paths::Paths, tag: &str) -> PathBuf {
    let f = fork::fork_by_tag(tag).unwrap_or("unknown");
    p.versions_dir.join(f).join(tag)
}

/// Python: `store_fork` — архивы какого форка показываем и чистим: тот, что
/// нужен видеокарте этого ПК; если карта не опознана — тот, что лежит в папке
/// движка.
pub(crate) fn store_fork(gf: &Value) -> Option<String> {
    let pick = |key: &str| gf.get(key).and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    pick("fork").or_else(|| pick("installed")).map(|s| s.to_string())
}

/// Python: `_release_file_at` — архив версии в папке или None.
fn release_file_at(d: &Path) -> Option<PathBuf> {
    for name in ["release.tar.gz", "release.zip"] {
        let p = d.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Python: `_migrate_version_store` — ленивый перевод хранилища из старой
/// плоской раскладки VERSIONS_DIR/<тег> в раскладку по форкам
/// VERSIONS_DIR/<форк>/<тег>. Отличает их наличие архива прямо в папке: у
/// новой раскладки верхний уровень — имена форков. Повторных проходов не
/// делает (отметка ставится до работы, как у Python).
fn migrate_version_store(p: &paths::Paths) {
    static MIGRATED: OnceLock<()> = OnceLock::new();
    if MIGRATED.set(()).is_err() {
        return;
    }
    migrate_in(&p.versions_dir);
}

/// Сам перенос: папки со старым плоским расположением (архив прямо в
/// VERSIONS_DIR/<тег>) уезжают в VERSIONS_DIR/<форк>/<тег>.
fn migrate_in(dir: &Path) {
    let rd = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(_) => return,
    };
    for e in rd.flatten() {
        let d = e.path();
        if !d.is_dir() || release_file_at(&d).is_none() {
            continue; // уже разметка по форкам или мусор
        }
        let Some(tag) = d.file_name().map(|s| s.to_string_lossy().to_string()) else { continue };
        let f = fork::fork_by_tag(&tag).unwrap_or("unknown");
        let dst = dir.join(f).join(&tag);
        if fs::create_dir_all(dst.parent().unwrap_or(dir)).is_err() {
            continue;
        }
        // тот же диск — обычный rename (Python: shutil.move)
        let _ = fs::rename(&d, &dst);
    }
}

/// Python: `_fork_store_dir` — папка хранилища нужного форка (None — форк
/// неизвестен, обходить нечего).
fn fork_store_dir(p: &paths::Paths, gf: &Value) -> Option<PathBuf> {
    let key = store_fork(gf)?;
    migrate_version_store(p);
    let d = p.versions_dir.join(&key);
    if d.is_dir() {
        Some(d)
    } else {
        None
    }
}

/// Python: `_release_file` — архив версии в хранилище или None.
pub(crate) fn release_file(p: &paths::Paths, tag: &str) -> Option<PathBuf> {
    release_file_at(&version_dir(p, tag))
}

/// Python: `_installed_tag` — тег активной версии (запись installed-version.json).
pub fn installed_tag(p: &paths::Paths) -> Option<String> {
    let info = paths::read_json(&p.installed);
    let t = info.get("tag").and_then(|v| v.as_str())?;
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

/// Ключ сортировки тега: Python `_tag_tuple(tag) or (0, 0, 0, 0)`.
fn sort_key(tag: &str) -> (u64, u64, u64, u64) {
    update::tag_tuple(tag).unwrap_or((0, 0, 0, 0))
}

fn dir_tag(d: &Path) -> String {
    d.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}

// -------------------------------------------------------------  список и чистка

/// Python: `versions_store_list` — версии на диске для UI: тег, размер архива,
/// дата, признак активной. Показываем только форк этой видеокарты.
pub(crate) fn store_list(p: &paths::Paths, gf: &Value) -> Vec<Value> {
    let Some(base) = fork_store_dir(p, gf) else {
        return Vec::new();
    };
    let inst = installed_tag(p);
    let rd = match fs::read_dir(&base) {
        Ok(rd) => rd,
        Err(_) => return Vec::new(),
    };
    let mut out: Vec<Value> = Vec::new();
    for e in rd.flatten() {
        let d = e.path();
        if !d.is_dir() {
            continue;
        }
        // недокачанный/сбойный (без архива) — не показываем
        let Some(rel) = release_file_at(&d) else { continue };
        let Ok(md) = rel.metadata() else { continue };
        let tag = dir_tag(&d);
        let mtime = md
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        out.push(json!({"tag": tag, "size": md.len(), "mtime": mtime,
                        "active": inst.as_deref() == Some(tag.as_str())}));
    }
    out.sort_by(|a, b| {
        sort_key(b["tag"].as_str().unwrap_or("")).cmp(&sort_key(a["tag"].as_str().unwrap_or("")))
    });
    out
}

/// Python: `prune_version_store` — чистка хранилища: не больше VER_KEEP
/// архивов нужного форка (свежих по номеру версии). Архивы других форков не
/// трогаем: их владелец может вернуть прежнюю карту.
///
/// protect — теги, которые удалять нельзя (активная версия и только что
/// скачанная/обновлённая): они занимают слоты первыми, иначе получается
/// абсурд — только что скачанная старая версия удалялась бы сразу.
/// Возвращает список удалённых тегов.
pub(crate) fn prune_store(p: &paths::Paths, gf: &Value, protect: &[String]) -> Vec<String> {
    let Some(base) = fork_store_dir(p, gf) else {
        return Vec::new();
    };
    prune_at(&base, installed_tag(p).as_deref(), protect)
}

/// Чистка в конкретном каталоге хранилища (отделено от Paths, чтобы юнит-тест
/// играл во временном каталоге): protected-теги плюс самые свежие до VER_KEEP.
fn prune_at(base: &Path, inst: Option<&str>, protect: &[String]) -> Vec<String> {
    let mut protected: Vec<String> = protect.iter().filter(|t| !t.is_empty()).cloned().collect();
    if let Some(inst) = inst {
        if !inst.is_empty() && !protected.contains(&inst.to_string()) {
            protected.push(inst.to_string());
        }
    }
    let rd = match fs::read_dir(base) {
        Ok(rd) => rd,
        Err(_) => return Vec::new(),
    };
    let mut dirs: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|d| d.is_dir() && release_file_at(d).is_some())
        .collect();
    dirs.sort_by(|a, b| sort_key(&dir_tag(b)).cmp(&sort_key(&dir_tag(a))));
    // защищённые занимают слоты первыми (даже если их больше VER_KEEP)
    let mut keep: Vec<String> = dirs
        .iter()
        .map(|d| dir_tag(d))
        .filter(|n| protected.contains(n))
        .collect();
    for d in &dirs {
        if keep.len() >= VER_KEEP {
            break;
        }
        let name = dir_tag(d);
        if !keep.contains(&name) {
            keep.push(name);
        }
    }
    let mut removed: Vec<String> = Vec::new();
    for d in &dirs {
        let name = dir_tag(d);
        if keep.contains(&name) {
            continue;
        }
        let _ = fs::remove_dir_all(d);
        removed.push(name);
    }
    // папки без архива (упавшая загрузка) — подчищаем, кроме защищённых
    if let Ok(rd2) = fs::read_dir(base) {
        for e in rd2.flatten() {
            let d = e.path();
            let name = dir_tag(&d);
            if d.is_dir() && release_file_at(&d).is_none() && !protected.contains(&name) {
                let _ = fs::remove_dir_all(&d);
            }
        }
    }
    removed
}

// -------------------------------------------------------------  список релизов

/// Python: `versions_available` — список релизов форка этой видеокарты для
/// «скачать любую версию» (кэш 6 часов — неаутентифицированный API GitHub
/// ограничен 60 запросами в час). Элемент: {tag, size, has_asset}.
///
/// Пустой список, если карта не опознана или не поддерживается: показывать
/// релизы чужого форка — значит подталкивать к установке движка, который не
/// запустится. Кэш помечен форком: после переезда на другую карту список
/// не используется.
pub fn available(p: &paths::Paths, gf: &Value, force: bool) -> Result<Vec<Value>, String> {
    let repo = fork::fork_repo(gf.get("fork").and_then(|v| v.as_str())).filter(|r| !r.is_empty());
    let Some(repo) = repo else {
        return Ok(Vec::new());
    };
    let now = now_f();
    let info = paths::read_json(&p.versions_list);
    let fresh = info.get("fork").and_then(|v| v.as_str()) == gf.get("fork").and_then(|v| v.as_str())
        && !force
        && now - info.get("ts").and_then(|v| v.as_f64()).unwrap_or(0.0) < 6.0 * 3600.0;
    if fresh {
        return Ok(info
            .get("tags")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default());
    }
    let rels = update::gh_json(&update::releases_api(&repo, "?per_page=30"))?;
    // Python: .zip на Windows, .tar.gz на Linux
    let want = format!("-{}{}", fork::arch_tag(), fork::archive_suffix());
    let mut tags: Vec<Value> = Vec::new();
    for r in rels.as_array().map(|a| a.iter()).into_iter().flatten() {
        let tag = r.get("tag_name").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if tag.is_empty() {
            continue;
        }
        if r.get("draft").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        if r.get("prerelease").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        let mut size = 0i64;
        let mut has = false;
        for a in r
            .get("assets")
            .and_then(|v| v.as_array())
            .map(|a| a.iter())
            .into_iter()
            .flatten()
        {
            if a.get("name").and_then(|v| v.as_str()).unwrap_or("").ends_with(&want) {
                has = true;
                size = a.get("size").and_then(|v| v.as_i64()).unwrap_or(0);
                break;
            }
        }
        tags.push(json!({"tag": tag, "size": size, "has_asset": has}));
    }
    let _ = paths::write_json(
        &p.versions_list,
        &json!({"ts": now, "fork": gf.get("fork").cloned().unwrap_or(Value::Null), "tags": tags}),
    );
    Ok(tags)
}

/// Прогрев кэша релизов при запуске (тот же приём, что startup_check у
/// обновлений движка и панели): первый клик по карточке «скачать любую
/// версию» не ждёт сеть GitHub. Если кэш свежий — available() вообще не
/// идёт в сеть; ошибки тихо игнорируются — кнопка сообщит о них при клике.
pub fn startup_warm() {
    let p = current_paths();
    let st = settings::load(&p.settings);
    let gf = fork::gpu_fork(&p, &st, false);
    let _ = available(&p, &gf, false);
}

/// Python: `tag_fork_error` — причина, по которой версией tag нельзя управлять
/// на этом ПК (None — можно). Хранилище версий переживает смену видеокарты,
/// и карточка иначе предложила бы откатиться на архив чужого форка.
pub(crate) fn tag_fork_error(gf: &Value, tag: &str) -> Option<String> {
    let can_install = gf.get("can_install").and_then(|v| v.as_bool()).unwrap_or(false);
    if !can_install {
        let msg = fork::message_text(gf);
        return Some(if msg.is_empty() {
            "Видеокарта не определена".to_string()
        } else {
            msg.to_string()
        });
    }
    let tf = fork::fork_by_tag(tag);
    let want = gf.get("fork").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    if let (Some(w), Some(t)) = (want, tf) {
        if t != w {
            let gpu = gf.get("gpu").and_then(|v| v.as_str()).unwrap_or("");
            return Some(format!(
                "Версия {tag} — это {}, а видеокарте {gpu} нужен {}",
                fork::fork_name(Some(t)),
                fork::fork_name(Some(w))
            ));
        }
    }
    None
}

// -------------------------------------------------------------  удаление

/// Python: `delete_version` — удаляет архив версии из хранилища. Движок при
/// этом продолжает работать (его файлы лежат в папке движка) — пропадает
/// только откат к этой версии.
pub(crate) fn delete_version(app: &state::App, tag: &str) -> (bool, String) {
    let Some(tag) = safe_tag(tag) else {
        return (false, "Некорректное имя версии".into());
    };
    {
        let v = ver_lock(app);
        if v.active {
            return (false, "Операция с версиями уже идёт".into());
        }
    }
    let p = current_paths();
    let d = version_dir(&p, &tag);
    if !d.is_dir() {
        return (false, format!("Версия {tag} не на диске"));
    }
    let _ = fs::remove_dir_all(&d);
    let extra = if installed_tag(&p).as_deref() == Some(tag.as_str()) {
        " Это активная версия — откат к ней станет недоступен."
    } else {
        ""
    };
    (true, format!("Версия {tag} удалена из хранилища.{extra}"))
}

/// Python: `delete_all_versions` — удаляет все архивы версий из хранилища.
/// Движок и модели не затрагиваются.
pub(crate) fn delete_all_versions(app: &state::App, gf: &Value) -> (bool, String) {
    {
        let v = ver_lock(app);
        if v.active {
            return (false, "Операция с версиями уже идёт".into());
        }
    }
    let p = current_paths();
    if !p.versions_dir.is_dir() {
        return (false, "На диске нет версий".into());
    }
    let n = store_list(&p, gf).len();
    // Чистим архивы ТОГО ЖЕ форка, что показываем списком (docs модуля:
    // «папки остальных форков не удаляем»). Голый remove_dir_all(versions_dir)
    // сносил чужие форки и врёт в отчёте, где n считался только по своему.
    let Some(f) = store_fork(gf) else {
        return (false, "Форк не определён — удаление версий отменено".into());
    };
    let dir = p.versions_dir.join(&f);
    if !dir.is_dir() {
        return (false, "На диске нет версий".into());
    }
    let _ = fs::remove_dir_all(&dir);
    (true, format!(
        "Из хранилища удалено версий: {n} (форк {f}). Движок и модели не затрагиваются."
    ))
}

// -------------------------------------------------------------  откат и переключение

/// Python: `_store_version` — перекладывает скачанный архив в хранилище
/// версий (VERSIONS_DIR/<форк>/<тег>/release.tar.gz|zip).
pub(crate) fn store_version(tag: &str, src: &Path) -> std::io::Result<()> {
    // тег идёт в путь — санитизация та же, что в UI-пути (402/483/610):
    // путь сборки хранилища не должен зависеть от внешнего имени тега
    let Some(tag) = safe_tag(tag) else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("некорректный тег версии: {tag}"),
        ));
    };
    let p = current_paths();
    let d = version_dir(&p, &tag);
    fs::create_dir_all(&d)?;
    let ext = if src.to_string_lossy().to_lowercase().ends_with(".zip") {
        ".zip"
    } else {
        ".tar.gz"
    };
    let dst = d.join(format!("release{ext}"));
    if dst.is_dir() {
        let _ = fs::remove_dir_all(&dst);
    } else if dst.is_file() {
        let _ = fs::remove_file(&dst);
    }
    payload::move_path(src, &dst)
}

/// VER: ошибка операции (активность снять, фазу сбросить).
fn ver_error(app: &state::App, msg: String) {
    let mut v = ver_lock(app);
    v.active = false;
    v.error = Some(msg);
    v.phase = None;
}

/// Сервер жив? Только процесс Basalt: свой PIDFILE или внешний процесс с путём
/// движка в командной строке. Ответ HTTP на том же порту от чужого приложения
/// движок не занимает — откат и замена файлов ему не мешают.
fn server_running(p: &paths::Paths) -> bool {
    proc::server_pid(p).is_some()
}

/// Python: `start_activate` — откат движка к версии из хранилища: подмена
/// нагрузки, при изменении зависимостей — синхронизация окружения. Сервер
/// должен быть остановлен.
pub(crate) fn start_activate(app: &Arc<state::App>, tag: &str) -> (bool, String) {
    let Some(tag) = safe_tag(tag) else {
        return (false, "Некорректное имя версии".into());
    };
    let p = current_paths();
    let st = settings::load(&p.settings);
    let gf = fork::gpu_fork(&p, &st, false);
    if let Some(err) = tag_fork_error(&gf, &tag) {
        return (false, err);
    }
    {
        let mut v = ver_lock(app);
        if v.active {
            return (false, "Операция с версиями уже идёт".into());
        }
        // занятие СРАЗУ под тем же локом, где проверка (аудит 1.2): между
        // проверкой и spawn — диск и health-опрос, два запроса обошли бы проверку
        v.active = true;
        v.op = Some("activate".into());
        v.tag = Some(tag.clone());
        v.phase = Some("extract".into());
        v.got = 0;
        v.total = 0;
        v.error = None;
        v.done = false;
        v.message = None;
    }
    // откат занятия на любой ранний выход до spawn
    let release = || {
        let mut v = ver_lock(app);
        if v.active {
            v.active = false;
            v.op = None;
            v.tag = None;
            v.phase = None;
        }
    };
    let rel = match release_file(&p, &tag) {
        Some(rel) => rel,
        None => {
            release();
            return (false, format!("Версия {tag} не на диске — сначала скачайте её"));
        }
    };
    if server_running(&p) {
        release();
        return (false, "Остановите сервер Basalt перед откатом".into());
    }
    if installed_tag(&p).as_deref() == Some(tag.as_str()) {
        release();
        return (false, "Эта версия уже установлена".into());
    }
    let size = fs::metadata(&rel).map(|m| m.len() as i64).unwrap_or(0);
    {
        let mut v = ver_lock(app);
        v.total = size;
    }
    let app2 = Arc::clone(app);
    let tag2 = tag.clone();
    let _ = std::thread::Builder::new()
        .name(format!("activate-{tag}"))
        .spawn(move || activate_worker(&app2, &tag2, &rel));
    (true, format!("Откатываю движок к {tag}"))
}

/// Python: `activate_worker` — фоновый поток отката: распаковка архива →
/// сверка архитектуры с картой → подмена нагрузки → окружение.
///
/// Модели, конфиги и окружение не двигаются: swap_payload заменяет только
/// файлы самого архива. Окружение синхронизируется, если «замок» зависимостей
/// версии отличается от текущего (иначе .venv остаётся как есть).
fn activate_worker(app: &Arc<state::App>, tag: &str, rel: &Path) {
    let p = current_paths();
    let t = p.update_dir.join(format!("activate-{tag}"));
    let res = (|| -> Result<(), String> {
        let _ = fs::remove_dir_all(&t);
        fs::create_dir_all(&t).map_err(|e| format!("{e}"))?;
        {
            let mut v = ver_lock(app);
            v.phase = Some("extract".into());
        }
        payload::extract_safe(rel, &t)?;
        // единственный каталог верхнего уровня архива — и есть дерево
        let mut root = t.clone();
        let kids: Vec<PathBuf> = fs::read_dir(&t)
            .map_err(|e| format!("{e}"))?
            .flatten()
            .map(|e| e.path())
            .collect();
        if kids.len() == 1 && kids[0].is_dir() {
            root = kids[0].clone();
        }
        if !root.join("bin").is_dir() && !root.join("serve").is_dir() {
            return Err("архив не похож на дерево Basalt (нет bin/ или serve/)".into());
        }
        let st = settings::load(&p.settings);
        let gf = fork::gpu_fork(&p, &st, false);
        if let Some(why) = payload::tree_matches_gpu(&gf, &root) {
            return Err(format!("установить нельзя: {why}"));
        }
        {
            let mut v = ver_lock(app);
            v.phase = Some("swap".into());
        }
        if server_running(&p) {
            return Err("сервер Basalt запущен — остановите его и повторите".into());
        }
        let old_lock = payload::env_lock(&p.engine);
        let _ = fs::create_dir_all(&p.engine);
        payload::swap_payload(&root, &p.engine)?;
        let _ = fs::remove_dir_all(&t);
        update::remember_installed(app, tag);
        // Окружение пересобираем, только когда в новом дереве есть из чего:
        // без uv.lock/requirements.txt попытка честно провалится и добавит в
        // отчёт длинное «окружение не обновлено», которого пользователь не
        // просил — в дереве движка зависимостей просто нет.
        let new_lock = payload::env_lock(&p.engine);
        let mut msg = format!("Движок откачен к {tag}.");
        if new_lock.is_some() && (new_lock != old_lock || !payload::env_ready(&p.engine)) {
            {
                let mut v = ver_lock(app);
                v.phase = Some("env".into());
            }
            let (ok, env_msg) = payload::ensure_uv(&p.engine, &p.update_dir);
            let (ok, env_msg) = if ok { payload::sync_env(&p.engine) } else { (ok, env_msg) };
            if !ok {
                msg += &format!(" Окружение не обновлено: {env_msg}");
            }
        }
        let pruned = prune_store(&p, &gf, &[tag.to_string()]);
        if !pruned.is_empty() {
            msg += &format!(" Удалены из хранилища самые старые: {}.", pruned.join(", "));
        }
        let mut v = ver_lock(app);
        v.active = false;
        v.done = true;
        v.phase = None;
        v.message = Some(msg);
        Ok(())
    })();
    if let Err(e) = res {
        ver_error(app, e);
    }
    let _ = fs::remove_dir_all(&t); // недопакованный мусор — уборка (Python: finally)
}

/// Python: `start_version_switch` — переключает движок на версию: если её
/// архива ещё нет на диске — сначала скачивает его из репозитория форка этой
/// карты, затем подменяет нагрузку. Сервер должен быть остановлен. Модели и
/// локальное окружение не затрагиваются.
pub(crate) fn start_version_switch(app: &Arc<state::App>, tag: &str) -> (bool, String) {
    let Some(tag) = safe_tag(tag) else {
        return (false, "Некорректное имя версии".into());
    };
    let p = current_paths();
    let st = settings::load(&p.settings);
    let gf = fork::gpu_fork(&p, &st, false);
    if let Some(err) = tag_fork_error(&gf, &tag) {
        return (false, err);
    }
    {
        let mut v = ver_lock(app);
        if v.active {
            return (false, "Операция с версиями уже идёт".into());
        }
        // занятие СРАЗУ под тем же локом (аудит 1.2): до spawn ещё gh_json
        // (сеть) — второй параллельный запрос не должен проскочить проверку
        v.active = true;
        v.op = Some("switch".into());
        v.tag = Some(tag.clone());
        v.phase = Some("download".into());
        v.got = 0;
        v.total = 0;
        v.error = None;
        v.done = false;
        v.message = None;
    }
    // откат занятия на любой ранний выход до spawn
    let release = || {
        let mut v = ver_lock(app);
        if v.active {
            v.active = false;
            v.op = None;
            v.tag = None;
            v.phase = None;
        }
    };
    if installed_tag(&p).as_deref() == Some(tag.as_str()) {
        release();
        return (false, "Эта версия уже установлена".into());
    }
    if release_file(&p, &tag).is_some() {
        // уже на диске — обычный откат (start_activate заново займёт флаг сам)
        release();
        return start_activate(app, &tag);
    }
    let repo = match fork::fork_repo(gf.get("fork").and_then(|v| v.as_str())) {
        Some(r) if !r.is_empty() => r,
        _ => {
            release();
            let msg = fork::message_text(&gf);
            return (
                false,
                if msg.is_empty() { "Видеокарта не определена".into() } else { msg.to_string() },
            );
        }
    };
    // Python: .zip на Windows, .tar.gz на Linux
    let want = format!("-{}{}", fork::arch_tag(), fork::archive_suffix());
    let rel = match update::gh_json(&update::releases_api(&repo, &format!("/tags/{tag}"))) {
        Ok(r) => r,
        Err(e) => {
            release();
            return (false, format!("GitHub недоступен: {e}"));
        }
    };
    let mut url: Option<String> = None;
    let mut size = 0i64;
    for a in rel
        .get("assets")
        .and_then(|v| v.as_array())
        .map(|a| a.iter())
        .into_iter()
        .flatten()
    {
        if a
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .ends_with(&want)
        {
            url = a
                .get("browser_download_url")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());
            size = a.get("size").and_then(|v| v.as_i64()).unwrap_or(0);
            break;
        }
    }
    let Some(url) = url else {
        release();
        return (false, format!("В релизе {tag} нет архива для этой платформы"));
    };
    if server_running(&p) {
        release();
        return (false, "Остановите сервер Basalt перед переключением версии".into());
    }
    {
        let mut v = ver_lock(app);
        v.total = size;
    }
    let app2 = Arc::clone(app);
    let tag2 = tag.clone();
    let _ = std::thread::Builder::new()
        .name(format!("switch-{tag}"))
        .spawn(move || version_switch_worker(&app2, &tag2, &url, size));
    (true, format!("Скачиваю версию {tag} и переключаю движок"))
}

/// Python: `version_switch_worker` — скачивание + переключение одной
/// операцией: архив в хранилище, затем activate_worker (состояние VER
/// остаётся занятым до конца всей операции).
fn version_switch_worker(app: &Arc<state::App>, tag: &str, url: &str, _total: i64) {
    let p = current_paths();
    let _ = fs::create_dir_all(&p.versions_dir);
    let d = version_dir(&p, tag);
    let _ = fs::remove_dir_all(&d); // папка от неудачной попытки
    let ext = if url.to_lowercase().ends_with(".zip") { ".zip" } else { ".tar.gz" };
    let dest = d.join(format!("release{ext}"));
    let part = PathBuf::from(format!("{}{}", dest.to_string_lossy(), ".part"));
    if let Err(e) = fs::create_dir_all(&d) {
        ver_error(app, format!("{e}"));
        return;
    }
    let r = payload::http_download(url, &part, &|got| {
        let mut v = ver_lock(app);
        v.got = got;
    });
    if let Err(e) = r {
        let _ = fs::remove_file(&part);
        ver_error(app, e);
        return;
    }
    if let Err(e) = payload::move_path(&part, &dest) {
        let _ = fs::remove_file(&part);
        ver_error(app, format!("{e}"));
        return;
    }
    // activate_worker сам завершает VER (done/error)
    activate_worker(app, tag, &dest);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn безопасный_тег() {
        assert_eq!(safe_tag("v0.7.3-ada.5").as_deref(), Some("v0.7.3-ada.5"));
        assert_eq!(safe_tag("  v1.0.0-blackwell.12  ").as_deref(), Some("v1.0.0-blackwell.12"));
        assert_eq!(safe_tag("v1.0.0+build.1~x"), None, "тильда вне класса");
        assert_eq!(safe_tag("../escape"), None, "точка-точка-слэш: первая буква '.' — не алниф");
        assert_eq!(safe_tag("-lead"), None, "дефис первой — не алниф");
        assert_eq!(safe_tag(""), None);
        assert_eq!(safe_tag("v1.0.0_ada").as_deref(), Some("v1.0.0_ada"), "подчёркивание в классе");
    }

    #[test]
    fn чужой_форк_нельзя_откатить() {
        let gf = json!({"fork": "ada", "can_install": true, "gpu": "RTX 4090",
                        "message": ""});
        assert_eq!(tag_fork_error(&gf, "v0.7.3-ada.5"), None);
        assert_eq!(tag_fork_error(&gf, "v0.7.3-blackwell.1").as_deref(),
                   Some("Версия v0.7.3-blackwell.1 — это Basalt, а видеокарте RTX 4090 нужен Basalt-Ada"));
        // тег v<цифра> без суффикса — по умолчанию blackwell (логика fork_by_tag),
        // а значит «чужой» для карты Ada
        assert_eq!(tag_fork_error(&gf, "v9.9.9-unknown").as_deref(),
                   Some("Версия v9.9.9-unknown — это Basalt, а видеокарте RTX 4090 нужен Basalt-Ada"));
        // тег вовсе без форка — не чужой
        assert_eq!(tag_fork_error(&gf, "release-9"), None);
        let bad = json!({"fork": null, "can_install": false, "gpu": "", "message": ""});
        assert_eq!(tag_fork_error(&bad, "v0.7.3-ada.5").as_deref(), Some("Видеокарта не определена"));
    }

    /// Архив версии в каталоге — содержимое для проверки не важно.
    /// Пустой форк — старая плоская раскладка (архив прямо в base/<тег>).
    fn put_release(base: &Path, fork: &str, tag: &str) {
        let d = if fork.is_empty() { base.join(tag) } else { base.join(fork).join(tag) };
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("release.tar.gz"), b"fake archive").unwrap();
    }

    #[test]
    fn чистка_хранит_свежие_и_защищённые() {
        let dir = std::env::temp_dir().join("basalt-versions-test-prune");
        let _ = fs::remove_dir_all(&dir);
        let base = dir.join("ada"); // prune_at работает с папкой форка
        for tag in ["v0.7.3-ada.6", "v0.7.3-ada.5", "v0.7.3-ada.4", "v0.7.3-ada.3", "v0.7.3-ada.2"] {
            put_release(&base, "", tag);
        }
        // самая старая защищена: слоты достаются ей и двум свежим
        let removed = prune_at(&base, None, &["v0.7.3-ada.2".to_string()]);
        assert_eq!(removed, vec!["v0.7.3-ada.4", "v0.7.3-ada.3"]);
        assert!(base.join("v0.7.3-ada.6/release.tar.gz").is_file());
        assert!(base.join("v0.7.3-ada.2/release.tar.gz").is_file(), "защищённая цела");
        assert!(!base.join("v0.7.3-ada.4").exists());

        // активная версия тоже защищена (inst)
        let removed = prune_at(&base, Some("v0.7.3-ada.6"), &[]);
        assert!(removed.is_empty(), "осталось ровно VER_KEEP=3");
        assert_eq!(fs::read_dir(&base).unwrap().count(), 3);

        // папка без архива (упавшая загрузка) подчищается
        fs::create_dir_all(base.join("v0.7.3-ada.1")).unwrap();
        let removed = prune_at(&base, None, &[]);
        assert!(removed.is_empty(), "пустышки не «версии», в удалённых их нет");
        assert!(!base.join("v0.7.3-ada.1").exists());
        // защищённая пустышка не трогается
        fs::create_dir_all(base.join("v0.7.3-ada.0")).unwrap();
        prune_at(&base, None, &["v0.7.3-ada.0".to_string()]);
        assert!(base.join("v0.7.3-ada.0").is_dir());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn миграция_плоской_раскладки() {
        let dir = std::env::temp_dir().join("basalt-versions-test-migrate");
        let _ = fs::remove_dir_all(&dir);
        // старое плоское расположение: архив прямо в VERSIONS_DIR/<тег>
        put_release(&dir, "", "v0.7.2-ada.9");
        // новое: верхний уровень — имя форка, архива там нет
        fs::create_dir_all(dir.join("blackwell")).unwrap();
        fs::write(dir.join("blackwell/musor.txt"), b"x").unwrap();
        migrate_in(&dir);
        assert!(dir.join("ada/v0.7.2-ada.9/release.tar.gz").is_file(),
            "папка ada-тега уехала в свою разметку");
        assert!(!dir.join("v0.7.2-ada.9").exists());
        assert!(dir.join("blackwell/musor.txt").is_file(), "форк-папка не тронута");
        // тег вовсе без форка (не v<цифра>) — в «unknown»
        put_release(&dir, "", "release-1");
        migrate_in(&dir);
        assert!(dir.join("unknown/release-1/release.tar.gz").is_file());
        let _ = fs::remove_dir_all(&dir);
    }
}