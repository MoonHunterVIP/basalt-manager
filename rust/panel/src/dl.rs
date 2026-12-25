//! Загрузчик моделей и проверка актуальности паков (партия 4).
//!
//! Python: секция 7 (`download_worker`, `start_download`, `stop_download`,
//! очередь на `DL_SLOTS` потоков) и секция 7b (`hf_tree`, `_mu_repo`,
//! `models_update_worker`, бейджи «есть обновление»).
//!
//! Отличия от Python — только там, где их нет под рукой:
//!   * HTTPS — через `ureq` (rustls), у Python это urllib;
//!   * env-хук `BASALT_HF_BASE` подменяет базу Hugging Face — тот же приём,
//!     что `BASALT_GPU_*` в тестах: чёрный тест поднимает локальный сервер
//!     и гоняет закачку/проверку без реальных запросов;
//!   * сообщения об ошибках сети не совпадают побайтово (разные клиенты) —
//!     в интерфейс они уходят как есть, паритет не нарушают.

use crate::{config, fmt, paths, state};
use crate::paths::current_paths;
use crate::util::now_f;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

/// Сколько закачек идёт параллельно (Python: DL_SLOTS, env BASALT_DL_SLOTS).
fn dl_slots() -> usize {
    std::env::var("BASALT_DL_SLOTS")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|n| *n > 0)
        .unwrap_or(3)
}

/// Сколько секунд законченные строки висят в состоянии (Python: DL_SHOW_DONE).
const DL_SHOW_DONE: f64 = 20.0;

/// Сколько репозиториев опрашиваем сразу (Python: MU_SLOTS).
const MU_SLOTS: usize = 4;

/// База Hugging Face (хук для тестов — BASALT_HF_BASE).
fn hf_base() -> String {
    std::env::var("BASALT_HF_BASE").unwrap_or_else(|_| "https://huggingface.co".into())
}

// -------------------------------------------------------------  состояние DL

/// Строка закачки в снимке интерфейса (поля — Python `_DL_KEYS` + percent).
#[derive(Clone)]
pub struct DlRow {
    pub file: String,
    pub active: bool,
    pub queued: bool,
    pub got: u64,
    pub total: u64,
    pub rate: f64,
    pub error: Option<String>,
    pub done: bool,
    pub cancelled: bool,
    /// На паузе: скачанное осталось на диске, finished=0 — строка висит в
    /// списке, пока пользователь не продолжит или не уберёт закачку.
    pub paused: bool,
    /// Флаг отмены: воркер читает его напрямую, без замка (stop_download ставит).
    pub cancel: Arc<AtomicBool>,
    /// Флаг паузы: воркер при отмене смотрит его и различает «остановку» и «паузу».
    pub pause: Arc<AtomicBool>,
    pub queued_at: f64,
    pub finished: f64,
}

impl DlRow {
    fn new(file: &str) -> DlRow {
        DlRow {
            file: file.to_string(),
            active: false,
            queued: false,
            got: 0,
            total: 0,
            rate: 0.0,
            error: None,
            done: false,
            cancelled: false,
            paused: false,
            cancel: Arc::new(AtomicBool::new(false)),
            pause: Arc::new(AtomicBool::new(false)),
            queued_at: 0.0,
            finished: 0.0,
        }
    }
}

#[derive(Default)]
pub struct DlStore {
    pub rows: Vec<DlRow>,
}

impl DlStore {
    /// Python: `_dl_new` — строка по имени при первом обращении.
    fn get_or_new(&mut self, name: &str) -> &mut DlRow {
        if let Some(pos) = self.rows.iter().position(|r| r.file == name) {
            return &mut self.rows[pos];
        }
        self.rows.push(DlRow::new(name));
        self.rows.last_mut().unwrap()
    }

    /// Python: `_dl_running` — сколько потоков закачки занято прямо сейчас.
    fn running(&self) -> usize {
        self.rows.iter().filter(|r| r.active).count()
    }
}

fn dl_lock(app: &state::App) -> std::sync::MutexGuard<'_, DlStore> {
    app.dl.lock().unwrap_or_else(|e| e.into_inner())
}

/// Python: `_dl_running()` — сколько закачек активно прямо сейчас (проверка
/// перед переносом моделей: во время закачки папку не переключают).
pub(crate) fn running_count(app: &state::App) -> usize {
    dl_lock(app).running()
}

/// Есть ли у модели «живая» задача закачки (идёт, в очереди или на паузе)?
/// Карточка «Установленные модели» не показывает предупреждение «скачка
/// прервана» и кнопку «Докачать», пока закачка идёт: строка в каталоге уже
/// показывает живое состояние. Предупреждение — для прерванных закачек
/// (обнаружено при запуске или после отмены).
pub fn live_for(app: &state::App, name: &str) -> bool {
    dl_lock(app)
        .rows
        .iter()
        .any(|r| r.file == name && (r.active || r.queued || r.paused))
}

/// Снимок закачек для интерфейса (Python: `_dl_rows`): законченные давно
/// строки забываем, идущие — первыми, порядок внутри групп — по имени.
/// Отменённые строки убираем сразу: отмена удаляет недокачанный файл,
/// висеть в каталоге ей нечего (в отличие от завершённых — им оставляем
/// DL_SHOW_DONE на уведомление «готово»).
pub fn dl_rows(app: &state::App) -> Value {
    let now = now_f();
    let mut st = dl_lock(app);
    st.rows.retain(|r| {
        if r.cancelled && !r.active && !r.queued {
            return false;
        }
        !(!r.active && !r.queued && r.finished > 0.0 && now - r.finished > DL_SHOW_DONE)
    });
    let mut rows: Vec<Value> = st
        .rows
        .iter()
        .map(|r| {
            let percent = if r.total > 0 {
                fmt::round1(100.0 * r.got as f64 / r.total as f64)
            } else {
                0.0
            };
            json!({"file": r.file, "active": r.active, "queued": r.queued,
                   "got": r.got, "total": r.total, "rate": r.rate, "error": r.error,
                   "done": r.done, "cancelled": r.cancelled, "paused": r.paused,
                   "finished": r.finished, "percent": percent})
        })
        .collect();
    // Python: sort(key=(not active, not queued, file)); sort_by стабилен
    rows.sort_by(|a, b| {
        let ka = (!a["active"].as_bool().unwrap_or(false), !a["queued"].as_bool().unwrap_or(false));
        let kb = (!b["active"].as_bool().unwrap_or(false), !b["queued"].as_bool().unwrap_or(false));
        ka.0
            .cmp(&kb.0)
            .then(ka.1.cmp(&kb.1))
            .then(a["file"].as_str().unwrap_or("").cmp(b["file"].as_str().unwrap_or("")))
    });
    Value::Array(rows)
}

// -------------------------------------------------------------  размер пака

/// Python: `_pack_size` — размер для прогресса: тот, что показал последний опрос
/// Hugging Face (модельные обновления), иначе цифра из каталога. Иначе
/// перевыложенный пак качался бы с неверным итогом и падал с «получено X из Y».
/// Тем же `_pack_size` пользуется целостность файлов (config::model_integrity).
pub(crate) fn pack_size(app: &state::App, entry: &Value) -> u64 {
    mu_ensure(app);
    let name = entry
        .get("save_as")
        .and_then(|v| v.as_str())
        .or_else(|| entry.get("file").and_then(|v| v.as_str()))
        .unwrap_or("");
    let st = mu_lock(app);
    let remote = st.files.get(name).and_then(|r| r.remote).unwrap_or(0);
    if remote > 0 {
        remote as u64
    } else {
        entry.get("bytes").and_then(|v| v.as_i64()).unwrap_or(0).max(0) as u64
    }
}

fn mu_lock(app: &state::App) -> std::sync::MutexGuard<'_, MuState> {
    app.mu.lock().unwrap_or_else(|e| e.into_inner())
}

// -------------------------------------------------------------  запуск/остановка

/// Python: `start_download` — запуск закачки файла из каталога. Несколько
/// файлов качаются параллельно (DL_SLOTS потоков), лишние встают в очередь
/// и начинаются сами, как только освободится место.
pub fn start_download(app: &Arc<state::App>, name: &str) -> (bool, String) {
    let Some(entry) = config::catalog_entry(name) else {
        return (false, "Неизвестный файл".into());
    };
    let p = current_paths();
    let dest = p.models.join(name);
    let total = pack_size(app, &entry);
    if dest.exists() && file_size(&dest) >= total {
        return (false, "Файл уже скачан полностью".into());
    }
    // TOCTOU-фикс (аудит 1.2): проверка «уже качается» и захват строки — в ОДНОМ
    // dl-лок-сечении (в start_or_queue). Отдельная проверка здесь не закрывала
    // гонку: двойной клик успевал проскочить между проверкой и захватом
    // (между ними ещё и сетевой pack_size), и два воркера писали один файл.
    // проверку «файл растёт» (его докачивает внешний процесс — wget и т.п.)
    // выполняет поток закачки (download_worker), а не запрос: кнопка
    // «Установить» отвечает мгновенно, без двух секунд ожидания в обработчике
    start_or_queue(app, &p, name, &entry)
}

fn file_size(path: &PathBuf) -> u64 {
    fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

/// Python: `_dl_start_or_queue` — начать сразу при свободном потоке, иначе очередь.
fn start_or_queue(app: &Arc<state::App>, p: &paths::Paths, name: &str, entry: &Value) -> (bool, String) {
    let total = pack_size(app, entry);
    let slots = dl_slots();
    let mut st = dl_lock(app);
    // тот же лок, в котором ниже захватывается строка — повторный запрос
    // (двойной клик, два окна панели) видит active/queued и получает отказ
    if let Some(row) = st.rows.iter().find(|r| r.file == name) {
        if row.active || row.queued {
            return (false, format!("«{name}» уже качается или ждёт своей очереди"));
        }
    }
    if st.running() >= slots {
        let row = st.get_or_new(name);
        row.active = false;
        row.queued = true;
        row.error = None;
        row.done = false;
        row.cancelled = false;
        row.paused = false;
        row.rate = 0.0;
        row.total = total;
        row.queued_at = now_f();
        row.got = {
            let dest = p.models.join(name);
            if dest.exists() {
                file_size(&dest)
            } else {
                0
            }
        };
        row.cancel.store(false, Ordering::Relaxed);
        row.pause.store(false, Ordering::Relaxed);
        let waiting = st.rows.iter().filter(|r| r.queued).count();
        return (
            true,
            // дословно как в Python: «качается» (единственное число), не «качаются»
            format!("«{name}» поставлен в очередь: качается {slots}, ждут {waiting}"),
        );
    }
    let row = st.get_or_new(name);
    row.active = true;
    row.queued = false;
    row.error = None;
    row.done = false;
    row.cancelled = false;
    row.paused = false;
    row.cancel.store(false, Ordering::Relaxed);
    row.pause.store(false, Ordering::Relaxed);
    drop(st);
    let repo = entry.get("repo").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let src = entry.get("file").and_then(|v| v.as_str()).unwrap_or("").to_string();
    spawn_worker(app, repo, src, name.to_string(), total);
    (true, format!("Начата загрузка {name}"))
}

fn spawn_worker(app: &Arc<state::App>, repo: String, src: String, name: String, total: u64) {
    let worker_app = Arc::clone(app);
    let thread_name = format!("dl-{name}");
    let err_name = name.clone(); // имя уйдёт в тред, но при неудаче нужно для отчёта
    let spawned = thread::Builder::new()
        .name(thread_name)
        .spawn(move || download_worker(&worker_app, &repo, &src, &name, total));
    if spawned.is_err() {
        // тред не поднять — строка честно уйдёт в ошибку, место освободим
        mark_error(app, &err_name, "не удалось создать поток закачки");
        start_next(app);
    }
}

/// Python: `download_worker` — качает файл из Hugging Face в папку моделей.
/// Докачка через Range: существующий неполный файл продолжается, а не
/// начинается заново. Прогресс обновляется раз в секунду (байты и время —
/// отдельные счётчики: раньше одна переменная ломала скорость и прогресс).
fn download_worker(app: &Arc<state::App>, repo: &str, src: &str, name: &str, total: u64) {
    let p = current_paths();
    let dest = p.models.join(name);
    let _ = fs::create_dir_all(&p.models);
    let got0 = if dest.exists() { file_size(&dest) } else { 0 };

    let (cancel, pause) = {
        let mut st = dl_lock(app);
        let row = st.get_or_new(name);
        row.active = true;
        row.queued = false;
        row.got = got0;
        row.total = total;
        row.rate = 0.0;
        row.error = None;
        row.done = false;
        row.cancelled = false;
        row.paused = false;
        row.cancel.store(false, Ordering::Relaxed);
        row.pause.store(false, Ordering::Relaxed);
        (row.cancel.clone(), row.pause.clone())
    };

    if got0 >= total {
        // файл уже на диске полностью — строка просто завершается
        let mut st = dl_lock(app);
        let row = st.get_or_new(name);
        row.active = false;
        row.done = true;
        row.got = got0;
        row.finished = now_f();
        drop(st);
        start_next(app);
        return;
    }

    // файл неполный: если он растёт — его уже качает другой процесс (wget и
    // т.п.), параллельную закачку не начинаем. Проверка живёт здесь, а не в
    // запросе (start_download): кнопка «Установить» не блокируется на 2 с,
    // а причина останавливается строкой закачки в интерфейсе
    let mut external = false;
    if dest.exists() {
        let s1 = file_size(&dest);
        thread::sleep(Duration::from_secs(2));
        if dest.exists() && file_size(&dest) > s1 {
            external = true;
        }
    }
    if external && !cancel.load(Ordering::Relaxed) {
        mark_error(
            app,
            name,
            "Файл уже докачивается другим процессом — дождитесь окончания",
        );
        start_next(app);
        return;
    }

    let base = hf_base();
    let url = format!("{base}/{repo}/resolve/main/{src}");
    // отмену или паузу нажали во время двухсекундной проверки роста: закачку
    // не начинаем. Файл растёт — он чужой (wget и т.п.), строку просто убираем;
    // не растёт — это наша недокачка, путь отмены удалит её как обычную
    let result = if cancel.load(Ordering::Relaxed) {
        if external {
            let mut st = dl_lock(app);
            st.rows.retain(|r| r.file != name);
            drop(st);
            start_next(app);
            return;
        }
        StreamOutcome::Cancelled
    } else {
        stream_to_disk(app, &url, &dest, name, &cancel, got0, total)
    };

    match result {
        StreamOutcome::Cancelled => {
            // пауза не «заканчивает» строку: finished=0 — она останется на
            // экране, пока пользователь не продолжит или не уберёт закачку
            let paused = pause.load(Ordering::Relaxed);
            if !paused {
                // отмена удаляет недокачанный файл: докачки не будет, и
                // предупреждение «скачка прервана» при следующем запуске не
                // появится (на диске остаётся только прерванный crash-файл)
                let _ = fs::remove_file(&dest);
            }
            // на диске уже больше, чем в последнем тике
            let cur = match fs::metadata(&dest) {
                Ok(m) => m.len(),
                Err(_) => {
                    let mut st = dl_lock(app);
                    st.get_or_new(name).got
                }
            };
            let mut st = dl_lock(app);
            let row = st.get_or_new(name);
            row.active = false;
            row.done = false;
            row.cancelled = !paused;
            row.paused = paused;
            row.rate = 0.0;
            row.got = cur;
            row.finished = if paused { 0.0 } else { now_f() };
            drop(st);
            start_next(app); // место в потоке освободилось
        }
        StreamOutcome::Ok(size) => {
            // «докачан» определяет заголовок BASALTMF (total_size) — тот же
            // источник истины, что у готовности файла: цифра CATALOG может
            // устареть (пакет перевыложили), заголовок не врёт; без читаемого
            // заголовка — сравнение с итогом закачки
            match config::basalt_header(&dest) {
                Some(h) if h.total_size > 0 => {
                    if size != h.total_size {
                        mark_error(
                            app,
                            name,
                            &format!(
                                "файл повреждён: получено {}, заголовок объявляет {}",
                                fmt::human(size as i64, "ru"),
                                fmt::human(h.total_size as i64, "ru")
                            ),
                        );
                        start_next(app);
                        return;
                    }
                }
                _ => {
                    if total > 0 && size < total {
                        mark_error(
                            app,
                            name,
                            &format!(
                                "получено {} из {}",
                                fmt::human(size as i64, "ru"),
                                fmt::human(total as i64, "ru")
                            ),
                        );
                        start_next(app);
                        return;
                    }
                }
            }
            // скачанная модель сразу попадает в конфиг сервера; конфиги
            // клиентов — автоперегенерация, если включена (настройка
            // «client_auto»): перегенерация ничего не ломает — просто
            // перезаписывает уже записанные файлы. Синхронизация — до
            // done=true: интерфейс должен увидеть модель в конфиге в тот же
            // миг, когда на экране появилась «закачка готова»
            let _ = config::sync_basalt_config(app, &p);
            let _ = crate::clients::auto_refresh(&p);
            {
                let mut st = dl_lock(app);
                let row = st.get_or_new(name);
                row.active = false;
                row.done = true;
                row.got = size;
                row.rate = 0.0;
                row.finished = now_f();
            }
            start_next(app);
        }
        StreamOutcome::Err(msg) => {
            mark_error(app, name, &msg);
            start_next(app);
        }
    }
}

enum StreamOutcome {
    Cancelled,
    Ok(u64),
    Err(String),
}

fn mark_error(app: &state::App, name: &str, msg: &str) {
    let mut st = dl_lock(app);
    let row = st.get_or_new(name);
    row.active = false;
    row.error = Some(msg.to_string());
    row.rate = 0.0;
    row.finished = now_f();
}

fn stream_to_disk(
    app: &state::App,
    url: &str,
    dest: &std::path::Path,
    name: &str,
    cancel: &Arc<AtomicBool>,
    got0: u64,
    total: u64,
) -> StreamOutcome {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(30))
        .timeout_read(Duration::from_secs(120))
        .build();
    let mut req = agent
        .get(url)
        .set("User-Agent", &format!("basalt-manager/{}", state::MANAGER_VERSION));
    if got0 > 0 {
        req = req.set("Range", &format!("bytes={got0}-"));
    }
    let resp = match req.call() {
        Ok(r) => r,
        Err(e) => return StreamOutcome::Err(py_like_err(&e)),
    };

    // сервер не подтвердил докачку — начинаем с начала
    let mut got = if got0 > 0 && resp.status() != 206 {
        let _ = fs::remove_file(dest);
        0
    } else {
        got0
    };

    let mut file = match fs::OpenOptions::new()
        .write(true)
        .create(true)
        .append(got > 0)
        .open(dest)
    {
        Ok(f) => f,
        Err(e) => return StreamOutcome::Err(format!("запись на диск: {e}")),
    };

    // отсчёт скорости — от начала чтения, не от подключения
    let mut last_bytes = got;
    let mut last_tick = now_f();
    let mut reader = resp.into_reader();
    let mut buf = vec![0u8; 1024 * 1024];
    let mut io_err: Option<String> = None;

    loop {
        if cancel.load(Ordering::Relaxed) {
            return StreamOutcome::Cancelled;
        }
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if let Err(e) = file.write_all(&buf[..n]) {
                    io_err = Some(format!("запись на диск: {e}"));
                    break;
                }
                got += n as u64;
                let now = now_f();
                if now - last_tick >= 1.0 {
                    let rate = if now > last_tick {
                        (got - last_bytes) as f64 / (now - last_tick)
                    } else {
                        0.0
                    };
                    let mut st = dl_lock(app);
                    let row = st.get_or_new(name);
                    row.got = got;
                    row.rate = rate;
                    row.total = if total > 0 { total } else { got };
                    drop(st);
                    last_bytes = got;
                    last_tick = now;
                }
            }
            Err(e) => {
                io_err = Some(py_like_io_err(&e));
                break;
            }
        }
    }
    drop(file);

    if let Some(e) = io_err {
        return StreamOutcome::Err(e);
    }
    // последняя секунда могла не успеть обновиться — фиксируем итог
    {
        let mut st = dl_lock(app);
        let row = st.get_or_new(name);
        row.got = got;
    }
    StreamOutcome::Ok(got)
}

/// Ошибка HTTP-клиента в форме, ДОСЛОВНО как str(e) у urllib-ошибок Python:
/// `HTTP Error 404: Not Found`, `<urlopen error [Errno 111] Connection refused>`,
/// `<urlopen error timed out>`. Формат важен: Python-ный download_worker пишет
/// str(e) в строку закачки, gh_check — в «GitHub недоступен: {e}». Общий хелпер
/// с update.rs (обновления движка и панели).
pub(crate) fn py_like_err(e: &ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, resp) => {
            format!("HTTP Error {code}: {}", resp.status_text())
        }
        ureq::Error::Transport(t) => format!("<urlopen error {}>", transport_reason(t)),
    }
}

/// Причина сетевой ошибки в форме Python: имена errno из сокетевого слоя.
fn transport_reason(t: &ureq::Transport) -> String {
    use ureq::ErrorKind;
    match t.kind() {
        ErrorKind::Dns => "[Errno -2] Name or service not known".to_string(),
        ErrorKind::ConnectionFailed => "[Errno 111] Connection refused".to_string(),
        // Io у нашего клиента — почти всегда таймаут соединения или чтения
        ErrorKind::Io => "timed out".to_string(),
        _ => t.message().unwrap_or("Network Error").to_string(),
    }
}

/// Сетевая ошибка чтения в форме Python: str(socket.timeout) — «timed out».
pub(crate) fn py_like_io_err(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::TimedOut => "timed out".to_string(),
        _ => format!("{e}"),
    }
}

/// Python: `start_next_download` — отдаёт освободившийся поток следующему
/// файлу из очереди (самый старый queued_at; при равенстве — по имени).
fn start_next(app: &Arc<state::App>) {
    let slots = dl_slots();
    let job = {
        let mut st = dl_lock(app);
        if st.running() >= slots {
            return;
        }
        let mut wait: Vec<(f64, String)> = st
            .rows
            .iter()
            .filter(|r| r.queued)
            .map(|r| (r.queued_at, r.file.clone()))
            .collect();
        // Python: sorted((queued_at, k)) — по времени, при равенстве по имени
        wait.sort_by(|a, b| {
            a.0
                .partial_cmp(&b.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.1.cmp(&b.1))
        });
        let Some((_, name)) = wait.first() else { return };
        let name = name.clone();
        let Some(entry) = config::catalog_entry(&name) else {
            st.rows.retain(|r| r.file != name);
            return;
        };
        let row = st.get_or_new(&name);
        row.active = true;
        row.queued = false;
        row.error = None;
        row.done = false;
        row.cancelled = false;
        row.paused = false;
        row.cancel.store(false, Ordering::Relaxed);
        row.pause.store(false, Ordering::Relaxed);
        (name, entry.clone())
    };
    // размер мог измениться, пока файл ждал очереди — считаем вне замка DL
    let total = pack_size(app, &job.1);
    let repo = job.1.get("repo").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let src = job.1.get("file").and_then(|v| v.as_str()).unwrap_or("").to_string();
    spawn_worker(app, repo, src, job.0, total);
}

/// Python: `pause_download` — ставит идущую закачку на паузу. Скачанное
/// остаётся на диске: кнопка «продолжить» (или «Скачать») докачает файл с того
/// же места (Range). Поток закачки при паузе освобождается — следующий из
/// очереди стартует.
pub fn pause_download(app: &state::App, name: &str) -> (bool, String) {
    let st = dl_lock(app);
    let row = match st.rows.iter().find(|r| r.file == name) {
        Some(r) => r,
        None => return (false, format!("«{name}» сейчас не качается")),
    };
    if row.queued || !row.active {
        return (false, format!("«{name}» сейчас не качается"));
    }
    row.pause.store(true, Ordering::Relaxed);
    row.cancel.store(true, Ordering::Relaxed);
    (true, format!("Пауза: {name} — докачать можно в любой момент"))
}

/// Python: `stop_download` — одну закачку (по имени) или все сразу (None).
/// Отмена и снятие с паузы удаляют недокачанные файлы с диска: «Докачать»
/// для них не предлагается, а предупреждения «скачка прервана» при
/// следующем запуске не будет. Файл для продолжения с того же места держит
/// только пауза (продолжение — повторным «Скачать»).
pub fn stop_download(app: &state::App, name: Option<&str>) -> (bool, String) {
    let mut paused_drop: Vec<String> = Vec::new();
    let names: Vec<String> = {
        let mut st = dl_lock(app);
        match name {
            None => {
                st.rows.retain(|r| {
                    if r.paused {
                        paused_drop.push(r.file.clone());
                        false
                    } else {
                        true
                    }
                });
                let mut v: Vec<String> =
                    st.rows.iter().filter(|r| r.active).map(|r| r.file.clone()).collect();
                v.sort();
                if v.is_empty() {
                    if paused_drop.is_empty() {
                        return (false, "Сейчас ничего не качается".into());
                    }
                    let p = paused_drop.len();
                    drop(st);
                    drop_partials(&paused_drop);
                    return (
                        true,
                        format!("Сняты с паузы: {p} — недокачанные файлы удалены"),
                    );
                }
                v
            }
            Some(n) => {
                let row = match st.rows.iter().find(|r| r.file == n) {
                    Some(r) => r,
                    None => return (false, format!("«{n}» не качается")),
                };
                if row.queued {
                    // ещё не начинался — просто снять с очереди
                    st.rows.retain(|r| r.file != n);
                    return (true, format!("«{n}» убран из очереди"));
                }
                if row.paused {
                    // на паузе — снять строку и удалить недокачанный файл
                    st.rows.retain(|r| r.file != n);
                    let file = n.to_string();
                    drop(st);
                    drop_partials(std::slice::from_ref(&file));
                    return (
                        true,
                        format!("«{n}» убран с паузы — недокачанный файл удалён"),
                    );
                }
                if !row.active {
                    return (false, format!("«{n}» не качается"));
                }
                vec![n.to_string()]
            }
        }
    };
    {
        let mut st = dl_lock(app);
        for n in &names {
            if let Some(row) = st.rows.iter_mut().find(|r| &r.file == n) {
                row.cancel.store(true, Ordering::Relaxed);
                row.pause.store(false, Ordering::Relaxed);
            }
        }
    }
    // снятые с паузы файлы удаляем и когда рядом есть идущие закачки
    if !paused_drop.is_empty() {
        drop_partials(&paused_drop);
    }
    let msg = if paused_drop.is_empty() {
        if names.len() == 1 {
            format!("Останавливаю {} — недокачанный файл удалю", names[0])
        } else {
            format!(
                "Останавливаю {} закачки — недокачанные файлы удалены",
                names.len()
            )
        }
    } else if names.len() == 1 {
        format!("Останавливаю {} — недокачанные файлы удалены", names[0])
    } else {
        format!(
            "Останавливаю {} закачки — недокачанные файлы удалены",
            names.len()
        )
    };
    (true, msg)
}

/// Удаляет недокачанные файлы снятых закачек (папка моделей).
fn drop_partials(names: &[String]) {
    let p = current_paths();
    for n in names {
        let _ = fs::remove_file(p.models.join(n));
    }
}

/// Убирает строку закачки из списка сразу (при удалении модели полоса не
/// должна висеть в каталоге до истечения DL_SHOW_DONE).
pub(crate) fn drop_row(app: &state::App, name: &str) {
    let mut st = dl_lock(app);
    st.rows.retain(|r| r.file != name);
}

// -------------------------------------------------------------  состояние MU

/// Запись проверки одного пака (Python: MU["files"][name]).
#[derive(Clone, Default)]
pub struct MuRec {
    pub status: Option<String>,
    pub remote: Option<i64>,
    pub local: Option<i64>,
    pub oid: Option<String>,
}

#[derive(Default)]
pub struct MuState {
    /// Последний результат поднят из models-updates.json (бейджи переживают
    /// перезапуск панели — Python `_mu_load`).
    loaded: bool,
    pub running: bool,
    pub total: usize,
    pub done: usize,
    pub repo: String,
    pub error: Option<String>,
    pub checked: f64,
    pub repos_ok: usize,
    pub repos_bad: usize,
    pub files: HashMap<String, MuRec>,
    pub extra: HashMap<String, Vec<String>>,
    /// Обнаруженные community-паки: репозиторий → пакеты вне каталога.
    /// Доходят до интерфейса после дедупликации по семьям (update_state).
    pub discover: HashMap<String, Vec<DiscoverItem>>,
}

/// Python: `_mu_load` — один раз за процесс поднимаем последний результат.
fn mu_ensure(app: &state::App) {
    let mut st = mu_lock(app);
    if st.loaded {
        return;
    }
    st.loaded = true;
    let p = current_paths();
    let data = paths::read_json(&p.root.join("models-updates.json"));
    if let Some(files) = data.get("files").and_then(|v| v.as_object()) {
        for (name, rec) in files {
            st.files.insert(
                name.clone(),
                MuRec {
                    status: rec.get("status").and_then(|v| v.as_str()).map(|s| s.to_string()),
                    remote: rec.get("remote").and_then(|v| v.as_i64()),
                    local: rec.get("local").and_then(|v| v.as_i64()),
                    oid: rec.get("oid").and_then(|v| v.as_str()).map(|s| s.to_string()),
                },
            );
        }
    }
    if let Some(extra) = data.get("extra").and_then(|v| v.as_object()) {
        for (repo, list) in extra {
            let names: Vec<String> = list
                .as_array()
                .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
                .unwrap_or_default();
            st.extra.insert(repo.clone(), names);
        }
    }
    if let Some(disc) = data.get("discover").and_then(|v| v.as_object()) {
        for (repo, list) in disc {
            let items: Vec<DiscoverItem> = list
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|it| {
                            Some(DiscoverItem {
                                file: it.get("file").and_then(|v| v.as_str())?.to_string(),
                                size: it.get("size").and_then(|v| v.as_i64()).unwrap_or(0).max(0) as u64,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            st.discover.insert(repo.clone(), items);
        }
    }
    st.checked = data.get("checked").and_then(|v| v.as_f64()).unwrap_or(0.0);
}

/// Обнаруженный пак из community-репозитория (Python: элемент MU["discover"]).
#[derive(Clone)]
pub struct DiscoverItem {
    pub file: String,
    pub size: u64,
}

/// Python: `mu_repos` — репозитории Hugging Face основного каталога
/// (включая добавленные пользователем: репозиторий, добавленный в каталог,
/// опрашивается как каталожный).
fn mu_repos() -> Vec<String> {
    let mut v: Vec<String> = config::catalog_entries()
        .iter()
        .filter_map(|e| e.get("repo").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .collect();
    v.sort();
    v.dedup();
    v
}

/// Python: `mu_extra_repos` — community-репозитории обнаружения (EXTRA_REPOS),
/// вне основного каталога и без повторов с каталожными.
fn mu_extra_repos() -> Vec<String> {
    let repos = mu_repos();
    crate::community::EXTRA_REPOS
        .iter()
        .filter(|r| !repos.contains(&r.to_string()))
        .map(|s| s.to_string())
        .collect()
}

/// Python: `mu_scan_repos` — все репозитории одного прогона «Обновить модели»:
/// каталог + community, без повторов (порядок — приоритет дедупликации).
fn mu_scan_repos() -> Vec<String> {
    let mut out = mu_repos();
    for r in mu_extra_repos() {
        if !out.contains(&r) {
            out.push(r);
        }
    }
    out
}

/// Дерево файлов репозитория: {имя: (размер, LFS-oid или None)}.
/// Один запрос на репозиторий; расширять параметры нечем — API HF на expand[]
/// отвечает 400, берём то, что дерево отдаёт само.
fn hf_tree(repo: &str) -> Result<HashMap<String, (u64, Option<String>)>, String> {
    let base = hf_base();
    let url = format!("{base}/api/models/{repo}/tree/main?recursive=true");
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(60))
        .build();
    let resp = agent
        .get(&url)
        .set("User-Agent", &format!("basalt-manager/{}", state::MANAGER_VERSION))
        .set("Accept", "application/json")
        .call()
        .map_err(|e| py_like_err(&e))?;
    let body = resp
        .into_string()
        .map_err(|e| format!("URLError: ответ не прочитан: {e}"))?;
    let data: Value = serde_json::from_str(&body).map_err(|e| format!("ValueError: {e}"))?;
    let mut out = HashMap::new();
    for f in data.as_array().map(|a| a.iter()).into_iter().flatten() {
        if f.get("type").and_then(|v| v.as_str()) != Some("file") {
            continue;
        }
        let name = f.get("path").and_then(|v| v.as_str()).unwrap_or("");
        if name.is_empty() {
            continue;
        }
        let lfs = f.get("lfs").filter(|v| v.is_object());
        let size = lfs
            .and_then(|l| l.get("size"))
            .and_then(|v| v.as_i64())
            .or_else(|| f.get("size").and_then(|v| v.as_i64()))
            .unwrap_or(0)
            .max(0) as u64;
        let oid = lfs
            .and_then(|l| l.get("oid"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        out.insert(name.to_string(), (size, oid));
    }
    Ok(out)
}

/// Python: `_mu_repo` — проверка одного репозитория: (ошибка | "", записи,
/// «лишние» пакеты). Ошибку не поднимаем: отсутствие сети или удалённый пак
/// не должны останавливать всю проверку. Сравнение oid — с состоянием MU:
/// в Python prev-снимок берётся до обхода, но MU["files"] не меняется до
/// записи итога, поэтому живое чтение эквивалентно.
fn mu_repo(app: &state::App, repo: &str) -> (Option<String>, HashMap<String, MuRec>, Vec<DiscoverItem>) {
    let tree = match hf_tree(repo) {
        Ok(t) => t,
        Err(e) => return (Some(format!("{repo}: {e}")), HashMap::new(), Vec::new()),
    };
    let p = current_paths();
    let mut res: HashMap<String, MuRec> = HashMap::new();
    let mut seen: Vec<String> = Vec::new();

    // паки этого репозитория из каталога, по имени на диске (dict Python:
    // дубликат имени обновляет значение на месте — последний побеждает)
    let mut ours: Vec<(String, Value)> = Vec::new();
    for e in config::catalog_entries() {
        if e.get("repo").and_then(|v| v.as_str()) != Some(repo) {
            continue;
        }
        let disk = e
            .get("save_as")
            .and_then(|v| v.as_str())
            .or_else(|| e.get("file").and_then(|v| v.as_str()))
            .unwrap_or("")
            .to_string();
        match ours.iter_mut().find(|(n, _)| *n == disk) {
            Some(slot) => slot.1 = e.clone(),
            None => ours.push((disk, e.clone())),
        }
    }
    ours.sort_by(|a, b| a.0.cmp(&b.0));

    for (name, entry) in &ours {
        let src = entry.get("file").and_then(|v| v.as_str()).unwrap_or("").to_string();
        seen.push(src.clone());
        let local = p.models.join(name);
        let loc = fs::metadata(&local).map(|m| m.len() as i64).ok();
        let mut rec = MuRec {
            status: Some("none".into()),
            remote: None,
            local: loc,
            oid: None,
        };
        if let Some((rsize, roid)) = tree.get(&src) {
            rec.remote = Some(*rsize as i64);
            rec.oid = roid.clone();
            let old = mu_lock(app).files.get(name).and_then(|r| r.oid.clone());
            if let Some(l) = loc {
                if l != *rsize as i64 {
                    rec.status = Some("update".into()); // скачано одно, в репозитории другое
                } else if let (Some(o), Some(prev)) = (roid.as_ref(), old) {
                    if o != &prev {
                        rec.status = Some("reissued".into()); // размер тот же, содержимое другое
                    } else {
                        rec.status = Some("fresh".into());
                    }
                } else {
                    rec.status = Some("fresh".into());
                }
            }
        } else {
            // пакета в репозитории больше нет: переустановить скачанный будет нечем
            rec.status = Some("gone".into());
        }
        res.insert(name.clone(), rec);
    }

    let mut extra: Vec<DiscoverItem> = tree
        .iter()
        .filter(|(k, _)| k.ends_with(".basalt") && !seen.contains(k))
        .map(|(k, (size, _))| DiscoverItem { file: k.clone(), size: *size })
        .collect();
    extra.sort_by(|a, b| a.file.cmp(&b.file));
    (None, res, extra)
}

/// Python: `_mu_extra_repo` — паки community-репозитория, которых нет в
/// каталоге: (строка ошибки | "", [{file, size}]).
fn mu_extra_repo(repo: &str) -> (Option<String>, Vec<DiscoverItem>) {
    let tree = match hf_tree(repo) {
        Ok(t) => t,
        Err(e) => return (Some(format!("{repo}: {e}")), Vec::new()),
    };
    let out: Vec<DiscoverItem> = tree
        .iter()
        .filter(|(k, _)| k.ends_with(".basalt") && config::catalog_entry(k).is_none())
        .map(|(k, (size, _))| DiscoverItem { file: k.clone(), size: *size })
        .collect();
    (None, out)
}

/// Python: `_discover_size` — размер обнаруженного пака: из снимка последней
/// проверки, иначе спросить репозиторий напрямую.
fn discover_size(app: &state::App, repo: &str, file: &str) -> u64 {
    {
        let st = mu_lock(app);
        if let Some(items) = st.discover.get(repo) {
            if let Some(it) = items.iter().find(|it| it.file == file) {
                return it.size;
            }
        }
    }
    match hf_tree(repo) {
        Ok(t) => t.get(file).map(|(s, _)| *s).unwrap_or(0),
        Err(_) => 0,
    }
}

/// Репозиторий «owner/repo» для каталога: только латиница, цифры, точка,
/// дефис и подчёркивание, ровно один слэш. Имя уходит в URL Hugging Face
/// (hf_tree) и в запись каталога — мусор в нём недопустим.
fn safe_repo(s: &str) -> Option<String> {
    let t = s.trim().trim_matches('/');
    let mut parts = t.split('/');
    let owner = parts.next().unwrap_or("");
    let repo = parts.next().unwrap_or("");
    if parts.next().is_some() || owner.is_empty() || repo.is_empty() {
        return None;
    }
    let ok = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')
    };
    if ok(owner) && ok(repo) {
        Some(format!("{owner}/{repo}"))
    } else {
        None
    }
}

/// Python: `catalog_add` — добавляет обнаруженный пак в каталог: семья
/// определяется по имени файла, при совпадении имени выставляется save_as,
/// запись пишется в extra-catalog.json (пак переживает перезапуск менеджера).
/// Дубликаты того же репозитория+файла не добавляются — повторное нажатие
/// честно отказывает.
pub fn catalog_add(app: &state::App, p: &paths::Paths, repo: &str, file: &str) -> (bool, String) {
    // repo и file приходят из тела запроса: file — только последняя компонента
    // (иначе «../» увёл бы save_as за пределы папки моделей), repo — «owner/repo»
    // из безопасных символов (имя уходит в URL Hugging Face)
    let file_owned = match fmt::safe_file_name(file) {
        Some(n) => n,
        None => return (false, "Некорректный пакет".into()),
    };
    let repo_owned = match safe_repo(repo) {
        Some(n) => n,
        None => return (false, "Некорректный пакет".into()),
    };
    let file = file_owned.as_str();
    let repo = repo_owned.as_str();
    if !file.ends_with(".basalt") {
        return (false, "Некорректный пакет".into());
    }
    let dup = config::catalog_entries().iter().any(|c| {
        c.get("repo").and_then(|v| v.as_str()) == Some(repo)
            && c.get("file").and_then(|v| v.as_str()) == Some(file)
    });
    if dup {
        return (false, format!("Пак {file} уже в каталоге"));
    }
    let size = discover_size(app, repo, file);
    if size == 0 {
        return (
            false,
            format!(
                "Не удалось определить размер {file} — нажмите «Обновить модели» и попробуйте снова"
            ),
        );
    }
    let (base, kind) = crate::community::infer_pack_family(file);
    let family = if kind == "unc" { format!("{base}-unc") } else { base.clone() };
    // save_as: при совпадении имени — суффикс со слагем владельца репозитория
    let mut save_as = file.to_string();
    if config::catalog_entry(&save_as).is_some() {
        let stem = file.strip_suffix(".basalt").unwrap_or(file);
        let rs = crate::community::repo_owner_slug(repo);
        save_as = format!("{stem}-{rs}.basalt");
        let mut i = 2;
        while config::catalog_entry(&save_as).is_some() {
            save_as = format!("{stem}-{rs}-{i}.basalt");
            i += 1;
        }
    }
    let entry = json!({
        "repo": repo, "file": file, "save_as": save_as, "bytes": size,
        "family": family, "base": base, "kind": kind,
        "desc": "", "req": "", "warn": null, "added": true,
    });
    config::catalog_push_added(entry);
    config::save_extra_catalog(p);
    {
        // пак больше не «обнаружен» — убрать из списка
        let mut st = mu_lock(app);
        if let Some(lst) = st.discover.get_mut(repo) {
            lst.retain(|it| it.file != file);
        }
    }
    (
        true,
        format!(
            "Пак {file} добавлен в каталог (раздел «{}») — скачивание как обычно",
            crate::community::family_ru(&base)
        ),
    )
}

/// Общая работа воркеров проверки: очередь репозиториев и результаты.
struct MuJob {
    repos: Vec<String>,
    extra_set: std::collections::HashSet<String>,
    next: AtomicUsize,
    errors: Mutex<Vec<String>>,
    files: Mutex<HashMap<String, MuRec>>,
    extra: Mutex<HashMap<String, Vec<String>>>,
    discover: Mutex<HashMap<String, Vec<DiscoverItem>>>,
    /// community-репозиториев опрошено успешно / а именно не ответили
    /// (в баннер ошибок не идут — счётчик честный)
    ok_x: AtomicUsize,
    bad_x: AtomicUsize,
}

/// Python: `models_update_worker` — обходит репозитории каталога и
/// community-репозитории, складывает итоги в MU (MU_SLOTS потоков, очередь по
/// общему счётчику). Недоступный community-репозиторий в баннер ошибок не идёт
/// — он просто попадает в счётчик «недоступно»; паки оттуда остаются в снимке
/// до следующего успешного опроса.
fn mu_worker(app: &Arc<state::App>) {
    let repos = mu_repos();
    let extra_repos = mu_extra_repos();
    let scan: Vec<String> = repos.iter().cloned().chain(extra_repos.iter().cloned()).collect();
    let extra_set: std::collections::HashSet<String> =
        extra_repos.iter().cloned().collect();
    let job = Arc::new(MuJob {
        repos: scan,
        extra_set,
        next: AtomicUsize::new(0),
        errors: Mutex::new(Vec::new()),
        files: Mutex::new(HashMap::new()),
        extra: Mutex::new(HashMap::new()),
        discover: Mutex::new(HashMap::new()),
        ok_x: AtomicUsize::new(0),
        bad_x: AtomicUsize::new(0),
    });
    {
        let mut st = mu_lock(app);
        st.total = job.repos.len();
        st.done = 0;
        st.error = None;
        st.repos_ok = 0;
        st.repos_bad = 0;
    }

    let mut handles = Vec::new();
    for _ in 0..MU_SLOTS.min(job.repos.len().max(1)) {
        let app = Arc::clone(app);
        let job = Arc::clone(&job);
        match thread::Builder::new()
            .name("mu-check".into())
            .spawn(move || loop {
                let i = job.next.fetch_add(1, Ordering::Relaxed);
                if i >= job.repos.len() {
                    return;
                }
                let repo = job.repos[i].clone();
                if job.extra_set.contains(&repo) {
                    let (err, res) = mu_extra_repo(&repo);
                    let mut st = mu_lock(&app);
                    st.done += 1;
                    st.repo = repo.clone();
                    drop(st);
                    if err.is_some() {
                        job.bad_x.fetch_add(1, Ordering::Relaxed);
                    } else {
                        job.ok_x.fetch_add(1, Ordering::Relaxed);
                        if !res.is_empty() {
                            job.discover
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .insert(repo.clone(), res);
                        }
                    }
                    continue;
                }
                let (err, res, ex) = mu_repo(&app, &repo);
                if let Some(e) = err {
                    job.errors.lock().unwrap_or_else(|e| e.into_inner()).push(e);
                } else {
                    // записи непроверенного репозитория не сохраняем: бейдж без
                    // данных врёт сильнее, чем отсутствие бейджа
                    job.files.lock().unwrap_or_else(|e| e.into_inner()).extend(res);
                    if !ex.is_empty() {
                        job.extra
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(
                                repo.clone(),
                                ex.iter().take(8).map(|it| it.file.clone()).collect(),
                            );
                        job.discover
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(repo.clone(), ex);
                    }
                }
                let mut st = mu_lock(&app);
                st.done += 1;
                st.repo = repo;
            })
        {
            Ok(h) => handles.push(h),
            Err(_) => break,
        }
    }
    for h in handles {
        let _ = h.join();
    }

    let errs = job.errors.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let files = job.files.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let extra = job.extra.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let discover = job.discover.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let joined = errs.join("; ");
    let err_msg = if joined.is_empty() {
        None
    } else {
        Some(joined.chars().take(400).collect())
    };
    let repos_ok = repos.len().saturating_sub(errs.len()) + job.ok_x.load(Ordering::Relaxed);
    let repos_bad = errs.len() + job.bad_x.load(Ordering::Relaxed);
    let snapshot = {
        let mut st = mu_lock(app);
        st.files = files;
        st.extra = extra;
        st.discover = discover;
        st.checked = now_f();
        st.repos_ok = repos_ok;
        st.repos_bad = repos_bad;
        st.error = err_msg;
        st.running = false;
        st.repo = String::new();
        let files_json: Map<String, Value> = st
            .files
            .iter()
            .map(|(name, rec)| {
                (
                    name.clone(),
                    json!({"status": rec.status, "remote": rec.remote,
                           "local": rec.local, "oid": rec.oid}),
                )
            })
            .collect();
        let extra_json: Map<String, Value> = st
            .extra
            .iter()
            .map(|(repo, list)| (repo.clone(), json!(list)))
            .collect();
        let discover_json: Map<String, Value> = st
            .discover
            .iter()
            .map(|(repo, items)| {
                (
                    repo.clone(),
                    json!(items
                        .iter()
                        .map(|it| json!({"file": it.file, "size": it.size}))
                        .collect::<Vec<_>>()),
                )
            })
            .collect();
        json!({"checked": st.checked, "files": Value::Object(files_json),
               "extra": Value::Object(extra_json),
               "discover": Value::Object(discover_json)})
    };
    let p = current_paths();
    let _ = paths::write_json(&p.root.join("models-updates.json"), &snapshot);
}

/// Python: `models_update_start` — запуск проверки в фоне; повторное нажатие
/// кнопки игнорируется.
pub fn models_update_start(app: &Arc<state::App>) -> (bool, String) {
    mu_ensure(app);
    let total = {
        let mut st = mu_lock(app);
        if st.running {
            return (false, "Проверка моделей уже идёт".into());
        }
        st.running = true;
        st.total = mu_scan_repos().len();
        st.done = 0;
        st.total
    };
    let app = Arc::clone(app);
    thread::Builder::new()
        .name("mu-worker".into())
        .spawn(move || mu_worker(&app))
        .ok();
    (true, format!("Проверяем {total} репозиториев Hugging Face"))
}

/// Снимок для интерфейса (Python: `models_update_state`): прогресс и бейджи
/// по скачанным пакам; размеры уже отформатированы под язык панели. Обнаруженные
/// community-паки дедуплицируются по семьям: на семью — не больше одного
/// «оригинала» и одного «без цензуры».
pub fn update_state(app: &state::App, lang: &str) -> Value {
    mu_ensure(app);
    let st = mu_lock(app);
    let mut files: Map<String, Value> = Map::new();
    for (name, rec) in &st.files {
        files.insert(
            name.clone(),
            json!({
                "status": rec.status,
                "remote": rec.remote.filter(|v| *v != 0).map(|v| fmt::human(v, lang)),
                "local": rec.local.filter(|v| *v != 0).map(|v| fmt::human(v, lang)),
            }),
        );
    }
    let updates = st
        .files
        .values()
        .filter(|r| matches!(r.status.as_deref(), Some("update") | Some("reissued") | Some("gone")))
        .count();

    // Дедупликация обнаруженных паков по семьям: приоритет победителя —
    // каноничность имени (оригинал выше файнтюна), затем порядок опроса
    // (каталог выше community, внутри community — порядок EXTRA_REPOS),
    // затем краткость имени файла. Сортировка групп — чтобы порядок разделов
    // в панели не зависел от того, какой поток быстрее ответил.
    let order: HashMap<String, usize> = mu_scan_repos()
        .into_iter()
        .enumerate()
        .map(|(i, r)| (r, i))
        .collect();
    let mut groups: Vec<((String, String), Vec<(String, DiscoverItem)>)> = Vec::new();
    for (repo, items) in &st.discover {
        for it in items {
            let (base, kind) = crate::community::infer_pack_family(&it.file);
            match groups.iter_mut().find(|((b, k), _)| *b == base && *k == kind) {
                Some(g) => g.1.push((repo.clone(), it.clone())),
                None => groups.push(((base, kind), vec![(repo.clone(), it.clone())])),
            }
        }
    }
    // если пользователь уже добавил пак этой семьи и категории — остальные
    // не предлагаем: на семью один «оригинал» и один «без цензуры», и это
    // не должно превращаться в бесконечную эстафету следующим кандидатам.
    // Официальные паки каталога не в счёт.
    let added_fams: Vec<(String, String)> = config::added_entries()
        .iter()
        .filter_map(|c| {
            Some((
                c.get("base").and_then(|v| v.as_str())?.to_string(),
                c.get("kind").and_then(|v| v.as_str())?.to_string(),
            ))
        })
        .collect();
    groups.sort_by(|a, b| (a.0 .0.clone(), a.0 .1.clone()).cmp(&(b.0 .0.clone(), b.0 .1.clone())));
    let mut discover: Map<String, Value> = Map::new();
    for ((base, kind), mut lst) in groups {
        if added_fams.contains(&(base.clone(), kind.clone())) {
            continue;
        }
        lst.sort_by(|a, b| {
            let ka = (
                !crate::community::pack_is_original(&a.1.file, &base),
                order.get(&a.0).copied().unwrap_or(999),
                a.1.file.chars().count(),
                a.1.file.clone(),
            );
            let kb = (
                !crate::community::pack_is_original(&b.1.file, &base),
                order.get(&b.0).copied().unwrap_or(999),
                b.1.file.chars().count(),
                b.1.file.clone(),
            );
            ka.cmp(&kb)
        });
        let (repo0, it) = &lst[0];
        if !discover.contains_key(&base) {
            discover.insert(
                base.clone(),
                json!({"family_name": crate::community::family_ru(&base), "items": []}),
            );
        }
        if let Some(fam) = discover.get_mut(&base) {
            if let Some(arr) = fam["items"].as_array_mut() {
                arr.push(json!({"repo": repo0, "file": it.file,
                                "size": fmt::human(it.size as i64, lang), "kind": kind}));
            }
        }
    }
    // «новых пакетов» в строке состояния столько, сколько кнопок «Добавить»
    // покажет панель: после дедупликации по семьям
    let extra: usize = discover
        .values()
        .map(|g| g["items"].as_array().map(|a| a.len()).unwrap_or(0))
        .sum();
    json!({
        "running": st.running,
        "total": st.total,
        "done": st.done,
        "checked": st.checked,
        "error": st.error,
        "repos_ok": st.repos_ok,
        "repos_bad": st.repos_bad,
        "extra": extra,
        "updates": updates,
        "files": Value::Object(files),
        "discover": Value::Object(discover),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn строки_и_очередь() {
        let app = state::App::new(None);
        {
            let mut st = dl_lock(&app);
            // три идущие + две в очереди
            for (name, active, queued, at) in [
                ("c.basalt", true, false, 0.0),
                ("a.basalt", true, false, 0.0),
                ("b.basalt", true, false, 0.0),
                ("d.basalt", false, true, 5.0),
                ("e.basalt", false, true, 1.0),
            ] {
                let row = st.get_or_new(name);
                row.active = active;
                row.queued = queued;
                row.queued_at = at;
                row.total = 100;
                row.got = 50;
            }
            assert_eq!(st.running(), 3);
        }
        // снимок: идущие первые (по имени), очередь следом (по имени);
        // queued_at влияет только на порядок запуска, не на показ
        let rows = dl_rows(&app);
        let names: Vec<&str> = rows
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["file"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["a.basalt", "b.basalt", "c.basalt", "d.basalt", "e.basalt"],
            "идущие по имени, затем очередь по имени");
        // percent: 50/100 = 50.0
        assert_eq!(rows[0]["percent"].as_f64(), Some(50.0));
    }

    #[test]
    fn законченные_строки_забываются() {
        let app = state::App::new(None);
        {
            let mut st = dl_lock(&app);
            let row = st.get_or_new("old.basalt");
            row.done = true;
            row.finished = now_f() - 25.0; // больше DL_SHOW_DONE
            let row2 = st.get_or_new("new.basalt");
            row2.done = true;
            row2.finished = now_f() - 1.0;
        }
        let rows = dl_rows(&app);
        let names: Vec<&str> = rows
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["file"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["new.basalt"], "старая строка забыта, новая видна");
    }

    #[test]
    fn сообщения_остановки() {
        let app = state::App::new(None);
        // ничего не качается
        assert_eq!(stop_download(&app, None), (false, "Сейчас ничего не качается".into()));
        assert_eq!(
            stop_download(&app, Some("x.basalt")),
            (false, "«x.basalt» не качается".into())
        );
        // идущая — останавливаем
        {
            let mut st = dl_lock(&app);
            let row = st.get_or_new("x.basalt");
            row.active = true;
        }
        assert_eq!(
            stop_download(&app, Some("x.basalt")),
            (true, "Останавливаю x.basalt — недокачанный файл удалю".into())
        );
        // в очереди — убираем
        {
            let mut st = dl_lock(&app);
            let row = st.get_or_new("q.basalt");
            row.queued = true;
        }
        assert_eq!(stop_download(&app, Some("q.basalt")), (true, "«q.basalt» убран из очереди".into()));
        // из очереди q пропал, а x остаётся: флаг отмены поставлен, но строку
        // убирает воркер, когда увидит отмену (здесь его нет)
        let names: Vec<String> = dl_rows(&app)
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["file"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(names, vec!["x.basalt"]);
        assert_eq!(dl_rows(&app)[0]["active"], json!(true));
    }
}