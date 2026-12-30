//! Обновление самой панели: релизы MANAGER_REPO (Python: раздел 9b2).
//!
//! Путь тот же, что у движка: спрашиваем релизы на GitHub, сравниваем тег с
//! MANAGER_VERSION, предлагаем скачать файл релиза. Отличий два, оба
//! сознательные: архивы предыдущих версий НЕ хранятся (в manager-updates
//! лежит ровно один свежий файл) и отката нет — панель не подменяет свою
//! нагрузку, а меняет копию своего кода атомарной записью.
//!
//! Источник — релизы MANAGER_REPO, читаются анонимно (те же 60 запросов в час
//! на адрес, что и список релизов движка). Поэтому в карточке видна причина:
//! закрытый репозиторий или лимит GitHub — не «обновлений нет».
//!
//! Состояние MUPD отдельно от UPD движка: у менеджера и движка разные
//! релизы, разные папки и разные кнопки, и общий замок остановил бы
//! обновление движка, пока качается панель.
//!
//! Расхождения с Python (см. раздел 13.4 аудита):
//! * проверка «файл компилируется» (compile()) не воспроизводима без
//!   Python-интерпретатора — её заменяют проверка размера и маркера версии;
//! * ветки Windows (IS_WIN) недостижимы: Rust-панель Linux-first.

use crate::{dl, msg, paths, payload, settings, state, update};
use crate::paths::current_paths;
use crate::util::now_f;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::sync::Arc;

/// Минимальный размер бинаря в комплекте: бинарь панели заведомо больше
/// мегабайта; меньше — не он.
const KIT_BIN_MIN: usize = 1_000_000;

// -------------------------------------------------------------  состояние MUPD

/// Python: глобальный MUPD + MUPD_LOCK.
#[derive(Default)]
pub struct MupdState {
    pub active: bool,
    pub checking: bool,
    pub phase: Option<String>,
    pub got: i64,
    pub total: i64,
    pub error: Option<String>,
    pub done: bool,
    pub message: Option<String>,
    pub latest: Option<String>,
    pub prerelease: bool,
    pub asset: Option<Value>,
    pub file: Option<String>,
    pub notes: Option<String>,
    pub checked: f64,
    pub mode: Option<String>,
    pub applied: Option<String>,
    pub notify: Option<Value>,
}

pub(crate) fn mupd_lock(app: &state::App) -> std::sync::MutexGuard<'_, MupdState> {
    app.mupd.lock().unwrap_or_else(|e| e.into_inner())
}

// -------------------------------------------------------------  запросы GitHub

/// Python: `_manager_gh_json` — GET к GitHub API с понятной ошибкой вместо
/// голого HTTPError: 404 — репозиторий закрыт, 401/403 — анонимный лимит.
/// Сам запрос (заголовки и таймаут) общий с update::gh_json — update::gh_get.
fn gh_json_manager(url: &str) -> Result<Value, String> {
    match update::gh_get(url) {
        Ok(r) => match r.into_string() {
            Ok(body) => serde_json::from_str(&body).map_err(|e| format!("{e}")),
            Err(e) => Err(format!(
                "GitHub недоступен: <urlopen error {}>",
                dl::py_like_io_err(&e)
            )),
        },
        Err(ureq::Error::Status(code, _)) => match code {
            404 => Err(format!(
                "GitHub не отдаёт релизы {} (404): репозиторий закрыт или релизов ещё нет",
                state::MANAGER_REPO
            )),
            401 | 403 => Err(format!(
                "GitHub отклонил запрос ({code}): исчерпан анонимный лимит 60 запросов в час — попробуйте позже"
            )),
            _ => Err(format!("GitHub ответил {code}")),
        },
        Err(e) => Err(format!("GitHub недоступен: {}", dl::py_like_err(&e))),
    }
}

// -------------------------------------------------------------  архитектура и режим

/// Python: `manager_arch` — архитектура для имён файлов релиза панели.
pub(crate) fn manager_arch() -> String {
    payload::read_machine()
}

/// Python: `manager_run_mode` — как запущена панель: «windows», «appimage»,
/// «installed» (копия в ~/.local/lib) или «source» (из папки проекта). Режим
/// решает, какой файл релиза просить и можно ли обновить копию без участия
/// пользователя.
pub(crate) fn manager_run_mode() -> &'static str {
    #[cfg(windows)]
    {
        return "windows";
    }
    #[cfg(unix)]
    {
        if std::env::var("APPIMAGE").is_ok() {
            return "appimage";
        }
        // маркер установленной копии — пишет --install рядом с бинарём
        if paths::home()
            .join(".local")
            .join("lib")
            .join("basalt-manager")
            .join(".installed")
            .is_file()
        {
            return "installed";
        }
        "source"
    }
}

/// Python: `_arch_of_name` — архитектура, отмеченная в имени файла релиза
/// (None — файл без отметки, то есть общий для всех архитектур).
fn arch_of_name(name: &str) -> Option<&'static str> {
    let low = name.to_lowercase();
    // порядок как у словаря Python: x86_64 первым
    for (arch, toks) in [
        ("x86_64", ["x86_64", "amd64"]),
        ("aarch64", ["aarch64", "arm64"]),
    ] {
        if toks.iter().any(|t| low.contains(t)) {
            return Some(arch);
        }
    }
    None
}

/// Python: `manager_asset_kinds` — какие файлы релиза годятся для этой
/// системы и чем они считаются, в порядке предпочтения: (окончание имени,
/// назначение). Окончания проверяются по порядку, поэтому более конкретные
/// стоят раньше: «-setup.exe» до «.exe», «-linux.tar.gz» до «.tar.gz».
fn asset_kinds() -> Vec<(&'static str, &'static str)> {
    asset_kinds_for(cfg!(windows))
}

/// Таблица окончаний как параметр — Windows-таблица фиксируется юнит-тестом
/// на любой машине (иначе cfg-ветка не проверялась бы никогда).
fn asset_kinds_for(win: bool) -> Vec<(&'static str, &'static str)> {
    if win {
        return vec![
            ("-setup.exe", "installer"),
            ("-windows.zip", "kit"),
            (".exe", "installer"),
            (".zip", "kit"),
        ];
    }
    if manager_run_mode() == "appimage" {
        // из AppImage удобнее остаться при своём формате, но .sh-установщик
        // тоже годится: он поставит копию в систему (режим «installed»)
        vec![
            ("-x86_64.appimage", "appimage"),
            (".appimage", "appimage"),
            (".sh", "installer"),
        ]
    } else {
        vec![
            ("-linux.tar.gz", "kit"),
            (".tar.gz", "kit"),
            (".tgz", "kit"),
            ("-linux.sh", "installer"),
            (".sh", "installer"),
        ]
    }
}

/// Python: `manager_pick_asset` — файл релиза, подходящий этой системе:
/// {name, url, size, kind}. Сначала назначение по порядку из
/// manager_asset_kinds, внутри назначения — файл своей архитектуры; общий
/// (без отметки архитектуры) годится для любой. Файл чужой архитектуры не
/// берётся никогда.
fn pick_asset(assets: &[Value]) -> Option<Value> {
    let own = manager_arch();
    let kinds = asset_kinds();
    let mut scored: Vec<((usize, u8), Value)> = Vec::new();
    for a in assets {
        let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let low = name.to_lowercase();
        // терминальный ассет (-Terminal-…exe) — НЕ установщик панели: без этого
        // правила «.exe»→installer тянет его как запасной вариант (аудит 1.2)
        if low.contains("-terminal-") {
            continue;
        }
        // hit = первое по порядку окончание, на которое тянется имя
        let Some((order, kind)) = kinds
            .iter()
            .enumerate()
            .find(|(_, (suf, _))| low.ends_with(suf))
            .map(|(i, (_, k))| (i, *k))
        else {
            continue;
        };
        let arch = arch_of_name(name);
        if arch.is_some() && arch != Some(own.as_str()) {
            continue;
        }
        let item = json!({
            "name": name,
            "url": a.get("browser_download_url"),
            "size": a.get("size").and_then(|v| v.as_i64()).unwrap_or(0),
            "kind": kind,
        });
        // Python: 0 если своя архитектура (или общая), иначе 1
        let rank = if arch == Some(own.as_str()) { 0u8 } else { 1u8 };
        scored.push(((order, rank), item));
    }
    if scored.is_empty() {
        return None;
    }
    scored.sort_by(|a, b| a.0.cmp(&b.0)); // устойчиво, как Python
    Some(scored[0].1.clone())
}

/// Python: `manager_file_kind` — назначение скачанного файла по расширению —
/// то же, что у ассета релиза.
pub(crate) fn file_kind(path: &str) -> Option<&'static str> {
    let p = path.to_lowercase();
    if p.ends_with(".tar.gz") || p.ends_with(".tgz") || p.ends_with(".zip") {
        Some("kit")
    } else if p.ends_with(".appimage") {
        Some("appimage")
    } else if p.ends_with(".sh") || p.ends_with(".exe") {
        Some("installer")
    } else {
        None
    }
}

/// Python: `_safe_release_name` — имя файла из релиза без путей (в имени не
/// должно быть ни «/../», ни «C:»).
fn safe_release_name(name: &str) -> String {
    let n = Path::new(name)
        .file_name()
        .map(|s| s.to_string_lossy().trim().to_string())
        .unwrap_or_default();
    if n.is_empty() || n == "." || n == ".." {
        "basalt-manager-update".to_string()
    } else {
        n
    }
}

// -------------------------------------------------------------  версии панели

/// Python: `_mver_tuple` — порядковый кортеж версии ПАНЕЛИ: «1.0» ->
/// (1,0,0,0,1,0), «v1.2.3» -> (1,2,3,0,1,0), «1.10-rc1» -> (1,10,0,0,0,1).
/// None — если в теге нет чисел.
///
/// Отдельная функция, а не разбор тегов движка: тот требует три числа и
/// суффикс форка и на тегах панели («1.0», «1.1») вернул бы None, из-за чего
/// сравнение «1.1 новее 1.0» молча давало бы «нет обновлений». Пре-релизы
/// (rc/beta/alpha/dev/pre) старше выпуска того же номера.
///
/// Регулярка Python: `(\d+)(?:\.(\d+))?(?:\.(\d+))?(?:\.(\d+))?
/// (?:[-.]?(rc|beta|alpha|dev|pre)[.-]?(\d*))?` с re.IGNORECASE и re.match —
/// разбирается вручную (без regex-крейта): обязательные числа, до трёх
/// «.число», затем необязательный пре-релиз.
fn mver_tuple(tag: &str) -> Option<[u64; 6]> {
    // Python: lstrip("vV") — снимает ВСЕ начальные v/V
    let t = tag.trim_start_matches(['v', 'V']);
    let b = t.as_bytes();
    let mut i = 0usize;
    let mut nums = [0u64; 4];
    // группа 1: \d+ — обязательна
    let s0 = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i == s0 {
        return None;
    }
    nums[0] = parse_u64(&t[s0..i]);
    // группы 2-4: (?:\.(\d+))? — каждая требует и точку, и цифры; если не
    // сложилась, все последующие тоже не сложатся (та же позиция)
    for n in 1..4 {
        if i >= b.len() || b[i] != b'.' {
            break;
        }
        let s = i + 1;
        let mut j = s;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j == s {
            break;
        }
        nums[n] = parse_u64(&t[s..j]);
        i = j;
    }
    // необязательный пре-релиз: [-.]?(rc|beta|alpha|dev|pre)[.-]?(\d*)
    let mut stable = 1u64;
    let mut rc_num = 0u64;
    let mut j = i;
    if j < b.len() && (b[j] == b'-' || b[j] == b'.') {
        j += 1;
    }
    let found = ["rc", "beta", "alpha", "dev", "pre"]
        .iter()
        .find_map(|k| {
            let kb = k.as_bytes();
            if b.len() < j + kb.len() {
                return None;
            }
            let sl = std::str::from_utf8(&b[j..j + kb.len()]).unwrap_or("");
            if sl.eq_ignore_ascii_case(k) {
                Some(j + kb.len())
            } else {
                None
            }
        });
    if let Some(mut k) = found {
        stable = 0; // выпуск старше пре-релиза
        if k < b.len() && (b[k] == b'-' || b[k] == b'.') {
            k += 1;
        }
        let s = k;
        while k < b.len() && b[k].is_ascii_digit() {
            k += 1;
        }
        if k > s {
            rc_num = parse_u64(&t[s..k]);
        }
    }
    Some([nums[0], nums[1], nums[2], nums[3], stable, rc_num])
}

fn parse_u64(s: &str) -> u64 {
    s.parse().unwrap_or(0)
}

/// Ключ сортировки релизов: `_mver_tuple(tag) or (0,)`.
fn mver_key(r: &Value) -> Vec<u64> {
    mver_tuple(r.get("tag_name").and_then(|v| v.as_str()).unwrap_or(""))
        .map(|t| t.to_vec())
        .unwrap_or_else(|| vec![0])
}

/// Python: `_pick_release` — свежий релиз панели: черновики мимо;
/// pre-release считается, только если стабильных ещё нет (первый релиз часто
/// публикуется именно так).
fn pick_release(rels: &[Value]) -> Option<&Value> {
    let ok: Vec<&Value> = rels
        .iter()
        .filter(|r| {
            r.get("tag_name")
                .and_then(|v| v.as_str())
                .map(|s| !s.is_empty())
                .unwrap_or(false)
                && !r.get("draft").and_then(|v| v.as_bool())
                    .unwrap_or(false)
        })
        .collect();
    let stable: Vec<&Value> = ok
        .iter()
        .filter(|r| {
            !r.get("prerelease")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
        })
        .copied()
        .collect();
    let pool: &[&Value] = if stable.is_empty() { ok.as_slice() } else { &stable };
    if pool.is_empty() {
        return None;
    }
    let mut sorted: Vec<&Value> = pool.to_vec();
    sorted.sort_by(|a, b| mver_key(b).cmp(&mver_key(a))); // reverse=True, устойчиво
    sorted.first().copied()
}

// -------------------------------------------------------------  проверка

/// Python: `manager_update_check` — последний релиз панели и есть ли он новее
/// MANAGER_VERSION. Видеокарта здесь ни при чём: панель одна для всех форков.
/// Ошибку не гасим: карточка обязана показать причину. Проверка всегда идёт в
/// сеть (кэша нет): её запускают только галочка при старте или кнопка «Проверить».
pub fn check(app: &Arc<state::App>, _force: bool) -> Value {
    let p = current_paths();
    let now = now_f();
    let mut info = paths::read_json(&p.manager_update);
    {
        {
            let mut m = mupd_lock(app);
            m.checking = true;
        }
        let rels =
            match gh_json_manager(&update::releases_api(state::MANAGER_REPO, "?per_page=30")) {
                Ok(r) => r,
                Err(e) => {
                    let mut m = mupd_lock(app);
                    m.checking = false;
                    m.error = Some(e);
                    return info;
                }
            };
        let rel = rels.as_array().and_then(|a| pick_release(a));
        {
            let mut m = mupd_lock(app);
            m.checking = false;
        }
        let Some(rel) = rel else {
            let mut m = mupd_lock(app);
            m.error = Some(format!("В {} пока нет релизов", state::MANAGER_REPO));
            return info;
        };
        info = json!({
            "ts": now,
            "tag": rel.get("tag_name").and_then(|v| v.as_str()).unwrap_or(""),
            "prerelease": rel.get("prerelease").and_then(|v| v.as_bool()).unwrap_or(false),
            "asset": rel
                .get("assets")
                .and_then(|v| v.as_array())
                .and_then(|a| pick_asset(a)),
            "notes": rel
                .get("body")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .chars()
                .take(600)
                .collect::<String>(),
        });
        let _ = paths::write_json(&p.manager_update, &info);
    }
    let tag = info.get("tag").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let asset = info.get("asset").cloned().filter(|v| !v.is_null());
    let applied = paths::read_json(&p.manager_applied);
    let mode = manager_run_mode().to_string();
    let arch = manager_arch();
    let ts = info.get("ts").and_then(|v| v.as_f64()).unwrap_or(now);
    {
        let mut m = mupd_lock(app);
        m.latest = if tag.is_empty() { None } else { Some(tag.clone()) };
        m.prerelease = info
            .get("prerelease")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        m.asset = asset;
        m.notes = info.get("notes").and_then(|v| v.as_str()).map(|s| s.to_string());
        m.mode = Some(mode.clone());
        m.checked = ts;
        // Python: applied=str(applied.get("tag")) if applied else None
        m.applied = if applied
            .as_object()
            .map(|o| !o.is_empty())
            .unwrap_or(false)
        {
            Some(
                applied
                    .get("tag")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "None".to_string()),
            )
        } else {
            None
        };
        m.error = if m.asset.is_some() {
            None
        } else {
            Some(format!(
                "В релизе {tag} нет файла для этой системы ({mode}, {arch})"
            ))
        };
    }
    info
}

/// Python: `manager_update_available` — есть ли версия панели новее
/// MANAGER_VERSION (и есть ли что качать). После «Установить сейчас» до
/// перезапуска не напоминаем: копия на диске уже новая, а в памяти этого
/// процесса — старая.
pub fn available(app: &state::App) -> bool {
    let (latest, has_asset, applied) = {
        let m = mupd_lock(app);
        (m.latest.clone(), m.asset.is_some(), m.applied.clone())
    };
    let Some(latest) = latest else {
        return false;
    };
    if !has_asset {
        return false;
    }
    if let Some(applied) = applied {
        if let (Some(a), Some(l)) = (mver_tuple(&applied), mver_tuple(&latest)) {
            if a == l {
                return false;
            }
        }
    }
    match (mver_tuple(&latest), mver_tuple(state::MANAGER_VERSION)) {
        (Some(lt), Some(cur)) => lt > cur,
        _ => false,
    }
}

/// Галочка «проверять обновления панели при запуске» (settings.json, ключ
/// manager_update_check). По умолчанию выключена: авто-действия включаются
/// явно (Python по умолчанию включал — у Basalt иначе).
pub(crate) fn auto_check(st: &Value) -> bool {
    st.get("manager_update_check")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// Python: `manager_update_state` — снимок для /api/state: по нему карточка
/// рисует пилюлю, кнопки, полосу закачки и подсказку.
pub fn update_state(app: &state::App, st: &Value) -> Value {
    let (mut out, file) = {
        let m = mupd_lock(app);
        (
            json!({
                "active": m.active,
                "checking": m.checking,
                "phase": m.phase,
                "got": m.got,
                "total": m.total,
                "error": m.error,
                "done": m.done,
                "message": m.message,
                "latest": m.latest,
                "prerelease": m.prerelease,
                "asset": m.asset,
                "file": m.file,
                "notes": m.notes,
                "checked": m.checked,
                "mode": m.mode,
                "applied": m.applied,
                "notify": m.notify,
            }),
            m.file.clone(),
        )
    };
    let kind = file.as_deref().and_then(file_kind);
    // Python: mode = m["mode"] or manager_run_mode() — до первой проверки
    // режим тот же
    let mode = out
        .get("mode")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| manager_run_mode().to_string());
    let (note, note_path) = match &file {
        Some(f) => run_hint(Path::new(f)),
        None => mode_hint(&mode),
    };
    let can_apply = file.is_some() && mode == "installed" && kind == Some("kit");
    // порядок ключей как у Python: ключи MUPD, потом добавления update()
    // («mode» остаётся на своей позиции)
    out["repo"] = json!(state::MANAGER_REPO);
    out["version"] = json!(state::MANAGER_VERSION);
    out["mode"] = json!(mode);
    out["available"] = json!(available(app));
    out["auto_check"] = json!(auto_check(st));
    out["file_kind"] = match kind {
        Some(k) => json!(k),
        None => json!(null),
    };
    out["can_apply"] = json!(can_apply);
    // подсказка уезжает шаблоном + путём: фразу переводит словарь, путь
    // остаётся путём (см. msg::MODE_…)
    out["note"] = json!(note);
    out["note_args"] = json!({"path": note_path});
    out
}

// -------------------------------------------------------------  закачка

/// Python: `start_manager_update` — качает файл релиза панели в
/// manager-updates. Старый скачанный файл удаляется: история версий панели
/// не ведётся (без архива версий и без отката), хранится ровно один свежий
/// файл.
pub fn start_update(app: &Arc<state::App>) -> (bool, String) {
    let (mut asset, mut err) = {
        let m = mupd_lock(app);
        if m.active {
            return (false, "Скачивание уже идёт".to_string());
        }
        (m.asset.clone(), m.error.clone())
    };
    if asset.is_none() {
        // нет ассета — проверка с сетью, потом читаем снова
        check(app, false);
        let m = mupd_lock(app);
        asset = m.asset.clone();
        err = m.error.clone();
    }
    let url = asset
        .as_ref()
        .and_then(|a| a.get("url"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let Some(url) = url else {
        return (
            false,
            err.unwrap_or_else(|| "В релизе нет файла для этой системы".to_string()),
        );
    };
    let name = asset
        .as_ref()
        .and_then(|a| a.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let size = asset
        .as_ref()
        .and_then(|a| a.get("size"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    {
        let mut m = mupd_lock(app);
        m.active = true;
        m.phase = Some("download".to_string());
        m.got = 0;
        m.total = size;
        m.error = None;
        m.done = false;
        m.message = None;
        m.file = None;
    }
    let app2 = Arc::clone(app);
    let name_msg = name.clone();
    let _ = std::thread::Builder::new()
        .name("manager-update".to_string())
        .spawn(move || worker(&app2, &url, &name));
    (true, format!("Скачиваю {name_msg}"))
}

/// Python: `manager_update_worker` — фоновая закачка: сначала в .part, потом
/// переименование (файл либо целый, либо нет), AppImage сразу получает +x —
/// его запускают напрямую. Папка чистится перед закачкой: предыдущая
/// скачанная версия панели не хранится.
fn worker(app: &Arc<state::App>, url: &str, name: &str) {
    let p = current_paths();
    let dir = p.manager_update_dir.clone();
    let dn = safe_release_name(name);
    let part = dir.join(format!("{dn}.part"));
    let dest = dir.join(&dn);
    let res: Result<(), String> = (|| {
        fs::create_dir_all(&dir).map_err(|e| format!("{e}"))?;
        if let Ok(rd) = fs::read_dir(&dir) {
            for e in rd.flatten() {
                if e.path().is_file() {
                    let _ = fs::remove_file(e.path());
                }
            }
        }
        payload::http_download(url, &part, &|got| {
            let mut m = mupd_lock(app);
            m.got = got;
        })?;
        fs::rename(&part, &dest).map_err(|e| format!("{e}"))?;
        // AppImage и .sh-установщик запускают напрямую (Python: not IS_WIN);
        // на Windows .exe исполняемый по умолчанию — chmod не нужен
        #[cfg(unix)]
        if matches!(file_kind(&dn), Some("appimage") | Some("installer")) {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&dest, fs::Permissions::from_mode(0o755));
        }
        Ok(())
    })();
    match res {
        Ok(()) => {
            let size = fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
            let mut m = mupd_lock(app);
            m.active = false;
            m.phase = None;
            m.done = true;
            m.file = Some(dest.to_string_lossy().to_string());
            m.message = Some(format!("{dn} скачан ({} КБ)", size / 1024));
        }
        Err(e) => {
            let _ = fs::remove_file(&part);
            let mut m = mupd_lock(app);
            m.active = false;
            m.error = Some(format!("Скачивание не удалось: {e}"));
            m.phase = None;
        }
    }
}

// -------------------------------------------------------------  применение

/// Заменяет установленную копию панели (~/.local/lib/basalt-manager) на
/// бинарь basalt-manager-panel из скачанного комплекта.
///
/// Работает только в режиме «installed»: AppImage занят смонтированным
/// процессом, а папка проекта принадлежит git — там обновление руками
/// (сообщение ниже объясняет как). Замена атомарная: файл из архива проходит
/// проверку (ELF-магия Linux-бинаря и минимальный размер), пишется в .new
/// рядом и только потом переименование. Полузаписанного состояния не
/// бывает, поэтому откат не нужен.
pub fn apply(app: &state::App) -> (bool, String) {
    let mode = manager_run_mode();
    if mode != "installed" {
        return (
            false,
            format!(
                "Обновление панели в этом режиме вручную: {}",
                hint_text(mode_hint(mode))
            ),
        );
    }
    let (file, tag) = {
        let m = mupd_lock(app);
        if m.active {
            return (false, "Скачивание ещё идёт — дождитесь конца".to_string());
        }
        (m.file.clone(), m.latest.clone())
    };
    let Some(f) = file else {
        return (false, "Сначала скачайте релиз (кнопка «Скачать»)".to_string());
    };
    let src = Path::new(&f);
    if !src.is_file() {
        return (false, "Сначала скачайте релиз (кнопка «Скачать»)".to_string());
    }
    let kind = file_kind(&f);
    if kind != Some("kit") {
        // в релизе может лежать .sh-установщик (или AppImage) — заменить себя
        // им можно, но не нам: установщик меняет систему и задаёт вопросы
        let what = if kind == Some("installer") {
            "установщик"
        } else {
            "переносимый файл"
        };
        return (
            false,
            format!(
                "Скачан {what}, а не архив комплекта. {}",
                hint_text(run_hint(src))
            ),
        );
    }
    let target = paths::home()
        .join(".local")
        .join("lib")
        .join("basalt-manager")
        .join("basalt-manager-panel");
    if !target.is_file() {
        return (false, format!("Установленная копия не найдена: {}", target.display()));
    }
    let data = match read_kit_member(src, "basalt-manager-panel") {
        Ok(Some(d)) => d,
        Ok(None) => {
            let nm = src
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            return (false, format!("В архиве {nm} нет basalt-manager-panel"));
        }
        Err(e) => return (false, format!("Архив не читается: {e}")),
    };
    // целостность архива гарантирует сам tar.gz; отсюда — быстрая проверка,
    // что член архива действительно Linux-бинарь, а не мусор
    if data.len() < KIT_BIN_MIN || !data.starts_with(b"\x7fELF") {
        return (
            false,
            "Файл в архиве не похож на бинарь менеджера — обновление отменено".to_string(),
        );
    }
    let p = current_paths();
    let tmp = target.with_file_name(format!(
        "{}.new",
        target
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default()
    ));
    if let Err(e) = fs::write(&tmp, &data).and_then(|_| fs::rename(&tmp, &target)) {
        let _ = fs::remove_file(&tmp);
        return (false, format!("Не удалось заменить копию: {e}"));
    }
    let applied_tag = tag.unwrap_or_else(|| state::MANAGER_VERSION.to_string());
    let message = format!(
        "Копия обновлена до {applied_tag}: {}. Перезапустите менеджер — пока он не перезапущен, работает старая версия.",
        target.display()
    );
    let _ = paths::write_json(
        &p.manager_applied,
        &json!({"tag": applied_tag, "ts": now_f()}),
    );
    {
        let mut m = mupd_lock(app);
        m.applied = Some(applied_tag);
    }
    (true, message)
}

/// Python: `_kit_member` + extractfile — член архива комплекта с таким
/// именем (вложенность папки комплекта не важна). Архив строго tar.gz
/// («r:gz»): без gzip-магии Python поднял бы TarError.
fn read_kit_member(src: &Path, basename: &str) -> Result<Option<Vec<u8>>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let file = fs::File::open(src).map_err(|e| format!("{e}"))?;
    let mut f = std::io::BufReader::new(file);
    let mut magic = [0u8; 2];
    let n = f.read(&mut magic).map_err(|e| format!("{e}"))?;
    if n != 2 || magic != [0x1f, 0x8b] {
        return Err("not a gzip file".to_string());
    }
    f.seek(SeekFrom::Start(0)).map_err(|e| format!("{e}"))?;
    let dec = flate2::read::GzDecoder::new(f);
    let mut ar = tar::Archive::new(dec);
    for entry in ar.entries().map_err(|e| format!("{e}"))? {
        let mut entry = entry.map_err(|e| format!("{e}"))?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let hit = entry
            .path()
            .map(|p| p.file_name().map(|f| f.to_string_lossy() == basename).unwrap_or(false))
            .unwrap_or(false);
        if hit {
            let mut data = Vec::new();
            entry.read_to_end(&mut data).map_err(|e| format!("{e}"))?;
            return Ok(Some(data));
        }
    }
    Ok(None)
}

/// Подсказка одним текстом: журнал и сообщения об ошибках не переводятся,
/// им нужен готовый путь внутри фразы.
fn hint_text(hint: (&'static str, String)) -> String {
    msg::fill(hint.0, &json!({"path": hint.1}))
}

/// Python: `manager_run_hint` — как запускать скачанный установщик (.sh /
/// Setup.exe) или AppImage. Права на запуск менеджер выставляет сам, но
/// ЗАПУСКАТЬ установщик сам не начинает: команда даётся готовой к вставке.
/// Возвращает шаблон из `msg` и путь для него: страницу переводит словарь,
/// поэтому путь уезжает отдельно от фразы.
pub(crate) fn run_hint(path: &Path) -> (&'static str, String) {
    let kind = file_kind(&path.to_string_lossy());
    let p = path.display().to_string();
    match kind {
        Some("installer") => {
            // Python: на Windows установщик запускают двойным щелчком (прав
            // на запуск там нет — UAC спросит сам установщик)
            #[cfg(windows)]
            {
                (msg::NOTE_INSTALLER_WINDOWS, p)
            }
            #[cfg(unix)]
            {
                (msg::NOTE_INSTALLER_UNIX, p)
            }
        }
        Some("appimage") => (msg::NOTE_APPIMAGE, p),
        _ => (msg::NOTE_ARCHIVE, p),
    }
}

/// Python: `manager_mode_hint` — что делать со скачанным файлом в этом
/// режиме запуска. Подсказка под карточкой: шаблон + путь, который в нём
/// подставляется.
pub(crate) fn mode_hint(mode: &str) -> (&'static str, String) {
    match mode {
        "windows" => (msg::MODE_WINDOWS, String::new()),
        "appimage" => (
            msg::MODE_APPIMAGE,
            paths::state_dir().join("manager-updates").display().to_string(),
        ),
        "installed" => (
            msg::MODE_INSTALLED,
            paths::home()
                .join(".local")
                .join("lib")
                .join("basalt-manager")
                .join("basalt-manager-panel")
                .display()
                .to_string(),
        ),
        _ => {
            let exe = std::env::current_exe()
                .unwrap_or_else(|_| paths::project_root().join("basalt-manager-panel"));
            (msg::MODE_SOURCE, exe.display().to_string())
        }
    }
}

// -------------------------------------------------------------  маршруты и старт

/// Ответ /api/manager-update-check — по форме как /api/update-check, чтобы
/// карточки в настройках читались одинаково.
pub fn check_route(app: &Arc<state::App>, force: bool) -> Value {
    check(app, force);
    let p = current_paths();
    let m = update_state(app, &settings::load(&p.settings));
    if let Some(err) = m.get("error").and_then(|v| v.as_str()) {
        return json!({"ok": false, "message": err, "update": m});
    }
    let message = match m.get("latest").and_then(|v| v.as_str()) {
        Some(latest) => format!(
            "Установлена версия {}, последний релиз {latest}",
            state::MANAGER_VERSION
        ),
        None => "Релизов нет".to_string(),
    };
    json!({"ok": true, "message": message, "update": m})
}

/// Python: `_startup_manager_update_check` — фоновая проверка при запуске
/// (своя галочка, свой поток: обновление движка и обновление
/// менеджера не должны ждать друг друга). Оповещение — словарь, а не фраза:
/// страницу переводят семь языков, текст собирает JS.
pub fn startup_check(app: &Arc<state::App>) {
    check(app, false);
    if available(app) {
        let latest = {
            let m = mupd_lock(app);
            m.latest.clone()
        };
        let mut m = mupd_lock(app);
        m.notify = Some(json!({"kind": "update", "latest": latest}));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn версия_панели_как_у_python() {
        // векторы из докстроки Python + пограничные
        assert_eq!(mver_tuple("1.0"), Some([1, 0, 0, 0, 1, 0]));
        assert_eq!(mver_tuple("v1.2.3"), Some([1, 2, 3, 0, 1, 0]));
        assert_eq!(mver_tuple("1.10-rc1"), Some([1, 10, 0, 0, 0, 1]));
        assert_eq!(mver_tuple("1.0rc2"), Some([1, 0, 0, 0, 0, 2]));
        assert_eq!(mver_tuple("2.0.1.2-beta.3"), Some([2, 0, 1, 2, 0, 3]));
        assert_eq!(mver_tuple("1.0.5.5.5"), Some([1, 0, 5, 5, 1, 0]));
        assert_eq!(mver_tuple("VV2.0"), Some([2, 0, 0, 0, 1, 0])); // lstrip("vV")
        assert_eq!(mver_tuple("1.0-DEV"), Some([1, 0, 0, 0, 0, 0])); // IGNORECASE
        assert_eq!(mver_tuple("abc"), None);
        assert_eq!(mver_tuple(""), None);
        assert_eq!(mver_tuple("v"), None);
        // сравнения: выпуск старше пре-релиза того же номера
        assert!(mver_tuple("1.0").unwrap() > mver_tuple("1.0-rc1").unwrap());
        assert!(mver_tuple("1.1").unwrap() > mver_tuple("1.0").unwrap());
        assert!(mver_tuple("1.0.1").unwrap() > mver_tuple("1.0").unwrap());
    }

    #[test]
    fn выбор_ассета_по_архитектуре() {
        let own = manager_arch();
        let other = if own == "x86_64" { "aarch64" } else { "x86_64" };
        #[cfg(not(windows))]
        {
            let assets = json!([
                {"name": format!("Basalt-manager-v1.0-{other}.tar.gz"),
                 "browser_download_url": "http://x/other.tar.gz", "size": 10},
                {"name": format!("Basalt-manager-v1.0-{own}.tar.gz"),
                 "browser_download_url": "http://x/own.tar.gz", "size": 20},
                {"name": "Basalt-manager-v1.0.tar.gz",
                 "browser_download_url": "http://x/generic.tar.gz", "size": 30},
                {"name": "basalt-install.sh",
                 "browser_download_url": "http://x/install.sh", "size": 40},
            ]);
            let arr = assets.as_array().unwrap();
            // чужой отброшен, свой важнее общего, комплект важнее установщика
            let picked = pick_asset(arr).unwrap();
            assert_eq!(picked["name"], format!("Basalt-manager-v1.0-{own}.tar.gz"));
            assert_eq!(picked["kind"], "kit");
            assert_eq!(picked["size"], 20);
            // «-linux.tar.gz» конкретнее «.tar.gz»: файл с таким окончанием
            // побеждает общий (порядок из manager_asset_kinds)
            let assets2 = json!([
                {"name": "Basalt-manager-v1.0.tar.gz",
                 "browser_download_url": "http://x/plain.tar.gz", "size": 1},
                {"name": "Basalt-manager-v1.0-linux.tar.gz",
                 "browser_download_url": "http://x/linux.tar.gz", "size": 2},
            ]);
            let picked2 = pick_asset(assets2.as_array().unwrap()).unwrap();
            assert_eq!(picked2["name"], "Basalt-manager-v1.0-linux.tar.gz");
            // только чужая архитектура — ничего не годится
            let none = pick_asset(&json!([
                {"name": format!("Basalt-manager-v1.0-{other}.tar.gz"),
                 "browser_download_url": "http://x/other.tar.gz", "size": 1}
            ]).as_array().unwrap());
            assert!(none.is_none());
            // только установщик — берётся как installer
            let inst = pick_asset(&json!([
                {"name": "basalt-install.sh",
                 "browser_download_url": "http://x/i.sh", "size": 7}
            ]).as_array().unwrap()).unwrap();
            assert_eq!(inst["kind"], "installer");
        }
        #[cfg(windows)]
        {
            let assets = json!([
                {"name": format!("Basalt-manager-v1.0-{other}-setup.exe"),
                 "browser_download_url": "http://x/other.exe", "size": 10},
                {"name": format!("Basalt-manager-v1.0-{own}-setup.exe"),
                 "browser_download_url": "http://x/own.exe", "size": 20},
                {"name": "Basalt-manager-v1.0-setup.exe",
                 "browser_download_url": "http://x/generic.exe", "size": 30},
            ]);
            let picked = pick_asset(assets.as_array().unwrap()).unwrap();
            assert_eq!(picked["name"], format!("Basalt-manager-v1.0-{own}-setup.exe"));
            assert_eq!(picked["kind"], "installer");
            assert_eq!(picked["size"], 20);
            // -windows.zip конкретнее общего .zip
            let zips = json!([
                {"name": "Basalt-manager-v1.0.zip",
                 "browser_download_url": "http://x/plain.zip", "size": 1},
                {"name": format!("Basalt-manager-v1.0-{own}-windows.zip"),
                 "browser_download_url": "http://x/win.zip", "size": 2},
            ]);
            let picked_zip = pick_asset(zips.as_array().unwrap()).unwrap();
            assert_eq!(picked_zip["name"], format!("Basalt-manager-v1.0-{own}-windows.zip"));
            assert_eq!(picked_zip["kind"], "kit");
            // только чужая архитектура — ничего не годится
            let none = pick_asset(&json!([
                {"name": format!("Basalt-manager-v1.0-{other}-setup.exe"),
                 "browser_download_url": "http://x/other.exe", "size": 1}
            ]).as_array().unwrap());
            assert!(none.is_none());
        }
    }

    #[test]
    fn имя_файла_и_назначение() {
        assert_eq!(safe_release_name("a/b/c.tar.gz"), "c.tar.gz");
        assert_eq!(safe_release_name("../x"), "x");
        assert_eq!(safe_release_name(""), "basalt-manager-update");
        assert_eq!(safe_release_name(".."), "basalt-manager-update");
        assert_eq!(safe_release_name("   "), "basalt-manager-update");
        assert_eq!(file_kind("KIT.TAR.GZ"), Some("kit"));
        assert_eq!(file_kind("a/b.TGZ"), Some("kit"));
        assert_eq!(file_kind("x.appimage"), Some("appimage"));
        assert_eq!(file_kind("Setup.EXE"), Some("installer"));
        assert_eq!(file_kind("файл.txt"), None);
        assert_eq!(file_kind(""), None);
    }

    #[test]
    fn архив_комплекта_и_отбор_релиза() {
        let dir = std::env::temp_dir().join("basalt-manager-test-kit");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // tar.gz с вложенной папкой комплекта
        let kit = dir.join("kit.tar.gz");
        {
            let file = fs::File::create(&kit).unwrap();
            let mut enc = flate2::write::GzEncoder::new(file, flate2::Compression::default());
            {
                let mut ar = tar::Builder::new(&mut enc);
                let data = b"\x7fELF\x02\x01\x01\x00kit-filler".to_vec();
                let mut h = tar::Header::new_gnu();
                h.set_path("kit-1.0/basalt-manager-panel").unwrap();
                h.set_size(data.len() as u64);
                h.set_mode(0o755);
                h.set_cksum();
                ar.append(&mut h, &data[..]).unwrap();
                ar.finish().unwrap();
            }
            enc.finish().unwrap();
        }
        let got = read_kit_member(&kit, "basalt-manager-panel").unwrap();
        assert_eq!(got.as_deref(), Some(&b"\x7fELF\x02\x01\x01\x00kit-filler"[..]));
        // не gzip — как у Python «r:gz»
        let plain = dir.join("plain.txt");
        fs::write(&plain, "не архив".as_bytes()).unwrap();
        assert_eq!(read_kit_member(&plain, "x").unwrap_err(), "not a gzip file");
        // нет такого члена
        assert!(read_kit_member(&kit, "other").unwrap().is_none());
        let _ = fs::remove_dir_all(&dir);

        // отбор релиза: черновики мимо, пре-релиз только если стабильных нет
        let rels = json!([
            {"tag_name": "1.0", "draft": true},
            {"tag_name": "0.9"},
            {"tag_name": "1.1-rc1", "prerelease": true},
        ]);
        let got = pick_release(rels.as_array().unwrap()).unwrap();
        assert_eq!(got["tag_name"], "0.9");
        let rels2 = json!([
            {"tag_name": "1.1-rc1", "prerelease": true},
            {"tag_name": "", "draft": false},
        ]);
        let got2 = pick_release(rels2.as_array().unwrap()).unwrap();
        assert_eq!(got2["tag_name"], "1.1-rc1");
        assert!(pick_release(&json!([]).as_array().unwrap()).is_none());
    }

    #[test]
    fn подсказки_режимов() {
        let h = hint_text(mode_hint("installed"));
        assert!(h.contains("Установленная копия"), "{h}");
        assert!(h.contains("basalt-manager-panel"), "{h}");
        let h = hint_text(mode_hint("appimage"));
        assert!(h.contains("AppImage"), "{h}");
        assert!(h.contains("manager-updates"), "{h}");
        let h = hint_text(mode_hint("source"));
        assert!(h.starts_with("Запуск из папки проекта:"), "{h}");
        assert!(h.contains("обновите бинарь"), "{h}");
        // Windows (партия W5): подсказка дословно как у Python
        let h = hint_text(mode_hint("windows"));
        assert_eq!(
            h,
            "Windows: запустите скачанный установщик (Setup.exe) — он обновит \
             копию в системе. Модели, движок и настройки не затрагиваются."
        );
        let h = hint_text(run_hint(Path::new("/tmp/x/installer.sh")));
        if cfg!(windows) {
            // Windows: установщик запускают двойным щелчком (UAC спросит сам)
            assert!(h.starts_with("Запустите установщик двойным щелчком:"), "{h}");
        } else {
            assert!(h.starts_with("Запустите установщик в терминале:"), "{h}");
        }
        let h = hint_text(run_hint(Path::new("/tmp/x/b.appimage")));
        assert!(h.starts_with("Запустите файл:"), "{h}");
        let h = hint_text(run_hint(Path::new("/tmp/x/kit.tar.gz")));
        assert!(h.starts_with("Распакуйте архив:"), "{h}");
    }

    #[test]
    fn таблица_ассетов_окончания() {
        // Windows-таблица (Python: manager_asset_kinds IS_WIN): «-setup.exe»
        // важнее «-windows.zip», конкретное важнее общего
        assert_eq!(
            asset_kinds_for(true),
            vec![
                ("-setup.exe", "installer"),
                ("-windows.zip", "kit"),
                (".exe", "installer"),
                (".zip", "kit"),
            ]
        );
        // unix-таблица (режим source: APPIMAGE в тестах не выставлен)
        assert_eq!(
            asset_kinds_for(false),
            vec![
                ("-linux.tar.gz", "kit"),
                (".tar.gz", "kit"),
                (".tgz", "kit"),
                ("-linux.sh", "installer"),
                (".sh", "installer"),
            ]
        );
    }
}
