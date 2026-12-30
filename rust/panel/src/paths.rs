//! Пути. Порядок выбора state-каталога и привязки папки движка совпадают с
//! Python (`_state_dir()` и `apply_paths()`), включая имена файлов: иначе
//! две панели (Python и Rust) не смогли бы читать одно состояние.
//!
//! Здесь же — сохранение путей (`save_paths`, раздел 4 Python) и перенос
//! моделей в другую папку (раздел 4b Python): они живут рядом, потому что
//! Python держит их в одном месте, и переключение папки моделей всегда
//! проходит через `save_paths`.
use crate::{config, dl, fmt, hw, settings, state};
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Замок тестов, которые подменяют переменные окружения (HOME/USERPROFILE/
/// BASALT_MANAGER_STATE_DIR): параллельные тесты читают их через `home()` и
/// `state_dir()`, поэтому такие тесты не должны идти одновременно.
#[cfg(test)]
pub(crate) static TEST_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn home() -> PathBuf {
    #[cfg(windows)]
    {
        // Python: Path.home() = expanduser("~") — на Windows это USERPROFILE
        // (или HOMEDRIVE+HOMEPATH); unix-переменная HOME там игнорируется
        if let Ok(v) = env::var("USERPROFILE") {
            if !v.is_empty() {
                return PathBuf::from(v);
            }
        }
        if let (Ok(d), Ok(p)) = (env::var("HOMEDRIVE"), env::var("HOMEPATH")) {
            if !d.is_empty() {
                return PathBuf::from(format!("{d}{p}"));
            }
        }
        return PathBuf::from(".");
    }
    #[cfg(unix)]
    {
        for key in ["HOME", "USERPROFILE"] {
            if let Ok(v) = env::var(key) {
                if !v.is_empty() {
                    return PathBuf::from(v);
                }
            }
        }
        PathBuf::from(".")
    }
}

/// Корневая папка Basalt на Windows. По умолчанию
/// `%LOCALAPPDATA%\Programs\Basalt`; внутри лежат `manager` (программа),
/// `engine` (движок), `models` (модели) и `state` (настройки, журнал).
///
/// Если exe лежит в папке `manager`, корнем считается её родитель: так
/// работает установщик (он даёт выбрать один корень для программы, движка и
/// моделей), и так же выглядят копии, поставленные версией 1.2 в
/// `%LOCALAPPDATA%\Basalt` — они продолжают находить своё состояние и свои
/// модели, несмотря на новый путь по умолчанию. Портативный exe, запущенный
/// откуда попало, остаётся на дефолте.
pub fn win_basalt_root() -> PathBuf {
    if let Some(dir) = exe_dir() {
        let in_manager = dir
            .file_name()
            .map(|name| name.eq_ignore_ascii_case("manager"))
            .unwrap_or(false);
        if in_manager {
            if let Some(parent) = dir.parent() {
                return parent.to_path_buf();
            }
        }
    }
    let local = env::var("LOCALAPPDATA")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| home().join("AppData").join("Local").display().to_string());
    PathBuf::from(local).join("Programs").join("Basalt")
}

/// Каталог с `server.log`, `settings.json` и служебными файлами
/// (Python: `_state_dir()`).
///
/// Приоритет: BASALT_MANAGER_STATE_DIR → маркер `.installed` рядом с
/// бинарём (установленная копия: состояние живёт в XDG и общее с версией
/// AppImage) → APPIMAGE → папка проекта (`.manager` рядом с бинарём, если
/// она пишется) → XDG.
pub fn state_dir() -> PathBuf {
    if let Ok(p) = env::var("BASALT_MANAGER_STATE_DIR") {
        if !p.is_empty() {
            return expanduser(p.trim());
        }
    }
    if cfg!(windows) {
        // Windows: состояние всегда в per-user AppData — независимо от того,
        // откуда запущен менеджер. Единая корневая папка Basalt: состояние
        // лежит в подпапке state (движок и модели — в своих подпапках engine и
        // models, см. Paths::new; программа — в каталоге установки).
        return win_basalt_root().join("state");
    }
    let root = project_root();
    // Маркер установленной копии — пишет --install рядом с бинарём
    if root.join(".installed").exists() {
        return xdg_state_dir();
    }
    if env::var("APPIMAGE").is_ok() {
        // монтирование RO; при --appimage-extract-and-run папка распаковки
        // ВРЕМЕННАЯ — состояние там потерялось бы
        return xdg_state_dir();
    }
    // Репозиторий/распакованный архив: состояние рядом с бинарём, если папка
    // пишется (запуск из разработки, переносимая копия)
    if is_writable(&root) {
        return root.join(".manager");
    }
    // Неизменяемые дистрибутивы (Bazzite и прочие): состояние должно жить в
    // home, а не рядом с бинарём
    xdg_state_dir()
}

/// Python: `_xdg_state_dir()` — $XDG_DATA_HOME/basalt-manager (default
/// ~/.local/share); если home недоступен — ROOT/.manager.
pub(crate) fn xdg_state_dir() -> PathBuf {
    if let Ok(base) = env::var("XDG_DATA_HOME") {
        let base = base.trim();
        if !base.is_empty() {
            return expanduser(base).join("basalt-manager");
        }
    }
    let h = home();
    if h.as_os_str() != "." && h != Path::new("/") {
        return h.join(".local").join("share").join("basalt-manager");
    }
    project_root().join(".manager")
}

/// Папка, где лежит менеджер. Для бинаря из репозитория: поднимаемся от
/// каталога бинаря вверх в поисках маркера `rust/panel/Cargo.toml` (корень
/// репозитория); не нашли — каталог самого бинаря (установленная копия,
/// AppImage, распакованный архив).
pub(crate) fn project_root() -> PathBuf {
    if let Some(dir) = exe_dir() {
        let mut cur = dir.as_path();
        for _ in 0..6 {
            if cur.join("rust").join("panel").join("Cargo.toml").exists() {
                return cur.to_path_buf();
            }
            match cur.parent() {
                Some(p) => cur = p,
                None => break,
            }
        }
    }
    exe_dir().unwrap_or_else(|| PathBuf::from("."))
}

/// os.access(path, W_OK) — пичется ли каталог (FFI, как statvfs в hw.rs).
fn is_writable(p: &Path) -> bool {
    const W_OK: i32 = 2;
    let Ok(c) = std::ffi::CString::new(p.as_os_str().to_string_lossy().as_bytes().to_vec()) else {
        return false;
    };
    unsafe { access(c.as_ptr(), W_OK) == 0 }
}

extern "C" {
    fn access(path: *const std::os::raw::c_char, mode: std::os::raw::c_int) -> std::os::raw::c_int;
}

pub(crate) fn exe_dir() -> Option<PathBuf> {
    env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from))
}

/// Все пути панели: state-каталог + текущая привязка движка и моделей.
/// Python перепривязывает их на каждый запрос (`apply_paths()`), поэтому и мы
/// перечитываем `settings.json` вместе со снимком, а не кэшируем навсегда.
#[derive(Clone)]
pub struct Paths {
    pub root: PathBuf,
    pub settings: PathBuf,
    pub log: PathBuf,
    pub pidfile: PathBuf,
    pub key: PathBuf,
    pub manager_state: PathBuf,
    pub model_info: PathBuf,
    pub installed: PathBuf,
    // далее — файлы, которые читают и пишут партии 3–4 (обновления движка и
    // панели, кэш списка релизов, applied-отметка); в партии 1 они не нужны
    pub update_check: PathBuf,
    /// временные файлы обновлений и закачек (Python: UPDATE_DIR = STATE_DIR/"update")
    pub update_dir: PathBuf,
    pub versions_dir: PathBuf,
    #[allow(dead_code)]
    pub versions_list: PathBuf,
    pub manager_update: PathBuf,
    pub manager_applied: PathBuf,
    /// каталог закачек обновления панели (Python: MANAGER_UPDATE_DIR)
    pub manager_update_dir: PathBuf,
    pub net_at_start: PathBuf,
    pub gpu_fork: PathBuf,
    // привязка движка (apply_paths)
    pub engine: PathBuf,
    #[cfg_attr(windows, allow(dead_code))] // Windows: лончер ищет run.bat/run.cmd, run.sh не используется
    pub run: PathBuf,
    pub bin: PathBuf,
    pub models: PathBuf,
    pub config: PathBuf,
}

pub(crate) fn expanduser(raw: &str) -> PathBuf {
    let p = raw.trim();
    if let Some(rest) = p.strip_prefix("~/") {
        home().join(rest)
    } else if p == "~" {
        home()
    } else {
        PathBuf::from(p)
    }
}

impl Paths {
    pub fn new(settings: &serde_json::Value) -> Paths {
        let root = state_dir();
        // Корень Basalt. На Windows — единая папка на всё (по умолчанию
        // %LOCALAPPDATA%\Programs\Basalt, но установщик может её перенести:
        // см. win_basalt_root); внутри лежат подпапки engine (движок),
        // models (модели) и state (состояние, см. state_dir); программа — в
        // каталоге установки. Модели — соседкой движка (не внутри), поэтому
        // снос движка их не задевает. На Linux пока как раньше — ~/Basalt.
        // Свои пути пользователь задаёт через engine_dir / models_dir в
        // настройках.
        let basalt_root = {
            if cfg!(windows) {
                win_basalt_root()
            } else {
                home().join("Basalt")
            }
        };
        let engine = {
            let e = settings.get("engine_dir").and_then(|v| v.as_str()).unwrap_or("");
            if !e.trim().is_empty() {
                expanduser(e)
            } else if cfg!(windows) {
                basalt_root.join("engine")
            } else {
                basalt_root.clone()
            }
        };
        let models = {
            let m = settings.get("models_dir").and_then(|v| v.as_str()).unwrap_or("");
            if !m.trim().is_empty() {
                expanduser(m)
            } else if cfg!(windows) {
                basalt_root.join("models")
            } else {
                engine.join("models")
            }
        };
        Paths {
            settings: root.join("settings.json"),
            log: root.join("server.log"),
            pidfile: root.join("server.pid"),
            key: root.join("api-key"),
            manager_state: root.join("manager.json"),
            model_info: root.join("model-info.json"),
            installed: root.join("installed-version.json"),
            update_check: root.join("update-check.json"),
            update_dir: root.join("update"),
            versions_dir: root.join("engine-versions"),
            versions_list: root.join("versions-list.json"),
            manager_update: root.join("manager-update.json"),
            manager_applied: root.join("manager-update-applied.json"),
            manager_update_dir: root.join("manager-updates"),
            net_at_start: root.join("net-at-start.json"),
            gpu_fork: root.join("gpu-fork.json"),
            run: engine.join("run.sh"),
            bin: engine.join("bin"),
            config: engine.join("basalt_config.json"),
            models,
            engine,
            root,
        }
    }

    pub fn ensure(&self) {
        let _ = std::fs::create_dir_all(&self.root);
    }
}

/// Читаем JSON, которого может не быть: молча отдаём пустой объект, как Python.
/// UTF-8 BOM в начале прощаем: его оставляют некоторые редакторы и PowerShell
/// (Set-Content), а serde_json на нём спотыкается — файл при этом валиден.
pub fn read_json(path: &Path) -> serde_json::Value {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
            serde_json::from_str(text).unwrap_or_else(|_| serde_json::json!({}))
        }
        Err(_) => serde_json::json!({}),
    }
}

/// Python: `write_json` — indent=2 и перевод строки на конце; каталог создаётся.
///
/// Запись атомарная: сначала временный файл в том же каталоге, затем rename на
/// место цели (Windows: rename заменяет цель). Прямой `fs::write` оставался
/// бы окном, в котором файловый наблюдатель (OpenCode и подобные) успевал
/// прочитать недописанный JSON: блок провайдера «пропадал», модель падала в
/// дефолтные лимиты (context 8192 → бюджет авто-компакции OpenCode ≈ 1024 →
/// «Compaction summary reached the output token limit»). Если цель занята
/// чужим открытым дескриптором и rename не прошёл — деградируем до прямой
/// записи (старое поведение), чтобы не терять запись.
pub(crate) fn write_json(path: &Path, data: &serde_json::Value) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(data)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let bytes = format!("{text}\n").into_bytes();
    // Уникальное имя temp: PID + атомарный счётчик. Только PID мало: два
    // параллельных писателя одного процесса (два POST → два sync) пишут в ОДИН
    // tmp, байты переплетаются — и rename опубликует битый JSON, ровно тот класс,
    // от которого защищает атомарность.
    static TMP_SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp_name = format!(
        ".{}.{}.{}.tmp",
        path.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id(),
        seq
    );
    let tmp = path.with_file_name(tmp_name);
    if std::fs::write(&tmp, &bytes).is_err() {
        // temp не записался (права/диск) — деградируем до прямой записи, как и на
        // провале rename: потеря записи хуже, чем неатомарность в крайнем случае.
        return std::fs::write(path, &bytes);
    }
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            std::fs::write(path, &bytes).map_err(|_| e)
        }
    }
}

/// Пути по текущим настройкам: запросы и воркеры живут дольше одного снимка
/// и перечитывают settings.json сами (Python делает `apply_paths()` на каждый
/// запрос). Общий для http/versions/update/dl/manager.
pub(crate) fn current_paths() -> Paths {
    let root = state_dir();
    let st = settings::load(&root.join("settings.json"));
    Paths::new(&st)
}

// -------------------------------------------------------------  сохранение путей

/// Python: `str(x)` для не-строковых значений тела запроса (страница шлёт
/// строки; числа — на случай прямого вызова API).
pub(crate) fn body_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Python: `str(Path(e).expanduser())` — pathlib нормализует путь: снимает
/// повторные разделители и «.»-компоненты, «..» сохраняет как есть.
fn norm(p: &Path) -> PathBuf {
    p.components().collect()
}

/// Python: `save_paths` — сохраняет engine_dir / models_dir и перепривязывает
/// пути. Пустой models_dir означает «модели внутри папки движка».
///
/// Перепривязка (apply_paths) в Rust происходит автоматически: пути
/// перечитываются из settings.json на каждый запрос.
pub(crate) fn save_paths(body: &Value) -> (bool, String) {
    let root = state_dir();
    let settings_file = root.join("settings.json");
    let mut st = settings::load(&settings_file);
    let Some(obj) = st.as_object_mut() else {
        // настройки — не объект (файл повреждён): Python бы упал на обновлении
        // словаря, мы честно отказываем
        return (false, "Не удалось прочитать настройки".to_string());
    };
    if let Some(engine) = body.get("engine_dir").filter(|v| !v.is_null()) {
        let e = body_str(engine).trim().to_string();
        if e.is_empty() {
            return (false, "Путь к папке движка не может быть пустым".to_string());
        }
        let p = norm(&expanduser(&e));
        if p.exists() && !p.is_dir() {
            return (false, format!("«{e}» — не папка"));
        }
        obj.insert("engine_dir".to_string(), json!(p.display().to_string()));
    }
    if let Some(models) = body.get("models_dir").filter(|v| !v.is_null()) {
        let m = body_str(models).trim().to_string();
        if !m.is_empty() {
            let mp = norm(&expanduser(&m));
            if mp.exists() && !mp.is_dir() {
                return (false, format!("«{m}» — не папка"));
            }
            obj.insert("models_dir".to_string(), json!(mp.display().to_string()));
        } else {
            obj.remove("models_dir");
        }
    }
    let _ = fs::create_dir_all(&root);
    // Python: json.dumps(..., indent=2) + "\n" — тот же write_json
    let _ = write_json(&settings_file, &st);
    (true, "Пути сохранены".to_string())
}

// -------------------------------------------------------------  перенос моделей (раздел 4b)

/// Python: глобальный MOVES + MOVES_LOCK — состояние копирования моделей
/// (карточка «Папка с моделями» в настройках).
#[derive(Default)]
pub struct MovesState {
    pub active: bool,
    pub dir: Option<String>,
    pub done_files: i64,
    pub total_files: i64,
    pub got: i64,
    pub total: i64,
    pub error: Option<String>,
    pub message: Option<String>,
}

pub(crate) fn moves_lock(app: &state::App) -> std::sync::MutexGuard<'_, MovesState> {
    app.moves.lock().unwrap_or_else(|e| e.into_inner())
}

/// Python: `start_move_models` — переключение папки моделей (с переносом
/// файлов, если они есть).
///
/// Сменить папку можно всегда. Если в текущей папке есть модели — запускается
/// их копирование в новую папку: remove_old=False — старая папка остаётся без
/// изменений (пользователь удалит её вручную после проверки); remove_old=True
/// — после успешного копирования и переключения скопированные файлы удаляются
/// из старой папки, а сама папка — только если не осталось других файлов. Если
/// моделей нет — переносить нечего, и это не препятствие.
pub(crate) fn start_move_models(app: &Arc<state::App>, new_dir: &str, remove_old: bool) -> (bool, String) {
    {
        let m = moves_lock(app);
        if m.active {
            return (false, "Копирование уже идёт".to_string());
        }
    }
    if dl::running_count(app) > 0 {
        return (
            false,
            "Сейчас идёт загрузка моделей — дождитесь её окончания или отмены".to_string(),
        );
    }
    let p = current_paths();
    let models = p.models.clone();
    let dst = norm(&expanduser(new_dir));
    let dst_s = dst.display().to_string(); // Python: str(dst) в сообщениях
    if dst.exists() {
        if !dst.is_dir() {
            return (false, format!("«{new_dir}» — не папка"));
        }
        // Python: dst.resolve() == MODELS.resolve(); на OSError проверка
        // пропускается
        if let (Ok(a), Ok(b)) = (dst.canonicalize(), models.canonicalize()) {
            if a == b {
                return (false, "Новая папка совпадает с текущей".to_string());
            }
        }
    }
    // sorted(MODELS.glob("*.basalt")): прямые дети с именем на «.basalt»
    let mut src: Vec<PathBuf> = match fs::read_dir(&models) {
        Ok(rd) => rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().ends_with(".basalt"))
                    .unwrap_or(false)
            })
            .collect(),
        Err(_) => Vec::new(),
    };
    src.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    if src.is_empty() {
        // Моделей нет — перенос не нужен: простое переключение пути. Папку
        // создаём (если ещё нет), пути — в settings.json, конфиг сервера
        // перегенерируем под новую папку.
        if let Err(e) = fs::create_dir_all(&dst) {
            return (false, format!("Не удаётся создать папку {dst_s}: {e}"));
        }
        save_paths(&json!({"models_dir": dst_s.clone()}));
        let _ = config::sync_basalt_config(app, &p);
        let _ = crate::clients::auto_refresh(&p);
        return (true, format!("Папка моделей изменена на {dst_s}"));
    }
    let mut total: i64 = 0;
    for sp in &src {
        total += fs::metadata(sp).map(|m| m.len() as i64).unwrap_or(0);
    }
    if let Err(e) = fs::create_dir_all(&dst) {
        return (false, format!("Не удаётся создать папку {dst_s}: {e}"));
    }
    let free = match hw::disk_free(&dst) {
        Some(f) => f as i64,
        None => {
            // Python: shutil.disk_usage бросает OSError — тот же ответ, что
            // у ошибки создания папки
            return (false, format!("Не удаётся создать папку {dst_s}: unable to read disk"));
        }
    };
    if free < total {
        return (
            false,
            format!(
                "Недостаточно места на диске: нужно {}, свободно {}",
                fmt::human(total, "ru"),
                fmt::human(free, "ru")
            ),
        );
    }
    {
        let mut m = moves_lock(app);
        m.active = true;
        m.dir = Some(dst_s.clone());
        m.done_files = 0;
        m.total_files = src.len() as i64;
        m.got = 0;
        m.total = total;
        m.error = None;
        m.message = None;
    }
    let app2 = Arc::clone(app);
    let src2 = src.clone();
    let dst2 = dst.clone();
    let _ = std::thread::Builder::new()
        .name("move-models".to_string())
        .spawn(move || move_worker(&app2, &src2, &dst2, remove_old));
    let mut msg = format!("Копирование {} моделей в {dst_s}…", src.len());
    if remove_old {
        msg += " и удаление старых файлов";
    }
    (true, msg)
}

/// Python: `_move_worker` — копирует файлы моделей по одному (с прогрессом),
/// затем переключает менеджер на новую папку и перегенерирует конфиги. При
/// ошибке старая папка и настройки остаются нетронутыми.
fn move_worker(app: &Arc<state::App>, src: &[PathBuf], dst: &Path, remove_old: bool) {
    let old_dir = current_paths().models.display().to_string(); // str(MODELS) на старте
    let dst_s = dst.display().to_string();
    let mut done = 0i64;
    let mut got = 0i64;
    let res: Result<(), String> = (|| {
        for p in src {
            let Some(name) = p.file_name() else { continue };
            let target = dst.join(name);
            // Python: shutil.copy2 — права сохраняются; mtime не копируется
            // (в std нет utimensat) — для моделей это не важно функционально
            fs::copy(p, &target).map_err(|e| format!("{e}"))?;
            let src_size = fs::metadata(p).map(|m| m.len()).unwrap_or(0);
            let dst_size = fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
            if dst_size != src_size {
                return Err(format!(
                    "скопированный файл {} отличается по размеру от оригинала",
                    name.to_string_lossy()
                ));
            }
            done += 1;
            got += src_size as i64;
            let mut m = moves_lock(app);
            m.done_files = done;
            m.got = got;
        }
        save_paths(&json!({"models_dir": dst_s.clone()}));
        let p = current_paths();
        let _ = config::sync_basalt_config(app, &p);
        let _ = crate::clients::auto_refresh(&p);
        Ok(())
    })();
    match res {
        Ok(()) => {
            let msg = if remove_old {
                remove_old_models(src, &dst_s, &old_dir, done, got)
            } else {
                format!(
                    "Модели скопированы в {dst_s} ({done} шт., {}). Старая папка {old_dir} не тронута — удалите её вручную, когда убедитесь, что всё работает",
                    fmt::human(got, "ru")
                )
            };
            let mut m = moves_lock(app);
            m.active = false;
            m.message = Some(msg);
        }
        Err(e) => {
            let mut m = moves_lock(app);
            m.active = false;
            m.error = Some(e);
        }
    }
}

/// Python: `_remove_old_models` — удаляет скопированные файлы из старой
/// папки; саму папку — только если она опустела (rmdir не трогает чужие
/// файлы). Ошибку удаления не считаем провалом переноса.
fn remove_old_models(src: &[PathBuf], dst_s: &str, old_dir: &str, done: i64, got: i64) -> String {
    let mut errors: Vec<String> = Vec::new();
    for p in src {
        if let Err(e) = fs::remove_file(p) {
            errors.push(format!(
                "{}: {e}",
                p.file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default()
            ));
        }
    }
    let tail = format!("({done} шт., {})", fmt::human(got, "ru"));
    if !errors.is_empty() {
        let more = if errors.len() > 3 { "…" } else { "" };
        let shown: Vec<String> = errors.iter().take(3).cloned().collect();
        return format!(
            "Модели скопированы в {dst_s} {tail}, но из старой папки {old_dir} не удалось удалить: {}{more} — удалите вручную",
            shown.join("; ")
        );
    }
    match fs::remove_dir(old_dir) {
        // удалится, только если папка пуста
        Ok(()) => format!("Модели скопированы в {dst_s} {tail}. Старые файлы и папка {old_dir} удалены"),
        Err(_) => format!(
            "Модели скопированы в {dst_s} {tail}. Старые файлы удалены; папка {old_dir} не пуста — при желании удалите её вручную"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn нормализация_пути_как_u_pathlib() {
        // pathlib: повторные разделители и «.» снимаются, «..» сохраняется
        let home = home();
        let p = home.join("a//b").join("./c").join("d/");
        assert_eq!(norm(&p), home.join("a/b/c/d"));
        assert_eq!(norm(Path::new("../x")), Path::new("..").join("x").to_path_buf());
        // Python: str(Path("./")) == "." — одиночная точка pathlib сохраняет
        assert_eq!(norm(Path::new("./")), PathBuf::from("."));
        // хвостовой слэш и точка — частые случайные формы ввода
        assert_eq!(norm(Path::new("/tmp/basalt/")), Path::new("/tmp/basalt"));
    }

    #[test]
    fn строки_из_тела_запроса() {
        assert_eq!(body_str(&json!("путь")), "путь");
        assert_eq!(body_str(&json!(123)), "123");
        assert_eq!(body_str(&Value::Null), "");
    }
}
