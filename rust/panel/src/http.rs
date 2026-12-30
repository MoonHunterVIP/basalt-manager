//! HTTP-слой панели: приём соединений и разбор/сборка сообщений.
//!
//! Контракт взят из `class Handler` Python-версии и соблюдён дословно:
//!   * `HTTP/1.1` + keep-alive, `Content-Length` указан всегда;
//!   * заголовки в том же порядке: `Server`, `Date`, `Content-Type`,
//!     `Content-Length`, `Cache-Control: no-store`;
//!   * маршрут неизвестен → 404 `Not found` (`text/plain; charset=utf-8`),
//!     ошибка внутри `/api/state` → 500 `{"error": …}`, ошибка POST →
//!     500 `{"ok": false, "message": "Внутренняя ошибка: …"}`.
//!
//! Единственное осознанное расхождение — `Content-Encoding: gzip` для страниц
//! (в Python страницы уходят несжатыми; содержимое после распаковки то же,
//! тест сравнения снимает gzip перед сверкой) и значение `Server`: Python
//! дописывает туда свою версию interpreterа (`Python/3.15.2`), Rust-панель
//! про себя ничего лишнего не сообщает.
//!
//! Одно соединение — один поток, как `ThreadingHTTPServer`: запросов в секунду
//! здесь единицы, а изоляция паники по соединению важнее экономии тредов.

use crate::{assets, clients, config, dl, fork, install, manager, paths, proc, server, settings, shortcut, state, update, versions, window};
use crate::paths::current_paths;
use serde_json::{json, Value};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
#[cfg(unix)]
use std::os::unix::io::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

/// Сколько ждать продолжения keep-alive запроса от простаивающего соединения.
/// Python не ждёт ничего (поток висит до закрытия браузером); 60 с хватает на
/// сон ноутбука и не позволяют мусорным соединениям держать потоки вечно.
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
/// Потолок длины запроса: панель передаёт только короткие JSON (пути, режимы).
/// Больше — обрываем соединение: панель локальная, но висящий в памяти буфер
/// от случайного клиента ей не нужен.
const MAX_REQUEST: usize = 1 << 20;

pub struct Resp {
    code: u16,
    ctype: &'static str,
    body: Vec<u8>,
    gzip: bool,
}

impl Resp {
    fn json(data: &Value, code: u16) -> Resp {
        // ensure_ascii=False из Python: кириллица в теле живёт своими байтами
        Resp {
            code,
            ctype: "application/json; charset=utf-8",
            body: serde_json::to_string(data).unwrap_or_else(|_| "{}".into()).into_bytes(),
            gzip: false,
        }
    }
    fn text(code: u16, text: &str, ctype: &'static str) -> Resp {
        Resp { code, ctype, body: text.as_bytes().to_vec(), gzip: false }
    }
    /// Файл веб-интерфейса: байты уже готовы к отдаче (см. `assets`), остаётся
    /// выбрать обычный вид или gzip по `Accept-Encoding`.
    fn file(f: &'static assets::Web, gzip: bool) -> Resp {
        Resp {
            code: 200,
            ctype: f.ctype,
            body: (if gzip { f.gzip } else { f.plain }).to_vec(),
            gzip,
        }
    }
}

/// Приём соединений. `listener` уже привязан (main решает, чей это порт);
/// он неблокирующий, чтобы Ctrl+C останавливал панель по флагу, а не после
/// очередного соединения.
pub fn serve(listener: &TcpListener, app: Arc<state::App>, stop: &AtomicBool) {
    #[cfg(unix)]
    let fd = listener.as_raw_fd();
    loop {
        // Unix: ждём соединение в poll, а не спиём между попытками accept:
        // сон добавлял бы свою задержку каждому запросу (первыми же мерками
        // это и вылезло — 50 мс на пустом /api/state вместо долей
        // миллисекунды). 100 мс — только время реакции на Ctrl+C.
        #[cfg(unix)]
        if !wait_readable(fd, 100) {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            continue;
        }
        match listener.accept() {
            Ok((stream, _addr)) => {
                let app = Arc::clone(&app);
                let builder = thread::Builder::new().name("http".into());
                if builder
                    .spawn(move || {
                        let _ = connection(stream, app);
                    })
                    .is_err()
                {
                    // тред не поднять (исчерпан лимит процессов) — соединение
                    // просто закрываем: браузер покажет ошибку, панель жива
                    eprintln!("Не удалось обслужить соединение: поток не создан");
                }
            }
            // Unix: соединение успели закрыть до accept — просто идём
            // дальше. Windows: poll нет, а сокет неблокирующий — в простое
            // accept сразу отдаёт WouldBlock; проверяем флаг и отдыхаем
            // 100 мс (задержка запросов это не даёт: занятый accept
            // мгновенен).
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                #[cfg(windows)]
                {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            }
            Err(e) => eprintln!("Приём соединения не удался: {e}"),
        }
    }
}

#[cfg(unix)]
#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

/// Есть ли что читать на сокете (POLLIN) или он умер/ошибся.
#[cfg(unix)]
fn wait_readable(fd: i32, timeout_ms: i32) -> bool {
    let mut p = PollFd { fd, events: 0x0001, revents: 0 };
    let n = unsafe { poll(&mut p, 1, timeout_ms) };
    n > 0 && (p.revents & (0x0001 | 0x0008 | 0x0010 | 0x0020)) != 0
}

#[cfg(unix)]
extern "C" {
    fn poll(fds: *mut PollFd, nfds: u64, timeout: i32) -> i32;
}

fn connection(mut stream: TcpStream, app: Arc<state::App>) -> std::io::Result<()> {
    // соединение принято неблокирующим слушателем — переводим в блокирующий
    // режим, иначе таймауты чтения не имели бы смысла
    stream.set_nonblocking(false)?;
    let _ = stream.set_nodelay(true);
    let mut buf = vec![0u8; 8 * 1024];
    let mut acc: Vec<u8> = Vec::with_capacity(16 * 1024);
    loop {
        let _ = stream.set_read_timeout(Some(IDLE_TIMEOUT));
        match stream.read(&mut buf) {
            Ok(0) => return Ok(()), // браузер закрыл соединение
            Ok(n) => {
                acc.extend_from_slice(&buf[..n]);
                if acc.len() > MAX_REQUEST {
                    return Ok(());
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                // соединение протухло; если в буфере был оборванный запрос —
                // его всё равно нечем дозаполнить
                return Ok(());
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
        // в одном пакете браузер вполне может прислать несколько запросов —
        // разбираем по порядку; если байтов не хватает, возвращаемся к чтению
        // и ждём продолжение (idle-таймаут выше ограничивает ожидание)
        loop {
            let Some(head_end) = find(&acc, b"\r\n\r\n") else { break }; // заголовки ещё не доехали
            let head = String::from_utf8_lossy(&acc[..head_end]).to_string();
            let (method, target, version, headers) = match parse_head(&head) {
                Some(v) => v,
                None => return Ok(()), // не HTTP — закрываем, как Python (400 ему не шлём)
            };
            let need = head_end + 4 + content_length(&headers).unwrap_or(0);
            if acc.len() < need {
                break; // тело запроса пришло нецеликом — ждём остальные байты
            }
            let body = acc[head_end + 4..need].to_vec();
            acc.drain(..need);

            // Безопасность: отвечаем только запросам к СВОЕМУ адресу. Host —
            // 127.0.0.1/localhost с нашим портом (иначе DNS-rebinding: чужой
            // дом, разрешённый в 127.0.0.1, читал бы ответы, включая /api/key);
            // Origin — только наша страница (иначе любая веб-страница могла бы
            // «простым» POST-ом в порт менять состояние: стоп сервера, удаление
            // моделей). Локальная панель чужим запросам ничего не должна.
            let port = stream.local_addr().map(|a| a.port()).unwrap_or(0);
            if !host_ok(&headers, port) || !origin_ok(&headers, port) {
                let keep = keep_alive(&version, &headers);
                let resp = Resp::text(403, "Forbidden", "text/plain; charset=utf-8");
                write_response(&mut stream, &resp, keep, false)?;
                if !keep {
                    return Ok(());
                }
                continue;
            }

            let keep = keep_alive(&version, &headers);
            let resp = dispatch(&app, &method, &target, &headers, &body);
            write_response(&mut stream, &resp, keep, method == "HEAD")?;
            if !keep {
                return Ok(());
            }
        }
    }
}

fn parse_head(head: &str) -> Option<(String, String, String, Vec<(String, String)>)> {
    let mut lines = head.split("\r\n");
    let request = lines.next()?.trim_end();
    let mut parts = request.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let version = parts.next()?.to_string();
    if parts.next().is_some() || !version.starts_with("HTTP/") {
        return None;
    }
    let mut headers = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let (k, v) = line.split_once(':')?;
        headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
    }
    Some((method, target, version, headers))
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

fn content_length(headers: &[(String, String)]) -> Option<usize> {
    header(headers, "content-length")?.trim().parse::<usize>().ok()
}

/// Python: protocol_version HTTP/1.1 → соединение живёт, пока не попросят close.
fn keep_alive(version: &str, headers: &[(String, String)]) -> bool {
    let conn = header(headers, "connection").unwrap_or("").to_ascii_lowercase();
    if conn.contains("close") {
        return false;
    }
    version.trim_end() != "HTTP/1.0"
}

fn write_response(stream: &mut TcpStream, resp: &Resp, keep: bool, head: bool) -> std::io::Result<()> {
    let mut out = Vec::with_capacity(resp.body.len() + 256);
    out.extend_from_slice(format!("HTTP/1.1 {} {}\r\n", resp.code, reason(resp.code)).as_bytes());
    out.extend_from_slice(format!("Server: BasaltManager/{}\r\n", state::MANAGER_VERSION).as_bytes());
    out.extend_from_slice(format!("Date: {}\r\n", http_date(now_secs())).as_bytes());
    out.extend_from_slice(format!("Content-Type: {}\r\n", resp.ctype).as_bytes());
    out.extend_from_slice(format!("Content-Length: {}\r\n", resp.body.len()).as_bytes());
    out.extend_from_slice(b"Cache-Control: no-store\r\n");
    if resp.gzip {
        out.extend_from_slice(b"Content-Encoding: gzip\r\n");
    }
    if !keep {
        out.extend_from_slice(b"Connection: close\r\n");
    }
    out.extend_from_slice(b"\r\n");
    // HEAD: заголовки — как у GET (Content-Length — размер тела, которое бы
    // пришёл), но самого тела нет (так требует HTTP)
    if !head {
        out.extend_from_slice(&resp.body);
    }
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    stream.write_all(&out)?;
    stream.flush()
}

fn reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Internal Server Error",
    }
}

/// Host должен быть нашим адресом с нашим портом: «127.0.0.1:PORT» или
/// «localhost:PORT» (регистр не важен). В HTTP/1.1 Host обязателен —
/// его отсутствие считаем плохим запросом.
fn host_ok(headers: &[(String, String)], port: u16) -> bool {
    match header(headers, "host") {
        Some(h) => {
            let h = h.trim();
            h.eq_ignore_ascii_case(&format!("127.0.0.1:{port}"))
                || h.eq_ignore_ascii_case(&format!("localhost:{port}"))
        }
        None => false,
    }
}

/// Origin браузер шлёт на чужих (cross-origin) запросах и на POST. Если он
/// есть — это обязана быть наша страница; чужой Origin = запрос с чужой
/// веб-страницы.
fn origin_ok(headers: &[(String, String)], port: u16) -> bool {
    match header(headers, "origin") {
        None => true,
        // Оба варианта нашего адреса — как в host_ok: браузер, открытый через
        // http://localhost:PORT, шлёт Origin: http://localhost:PORT на same-origin
        // POST, и при отказе каждая кнопка панели получала 403. Безопасность та же:
        // чужой Origin (evil.com или localhost с чужим портом) не совпадёт ни с чем.
        Some(o) => {
            let o = o.trim();
            o.eq_ignore_ascii_case(&format!("http://127.0.0.1:{port}"))
                || o.eq_ignore_ascii_case(&format!("http://localhost:{port}"))
        }
    }
}

// ---------------------------------------------------------------  маршруты

fn dispatch(app: &Arc<state::App>, method: &str, target: &str, headers: &[(String, String)], body: &[u8]) -> Resp {
    let path = target.split('?').next().unwrap_or("/");
    match method {
        "GET" | "HEAD" => route_get(app, path, target, headers),
        "POST" => route_post(app, path, body),
        _ => Resp::text(405, "Method not allowed", "text/plain; charset=utf-8"),
    }
}

fn route_get(app: &Arc<state::App>, path: &str, target: &str, headers: &[(String, String)]) -> Resp {
    // panic в разборе состояния не должен ронять соединение: Python в том же
    // случае отвечает 500 (у него для этого try/except)
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match path {
        "/api/ping" => Some(Resp::json(
            // Мгновенная проверка «это наш живой менеджер»: в отличие от
            // /api/state не собирает телеметрию и не ждёт внешние процессы
            &json!({"ok": true, "app": "basalt-manager2", "api": 2,
                    "pid": std::process::id()}),
            200,
        )),
        "/" | "/index.html" => Some(page(app, target, headers)),
        "/icon.svg" => Some(Resp {
            code: 200,
            ctype: "image/svg+xml",
            body: assets::icon().to_vec(),
            gzip: false,
        }),
        "/api/state" => Some(state_json(app, target)),
        "/api/metrics" => Some(metrics_json(app)),
        "/api/key" => Some(key_json(app)),
        // любой другой GET — файл веб-интерфейса (app.html, стили, модули,
        // словари языков); его нет — те же 404, что и у Python на неизвестный
        // маршрут
        _ => assets::web(path).map(|f| Resp::file(f, assets::accepts_gzip(header(headers, "accept-encoding")))),
    }));
    match built {
        Ok(Some(resp)) => resp,
        Ok(None) => Resp::text(404, "Not found", "text/plain; charset=utf-8"),
        Err(_) => Resp::json(&json!({"error": "Внутренняя ошибка панели"}), 500),
    }
}

/// Страница: `?lang=` запоминается в настройках (как в Python и в 1.x), тело
/// при этом одно на все языки — язык подставляет клиент, подгружая словарь
/// `i18n/<язык>.json` (см. `assets`). Язык известен и здесь (запрос или
/// настройка `ui_lang`), поэтому в отдаваемой разметке `<html lang=…>` стоит
/// он: до первой строки JS документ уже объявлен на своём языке (см.
/// `assets::page`).
fn page(app: &state::App, target: &str, headers: &[(String, String)]) -> Resp {
    let _ = app;
    let p = current_paths();
    let saved = settings::load(&p.settings)
        .get("ui_lang")
        .and_then(|v| v.as_str())
        .unwrap_or("ru")
        .to_string();
    let lang = match lang_from_query(target) {
        Some(q) if q != saved => {
            settings::save(&p.settings, &[("ui_lang", json!(q))]);
            q
        }
        Some(q) => q,
        None => saved,
    };
    let gzip = assets::accepts_gzip(header(headers, "accept-encoding"));
    assets::page(&lang)
        .map(|f| Resp::file(f, gzip))
        .or_else(|| assets::web("/").map(|f| Resp::file(f, gzip)))
        // веб-ассеты встроены в бинарник на этапе сборки, значит без индекса
        // панель бы не собралась; defensive-ответ нужен только чтобы паника
        // не ушла в соединение
        .unwrap_or_else(|| Resp::json(&json!({"error": "Интерфейс не встроен в сборку"}), 500))
}

fn state_json(app: &state::App, target: &str) -> Resp {
    // snapshot_cached: свежая копия отдаётся мгновенно (её держит фоновый
    // поток state::spawn_state_worker), устаревшая или первая — собирается здесь
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| state::snapshot_cached(app, lang_from_query(target).as_deref())));
    match built {
        Ok(snapshot) => Resp::json(&snapshot, 200),
        // Python пишет в ответ текст исключения; здесь его получить нельзя,
        // поэтому текст общий — код и форма ответа совпадают
        Err(_) => Resp::json(&json!({"error": "Внутренняя ошибка панели"}), 500),
    }
}

/// Метрики движка: карта экспертов, слоты запросов, история железа. Отдельным
/// маршрутом — см. `state::metrics_snapshot`.
fn metrics_json(app: &state::App) -> Resp {
    let _ = app;
    let p = current_paths();
    let st = settings::load(&p.settings);
    Resp::json(&state::metrics_snapshot(&p, &st), 200)
}

fn key_json(app: &state::App) -> Resp {
    let _ = app;
    let p = current_paths();
    let st = settings::load(&p.settings);
    let net = settings::net_settings(&st, &p.key);
    Resp::json(&json!({"key": net.key}), 200)
}

/// POST-диспетчер. Маршруты закачек, обновлений и клиентов делают партии 4–6;
/// до них они честно сообщают, что ещё не перенесены, — как Python отвечает на
/// неизвестный маршрут.
fn route_post(app: &Arc<state::App>, path: &str, body: &[u8]) -> Resp {
    let body = parse_body(body);
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| api(app, path, &body)));
    let resp = match built {
        Ok(resp) => resp,
        Err(_) => Resp::json(
            &json!({"ok": false, "message": "Внутренняя ошибка: паника обработчика"}),
            500,
        ),
    };
    // любой POST меняет то, что показывает страница: следующий /api/state
    // обязан быть собран заново, а не взят из кэша
    state::invalidate();
    resp
}

fn parse_body(raw: &[u8]) -> Value {
    if raw.is_empty() {
        return json!({});
    }
    match serde_json::from_slice::<Value>(raw) {
        Ok(v) if v.is_object() => v,
        _ => json!({}),
    }
}

fn api(app: &Arc<state::App>, path: &str, body: &Value) -> Resp {
    let p = current_paths();
    let ok_msg = |msg: &str| Resp::json(&json!({"ok": true, "message": msg}), 200);
    let lifecycle = |res: (bool, String)| Resp::json(&json!({"ok": res.0, "message": res.1}), 200);
    match path {
        // ------------------------------- жизненный цикл сервера (партия 3)
        "/api/start" => lifecycle(server::start_server(app, &p)),
        "/api/stop" => lifecycle(server::stop_server(app, &p, 20, 5)),
        "/api/launch" => lifecycle(config::launch_config(app, &p, body)),
        // горячая смена модели без рестарта и выгрузка модели из памяти
        // (движок сам: POST /v1/load и /v1/unload, docs/api.md)
        "/api/switch" => lifecycle(server::control_model(
            &p,
            body.get("file").and_then(|v| v.as_str()),
            false,
        )),
        "/api/unload" => lifecycle(server::control_model(&p, None, true)),
        "/api/delete" => {
            let file = body.get("file").and_then(|v| v.as_str()).unwrap_or("").to_string();
            lifecycle(config::delete_model(app, &p, &file))
        }
        "/api/net" => Resp::json(&config::net_action(app, &p, body), 200),
        "/api/open-interface" => {
            // кнопка «Интерфейс Basalt» (главная): URL вычисляется на сервере
            // и открывается сам (в Python — webbrowser.open)
            let url = server::basalt_url(&p);
            if !proc::health_ok(&url, Duration::from_millis(1500), "") {
                Resp::json(
                    &json!({"ok": false, "message": "Сервер не запущен — интерфейс Basalt недоступен"}),
                    200,
                )
            } else if crate::window::open_browser(&url) {
                ok_msg("Открываю интерфейс Basalt в браузере")
            } else {
                Resp::json(&json!({"ok": false, "message": "Не удалось открыть браузер"}), 200)
            }
        }
        "/api/open-folder" => {
            // «Открыть папку» в разделе «Модели»: разворачиваем только ту папку,
            // которую знает сама панель, — запрос не должен превращаться
            // в открывалку произвольных путей
            let which = body.get("which").and_then(|v| v.as_str()).unwrap_or("models");
            let dir = match which {
                "models" => &p.models,
                "engine" => &p.engine,
                _ => {
                    return Resp::json(&json!({"ok": false, "message": "Неизвестная папка"}), 200);
                }
            };
            if !dir.is_dir() {
                Resp::json(
                    &json!({"ok": false, "message": format!("Папка {} ещё не создана", dir.display())}),
                    200,
                )
            } else if window::open_browser(&dir.display().to_string()) {
                ok_msg("Папка открыта в файловом менеджере")
            } else {
                Resp::json(
                    &json!({"ok": false, "message": format!("Не удалось открыть папку — откройте вручную: {}", dir.display())}),
                    200,
                )
            }
        }
        // ------------------------------- загрузчик моделей и проверка паков (партия 4)
        "/api/download" => {
            let file = body.get("file").and_then(|v| v.as_str()).unwrap_or("").to_string();
            lifecycle(dl::start_download(app, &file))
        }
        "/api/pause-download" => {
            // пауза одной закачки (file): скачанное остаётся на диске,
            // «Скачать» продолжит с того же места (Range)
            let file = body.get("file").and_then(|v| v.as_str()).unwrap_or("").to_string();
            lifecycle(dl::pause_download(app, &file))
        }
        "/api/stop-download" | "/api/cancel-download" => {
            // одну закачку (file) или все сразу; cancel-download — имя того же
            // действия из Python-панели, оно осталось в списке маршрутов API
            // (см. раздел «API» руководств разработчика)
            let raw = body.get("file").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
            lifecycle(dl::stop_download(app, raw))
        }
        "/api/models-check" => lifecycle(dl::models_update_start(app)),
        "/api/catalog-add" => {
            // «Добавить» в списке обнаруженных community-паков
            let repo = body.get("repo").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let file = body.get("file").and_then(|v| v.as_str()).unwrap_or("").to_string();
            lifecycle(dl::catalog_add(app, &p, &repo, &file))
        }
        "/api/update-check" => {
            // проверка обновлений движка (партия 5): force — мимо кэша
            let force = body.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
            Resp::json(&update::check_route(app, force), 200)
        }
        // ------------------------------- хранилище версий (партия 5b)
        "/api/versions" => {
            // список релизов форка для карточки «Версии движка» (кэш 6 часов,
            // force — обновить принудительно); store — что уже лежит на диске
            let force = body.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
            let gf = fork::gpu_fork(&p, &settings::load(&p.settings), false);
            let (available, err) = match versions::available(&p, &gf, force) {
                Ok(t) => (t, None),
                Err(e) => (Vec::new(), Some(format!("GitHub недоступен: {e}"))),
            };
            let store = versions::store_list(&p, &gf);
            let message = match &err {
                Some(e) => e.clone(),
                None => format!("Версий на диске: {}", store.len()),
            };
            Resp::json(&json!({"ok": err.is_none(), "message": message,
                               "store": store, "available": available}), 200)
        }
        "/api/version-delete" => {
            let tag = body.get("tag").and_then(|v| v.as_str()).unwrap_or("");
            lifecycle(versions::delete_version(app, tag))
        }
        "/api/version-delete-all" => {
            let gf = fork::gpu_fork(&p, &settings::load(&p.settings), false);
            lifecycle(versions::delete_all_versions(app, &gf))
        }
        "/api/version-switch" => {
            // переключение на версию: архив есть — откат, нет — скачайте и
            // переключите (под-партия 5c)
            let tag = body.get("tag").and_then(|v| v.as_str()).unwrap_or("");
            lifecycle(versions::start_version_switch(app, tag))
        }
        "/api/update" => {
            // обновление/установка движка последним проверенным релизом (5c)
            lifecycle(update::start_update(app))
        }
        // ------------------------------- обновление самой панели (партия 5d)
        "/api/manager-update-check" => {
            // ответ по форме похож на /api/update-check, чтобы карточки в
            // настройках читались одинаково
            let force = body.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
            Resp::json(&manager::check_route(app, force), 200)
        }
        "/api/manager-update" => lifecycle(manager::start_update(app)),
        "/api/manager-update-apply" => lifecycle(manager::apply(app)),
        "/api/manager-auto-update-check" => {
            let on = body.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
            settings::save(&p.settings, &[("manager_update_check", json!(on))]);
            let msg = if on {
                "Проверку обновлений панели при запуске включили"
            } else {
                "Проверку обновлений панели при запуске выключили"
            };
            Resp::json(&json!({"ok": true, "message": msg}), 200)
        }
        // ------------------------------- пути и перенос моделей (партия 5e)
        "/api/paths" => lifecycle(paths::save_paths(body)),
        "/api/move-models" => {
            let dir = body
                .get("dir")
                .filter(|v| !v.is_null())
                .map(paths::body_str)
                .unwrap_or_default();
            let remove_old = body.get("remove_old").and_then(|v| v.as_bool()).unwrap_or(false);
            lifecycle(paths::start_move_models(app, &dir, remove_old))
        }
        // ------------------------------- конфиги клиентов (партия 6)
        "/api/clients" => {
            // app=<имя> — конфиг приложения; пустой/отсутствующий app — как у
            // Python: str(body.get("app") or "") → «Неизвестное приложение»
            let app = body.get("app").map(paths::body_str).unwrap_or_default();
            let target = body
                .get("target")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());
            lifecycle(clients::write(&app, target.as_deref(), &p))
        }
        "/api/clients-preview" => {
            // что будет записано в конфиг приложения (адрес, модели, контекст) —
            // ничего не пишет
            let app = body.get("app").map(paths::body_str).unwrap_or_default();
            let target = body
                .get("target")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());
            Resp::json(&clients::preview(&app, target.as_deref(), &p), 200)
        }
        "/api/client-delete" => {
            let app = body.get("app").map(paths::body_str).unwrap_or_default();
            lifecycle(clients::delete(&app))
        }
        "/api/client-auto" => {
            // автоперегенерация конфигов клиентов (настройка «client_auto»):
            // обновляет уже записанные конфиги на события, меняющие состояние
            // сервера; для неподключённых приложений ничего не создаётся
            let on = body.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
            settings::save(&p.settings, &[("client_auto", json!(on))]);
            let msg = if on {
                "Автоперегенерация конфигов клиентов включена"
            } else {
                "Автоперегенерация конфигов клиентов выключена"
            };
            Resp::json(&json!({"ok": true, "message": msg}), 200)
        }
        // ------------------------------- ярлык в меню приложений (партия 6b)
        "/api/shortcut" => {
            let remove = body.get("remove").and_then(|v| v.as_bool()).unwrap_or(false);
            lifecycle(shortcut::install_desktop(remove, None))
        }
        // ------------------------------- установка user-локальной копии (партия 7)
        "/api/install-manager" => {
            let autostart = body.get("autostart").and_then(|v| v.as_bool()).unwrap_or(false);
            lifecycle(install::install_manager_api(autostart))
        }
        // ------------------------------- настройки и мелочи (партия 1)
        "/api/fork-skip" => {
            // «Пропустить» в баннере о видеокарте: предупреждение не мешает
            // экрану, но запуск остаётся заблокированным (fork-проверка)
            let gf = fork::gpu_fork(&p, &settings::load(&p.settings), true);
            fork::set_notice_skip(&p, &gf, true);
            ok_msg("Предупреждение скрыто")
        }
        "/api/fork-check" => {
            // принудительная повторная сверка: отметку снимаем — баннер должен
            // вернуться, если расхождение осталось
            let gf = fork::gpu_fork(&p, &settings::load(&p.settings), true);
            fork::set_notice_skip(&p, &gf, false);
            Resp::json(&json!({"ok": gf.get("ok").cloned().unwrap_or(json!(false)),
                               "fork": gf}), 200)
        }
        "/api/clear-log" => match std::fs::remove_file(&p.log) {
            Ok(_) => ok_msg("Лог очищен"),
            Err(_) => ok_msg("Лог уже пуст"),
        },
        "/api/auto-update-check" => {
            let on = body.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
            settings::save(&p.settings, &[("auto_update_check", json!(on))]);
            let msg = if on {
                "Проверка обновлений при запуске включена"
            } else {
                "Проверка обновлений при запуске выключена"
            };
            Resp::json(&json!({"ok": true, "message": msg}), 200)
        }
        "/api/window-close" => {
            let mode = body.get("mode").and_then(|v| v.as_str()).unwrap_or("");
            if mode != "tray" && mode != "quit" {
                Resp::json(&json!({"ok": false, "message": format!("Неизвестный режим закрытия окна: {mode}")}), 200)
            } else {
                settings::save(&p.settings, &[("window_close", json!(mode))]);
                let msg = if mode == "tray" {
                    "При закрытии окна программа сворачивается в трей"
                } else {
                    "При закрытии окна программа завершается"
                };
                Resp::json(&json!({"ok": true, "message": msg}), 200)
            }
        }
        // ------------------------------- нативное окно (W9)
        // показать нативное окно (Windows и Linux): вызывается, когда панель
        // уже запущена, а пользователь снова нажал ярлык (Python:
        // /api/show-window)
        "/api/show-window" => {
            if window::native() {
                window::show();
                Resp::json(&json!({"ok": true, "message": "Окно открыто"}), 200)
            } else {
                Resp::json(&json!({"ok": false, "message": "Нативное окно недоступно"}), 200)
            }
        }
        // маршрута нет ни в Rust, ни в Python — текст тот же, что у Python:
        // панель на своей стороне показывает его как ошибку, а не как «можно»
        other => Resp::json(
            &json!({"ok": false, "message": format!("Неизвестный маршрут: {other}")}),
            200,
        ),
    }
}

// ----------------------------------------------------------------  мелочи

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// `Date` в форме email.utils.formatdate(usegmt=True): `Wed, 18 Dec 2026 12:00:00 GMT`.
fn http_date(secs: i64) -> String {
    let (y, m, d) = civil_from_days(secs.div_euclid(86400));
    let weekday = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][secs.div_euclid(86400).rem_euclid(7) as usize];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!(
        "{weekday}, {d:02} {} {y} {:02}:{:02}:{:02} GMT",
        MONTHS[(m - 1) as usize],
        secs.rem_euclid(86400) / 3600,
        secs.rem_euclid(3600) / 60,
        secs.rem_euclid(60)
    )
}

/// Алгоритм разбора даты из гражданских дней (Ховард Юкенс, public domain).
fn civil_from_days(z0: i64) -> (i64, u32, u32) {
    let z = z0 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Значение `?lang=…`: неизвестный или отсутствующий язык → None
/// (Python: `lang_from_query`).
pub(crate) fn lang_from_query(target: &str) -> Option<String> {
    let query = target.split_once('?')?.1;
    for pair in query.split('&') {
        let (k, v) = match pair.split_once('=') {
            Some(kv) => kv,
            None => continue,
        };
        if percent_decode(k) == "lang" {
            let v = percent_decode(v);
            if settings::is_lang(&v) {
                return Some(v);
            }
            return None;
        }
    }
    None
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            // байты читаем, а не срезы строки: `%` может стоять и перед
            // байтом многобайтной последовательности
            b'%' if i + 2 < b.len() => match hex2(b[i + 1], b[i + 2]) {
                Some(n) => {
                    out.push(n);
                    i += 3;
                }
                None => {
                    out.push(b'%');
                    i += 1;
                }
            },
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn hex2(hi: u8, lo: u8) -> Option<u8> {
    let d = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    };
    Some(d(hi)? * 16 + d(lo)?)
}

pub fn bind(addr: SocketAddr) -> std::io::Result<TcpListener> {
    let listener = TcpListener::bind(addr)?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn дата_http_как_у_python() {
        // Ожидаемые строки получены `email.utils.formatdate(ts, usegmt=True)` —
        // тем же вызовом, что стоит в Python-панели (`self.date_time_string`).
        let vectors = [
            (0, "Thu, 01 Jan 1970 00:00:00 GMT"),
            (-1, "Wed, 31 Dec 1969 23:59:59 GMT"),
            (1, "Thu, 01 Jan 1970 00:00:01 GMT"),
            (59, "Thu, 01 Jan 1970 00:00:59 GMT"),
            (60, "Thu, 01 Jan 1970 00:01:00 GMT"),
            (3600, "Thu, 01 Jan 1970 01:00:00 GMT"),
            (86399, "Thu, 01 Jan 1970 23:59:59 GMT"),
            (1_765_929_600, "Wed, 17 Dec 2025 00:00:00 GMT"),
            (1_766_016_000, "Thu, 18 Dec 2025 00:00:00 GMT"),
            (1_797_552_000, "Fri, 18 Dec 2026 00:00:00 GMT"),
            (1_797_606_871, "Fri, 18 Dec 2026 15:14:31 GMT"),
            (2_000_000_000, "Wed, 18 May 2033 03:33:20 GMT"),
            (4_102_444_800, "Fri, 01 Jan 2100 00:00:00 GMT"),
        ];
        for (ts, want) in vectors {
            assert_eq!(http_date(ts), want, "метка времени {ts}");
        }
    }

    #[test]
    fn язык_из_запроса() {
        assert_eq!(lang_from_query("/api/state?lang=es").as_deref(), Some("es"));
        assert_eq!(lang_from_query("/?lang=zh&x=1").as_deref(), Some("zh"));
        assert_eq!(lang_from_query("/?lang=de"), None, "нет такого языка интерфейса");
        assert_eq!(lang_from_query("/"), None);
        assert_eq!(lang_from_query("/?lang=%65n").as_deref(), Some("en"), "процентное кодирование");
    }

    #[test]
    fn разбор_заголовков() {
        let (m, t, v, h) = parse_head("GET /api/state HTTP/1.1\r\nAccept-Encoding: gzip\r\nHost: x\r\n").unwrap();
        assert_eq!((m.as_str(), t.as_str(), v.as_str()), ("GET", "/api/state", "HTTP/1.1"));
        assert_eq!(header(&h, "accept-encoding"), Some("gzip"));
        assert_eq!(content_length(&h), None);
        assert!(keep_alive(&v, &h));
        assert!(!keep_alive("HTTP/1.0", &h));
        let (_, _, _, h2) = parse_head("POST / HTTP/1.1\r\nContent-Length: 12\r\nConnection: close\r\n").unwrap();
        assert_eq!(content_length(&h2), Some(12));
        assert!(!keep_alive("HTTP/1.1", &h2));
        assert!(parse_head("NOT HTTP").is_none(), "нет токена версии");
        assert!(parse_head("GET / 1.1").is_none(), "версия без HTTP/");
        assert!(parse_head("GET / x HTTP/1.1").is_none(), "лишний токен");
        assert!(parse_head("GET / HTTP/1.1\r\nкривая строка\r\n").is_none(), "заголовок без двоеточия");
    }

    #[test]
    fn тело_post_всегда_объект() {
        assert_eq!(parse_body(b""), json!({}));
        assert_eq!(parse_body(b"{\"mode\":\"quit\"}"), json!({"mode": "quit"}));
        assert_eq!(parse_body("не json".as_bytes()), json!({}));
        assert_eq!(parse_body(b"[1,2]"), json!({}), "массив вместо объекта — как пустой запрос");
    }
}
