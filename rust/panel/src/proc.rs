//! Процессы сервера и короткие сетевые проверки.
//!
//! Порт `pidfile_pid`, `pid_alive`, `adopted_server_pids`, `_gpu_engine_mib`,
//! `engine_metrics` и `ping`. HTTP — руками по `TcpStream`: панель делает два
//! запроса к loopback, HTTP-клиент с TLS для этого не нужен (см. раздел 6
//! аудита), а задержку держаем под контролем таймаутами сокета.

use crate::{hw, paths, settings};
use serde_json::Value;
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Команда без окна терминала (Windows: `CREATE_NO_WINDOW`). Панель собрана с
/// GUI-подсистемой (`windows_subsystem`, Python: PyInstaller `--noconsole`) и
/// своей консоли не имеет, поэтому каждый консольный дочерний процесс
/// (nvidia-smi, typeperf, powershell, taskkill, cmd, uv) Windows без этого
/// флага открывает в НОВОМ видимом окне — «мелькающий терминал» на каждом
/// опросе состояния. `CREATE_NO_WINDOW` создаёт процесс вообще без консоли;
/// на не-Windows команда возвращается как есть. Python: `_no_console`.
pub fn cmd(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut c = Command::new(program);
        c.creation_flags(CREATE_NO_WINDOW);
        c
    }
    #[cfg(not(windows))]
    {
        Command::new(program)
    }
}

// ------------------------------------------------------------------  PID-ы

#[cfg(unix)]
extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
    fn waitpid(pid: i32, status: *mut i32, options: i32) -> i32;
}

/// Жив ли процесс (Python: `pid_alive`).
///
/// Unix: `kill(pid, 0)`. Windows: так делать НЕЛЬЗЯ — `os.kill`/`kill` там
/// убивает процесс; спрашиваем ОС через OpenProcess + GetExitCodeProcess
/// (Python: `_win_pid_alive`) — партия W2.
#[cfg(unix)]
pub(crate) fn pid_alive(pid: i32) -> bool {
    pid > 0 && unsafe { kill(pid, 0) } == 0
}

/// Жив ли процесс (Windows: OpenProcess + GetExitCodeProcess == STILL_ACTIVE,
/// Python: `_win_pid_alive` — kill(pid, 0) там убивает процесс).
#[cfg(windows)]
pub(crate) fn pid_alive(pid: i32) -> bool {
    crate::win::pid_alive(pid)
}

/// Подбирает зомби собственного ребёнка: после kill `kill(pid, 0)` всё ещё
/// считает процесс живым, и без waitpid остановка висела бы до таймаута.
/// На Windows зомби нет (процессы закрываются сами) — no-op.
#[cfg(unix)]
pub(crate) fn reap(pid: i32) {
    let mut status = 0i32;
    // WNOHANG = 1; чужой ребёнок возвращает ошибку — это нормально
    unsafe { waitpid(pid, &mut status, 1) };
}

#[cfg(windows)]
pub(crate) fn reap(_pid: i32) {}

/// Одиночный посыл сигнала процессу (без проверок — они в `server::safe_kill`).
/// Только Unix: на Windows сигналов нет, остановка — taskkill /F /T (партия W2).
#[cfg(unix)]
pub(crate) fn send_signal(pid: i32, sig: i32) -> bool {
    pid > 0 && unsafe { kill(pid, sig) } == 0
}

/// PID, записанный менеджером при собственном запуске (если процесс ещё жив).
pub fn pidfile_pid(pidfile: &Path) -> Option<i32> {
    let txt = fs::read_to_string(pidfile).ok()?;
    let pid: i32 = txt.trim().parse().ok()?;
    reap(pid);
    if pid_alive(pid) {
        Some(pid)
    } else {
        None
    }
}

/// Командная строка процесса из /proc («» — процесс умер или не читается).
#[cfg(unix)]
fn cmdline(pid: i32) -> String {
    match fs::read(format!("/proc/{pid}/cmdline")) {
        Ok(b) => String::from_utf8_lossy(&b).replace('\0', " "),
        Err(_) => String::new(),
    }
}

/// Процессы сервера, запущенные извне (терминал, run.sh): обёртка
/// (`python -m serve.server`) идёт первой, затем движок (`bin/basalt --serve`).
/// Unix — обход /proc; Windows — powershell Get-CimInstance Win32_Process
/// (Python: `_server_cmdline_pids` ветки IS_WIN; PowerShell может отсутствовать —
/// тогда пусто, как Python при исключении).
pub(crate) fn server_cmdline_pids(p: &paths::Paths) -> Vec<i32> {
    let me = std::process::id() as i32;
    let basalt_s = p.engine.to_string_lossy().to_string();
    let mut wraps: Vec<i32> = Vec::new();
    let mut engs: Vec<i32> = Vec::new();

    #[cfg(unix)]
    {
        let bin = p.bin.join("basalt").to_string_lossy().to_string();
        let rd = match fs::read_dir("/proc") {
            Ok(rd) => rd,
            Err(_) => return Vec::new(),
        };
        for entry in rd.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let Ok(pid) = name.parse::<i32>() else { continue };
            if pid == me {
                continue;
            }
            let cmd = cmdline(pid);
            if cmd.is_empty() || cmd.contains("basalt-manager") || !cmd.contains(&basalt_s) {
                continue;
            }
            if cmd.contains("serve.server") {
                wraps.push(pid);
            } else if cmd.contains(&bin) && (cmd.contains("--serve") || cmd.contains("--model")) {
                engs.push(pid);
            }
        }
    }

    #[cfg(windows)]
    {
        // Python: строка запроса интерполирует путь движка как есть — так же и здесь
        let ps = format!(
            "Get-CimInstance Win32_Process | Where-Object {{ $_.CommandLine -and \
             $_.CommandLine -like '*{basalt_s}*' -and $_.ProcessId -ne {me} }} | \
             ForEach-Object {{ \"$($_.ProcessId)|$($_.Name)|$($_.CommandLine)\" }}"
        );
        // таймаут 10 с, как у Python; ошибки глотаем (PowerShell может отсутствовать)
        let txt = run_stdout("powershell", &["-NoProfile", "-Command", &ps], Duration::from_secs(10));
        for line in txt.lines() {
            let parts: Vec<&str> = line.splitn(3, '|').collect();
            if parts.len() < 3 || !parts[0].chars().all(|c| c.is_ascii_digit()) || parts[0].is_empty() {
                continue;
            }
            let Ok(pid) = parts[0].parse::<i32>() else { continue };
            let (pname, cmd) = (parts[1], parts[2]);
            if cmd.contains("basalt-manager") {
                continue;
            }
            if cmd.contains("serve.server") {
                wraps.push(pid);
            } else if pname.to_lowercase() == "basalt.exe"
                && (cmd.contains("--serve") || cmd.contains("--model"))
            {
                engs.push(pid);
            }
        }
    }

    wraps.extend(engs);
    wraps
}

/// Запуск команды с захватом stdout и таймаутом; при любой ошибке или
/// таймауте — пустая строка (Python: `_run` — глотает исключения и возвращает
/// ""; stdout декодируется с заменой, как errors="replace"). Для выводов,
/// которые гарантированно малы (nvidia-smi, typeperf — сотни байт): буфер
/// пайпа не переполнится, пока процесс жив.
pub(crate) fn run_stdout(program: &str, args: &[&str], timeout: Duration) -> String {
    let mut child = match cmd(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return String::new(),
    };
    let out = child.stdout.take();
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return String::new();
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => return String::new(),
        }
    }
    let mut bytes = Vec::new();
    if let Some(mut o) = out {
        let _ = o.read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// PID-ы внешних серверов, кэш 5 секунд (UI опрашивает состояние каждые 2 с).
fn adopt_cache() -> &'static Mutex<(f64, Vec<i32>)> {
    static C: OnceLock<Mutex<(f64, Vec<i32>)>> = OnceLock::new();
    C.get_or_init(|| Mutex::new((0.0, Vec::new())))
}

pub fn adopted_server_pids(p: &paths::Paths) -> Vec<i32> {
    let now = hw::now_s();
    let mut c = adopt_cache().lock().unwrap_or_else(|e| e.into_inner());
    if c.0 != 0.0 && now - c.0 < 5.0 {
        c.1.retain(|pid| pid_alive(*pid));
        return c.1.clone();
    }
    c.0 = now;
    c.1 = server_cmdline_pids(p);
    c.1.retain(|pid| pid_alive(*pid));
    c.1.clone()
}

/// PID сервера: свой (PIDFILE), иначе внешний (терминал/run.sh).
pub fn server_pid(p: &paths::Paths) -> Option<i32> {
    if let Some(pid) = pidfile_pid(&p.pidfile) {
        return Some(pid);
    }
    let _ = fs::remove_file(&p.pidfile);
    adopted_server_pids(p).into_iter().next()
}

/// PID сервера для меню трея (оно строится в message-лупе): свой pidfile —
/// быстрое чтение; внешний — из кэша, БЕЗ синхронного обновления. Обновление
/// кэша запускает powershell (до 10 с) — в лупе трея его делать нельзя (ПКМ
/// замер бы на это время). Кэш держит тёплым воркер снимков состояния: он
/// зовёт server_pid() на каждой сборке (~раз в 2 с). До первого снимка
/// внешний-сервер может не показаться — на следующем клике покажется.
pub(crate) fn server_pid_cached(p: &paths::Paths) -> Option<i32> {
    if let Some(pid) = pidfile_pid(&p.pidfile) {
        return Some(pid);
    }
    let c = adopt_cache().lock().unwrap_or_else(|e| e.into_inner());
    c.1.iter().copied().find(|pid| pid_alive(*pid))
}

// ------------------------------------------------------------------  HTTP

fn split_url(url: &str) -> Option<(String, u16, String)> {
    let rest = url.strip_prefix("http://").unwrap_or(url);
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse::<u16>().ok()?),
        None => (hostport.to_string(), 80),
    };
    Some((host, port, if path.is_empty() { "/".to_string() } else { path.to_string() }))
}

/// Запрос с таймаутом; None — соединение или ответ не получены (как `ping`),
/// или ответ не 200 (как `urlopen`, который на ошибке бросает исключение).
fn request(
    method: &str,
    url: &str,
    body: Option<&str>,
    ctype: Option<&str>,
    bearer: Option<&str>,
    timeout: Duration,
) -> Option<String> {
    let (host, port, path) = split_url(url)?;
    let addr: SocketAddr = (host.as_str(), port).to_socket_addrs().ok()?.next()?;
    let mut sock = TcpStream::connect_timeout(&addr, timeout).ok()?;
    let _ = sock.set_read_timeout(Some(timeout));
    let _ = sock.set_write_timeout(Some(timeout));

    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}:{port}\r\nUser-Agent: basalt-manager\r\n\
         Accept: */*\r\nConnection: close\r\n"
    );
    if let Some(t) = bearer {
        req.push_str(&format!("Authorization: Bearer {t}\r\n"));
    }
    let body_bytes = body.map(|b| b.as_bytes().to_vec()).unwrap_or_default();
    if body.is_some() {
        req.push_str(&format!(
            "Content-Type: {}\r\nContent-Length: {}\r\n",
            ctype.unwrap_or("application/json"),
            body_bytes.len()
        ));
    }
    req.push_str("\r\n");

    sock.write_all(req.as_bytes()).ok()?;
    if !body_bytes.is_empty() {
        sock.write_all(&body_bytes).ok()?;
    }
    let mut raw = Vec::with_capacity(16 * 1024);
    let mut buf = [0u8; 8192];
    loop {
        match sock.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if raw.len() > 4 << 20 {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    let head_end = find_bytes(&raw, b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&raw[..head_end]).to_string();
    let status_ok = head
        .lines()
        .next()
        .map(|l| l.split_whitespace().nth(1) == Some("200"))
        .unwrap_or(false);
    if !status_ok {
        return None;
    }
    let body = &raw[head_end + 4..];
    let chunked = head.lines().any(|l| {
        let l = l.to_ascii_lowercase().replace(' ', "");
        l.starts_with("transfer-encoding:") && l.contains("chunked")
    });
    let body = if chunked { dechunk(body)? } else { body.to_vec() };
    Some(String::from_utf8_lossy(&body).to_string())
}

/// GET с таймаутом (аналог `urllib.request.urlopen` + `ping`).
pub fn http_get(url: &str, timeout: Duration, bearer: Option<&str>) -> Option<String> {
    request("GET", url, None, None, bearer, timeout)
}

/// POST короткого JSON (используется для `POST /api/show-window` работающему
/// экземпляру панели).
pub fn http_post_json(url: &str, body: &str, timeout: Duration) -> Option<String> {
    request(
        "POST",
        url,
        Some(body),
        Some("application/json"),
        None,
        timeout,
    )
}

/// POST JSON с Authorization: Bearer (терминал `basalt connect --check`:
/// сервер может работать с ключом). Только http — как и остальной request().
pub fn http_post_json_auth(
    url: &str,
    body: &str,
    bearer: Option<&str>,
    timeout: Duration,
) -> Option<String> {
    request("POST", url, Some(body), Some("application/json"), bearer, timeout)
}

fn dechunk(mut body: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let end = find_bytes(body, b"\r\n")?;
        let size = usize::from_str_radix(
            std::str::from_utf8(&body[..end]).ok()?.trim().split(';').next()?,
            16,
        )
        .ok()?;
        if size == 0 {
            return Some(out);
        }
        body = body.get(end + 2..)?;
        out.extend_from_slice(body.get(..size)?);
        body = body.get(size + 2..)?;
    }
}

fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Жив ли сервер (то же, что `ping(f"{basalt_url()}/health")`).
pub fn health_ok(url: &str, timeout: Duration, key: &str) -> bool {
    let bearer = if key.is_empty() { None } else { Some(key) };
    http_get(&format!("{url}/health"), timeout, bearer).is_some()
}

// --------------------------------------------------------------  метрики

fn metrics_cache() -> &'static Mutex<(f64, Option<Value>)> {
    static C: OnceLock<Mutex<(f64, Option<Value>)>> = OnceLock::new();
    C.get_or_init(|| Mutex::new((0.0, None)))
}

/// Прямой read-only запрос /metrics; при ошибке — None (кэш 1.5 с).
pub fn engine_metrics(p: &paths::Paths, st: &Value) -> Option<Value> {
    // Пока запрос не закончен, остальные ждут его результат в очереди, а не
    // получают пустой кэш: интерфейс опрашивает /api/state и /api/metrics
    // одним тактом, а на занятом движке /metrics отвечает не мгновенно —
    // прежний singleflight в этот момент отдавал None, и блок «движок» мигал.
    static FETCH_QUEUE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let fresh = |max_age: f64| -> Option<Option<Value>> {
        let now = hw::now_s();
        let c = metrics_cache().lock().unwrap_or_else(|e| e.into_inner());
        (c.1.is_some() && now - c.0 < max_age).then(|| c.1.clone())
    };
    if let Some(cached) = fresh(1.5) {
        return cached;
    }
    let _q = FETCH_QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    // пока ждали очереди, кэш мог обновиться тем, кто был раньше нас
    if let Some(cached) = fresh(1.5) {
        return cached;
    }
    let net = settings::net_settings(st, &p.key);
    let url = format!("http://127.0.0.1:{}/metrics", net.port);
    let bearer = if net.key.is_empty() { None } else { Some(net.key.as_str()) };
    let data = http_get(&url, Duration::from_millis(3000), bearer)
        .and_then(|body| serde_json::from_str::<Value>(&body).ok());
    let mut c = metrics_cache().lock().unwrap_or_else(|e| e.into_inner());
    c.0 = hw::now_s();
    c.1 = data.clone();
    data
}

// -------------------------------------------------------  VRAM процесса

fn eng_cache() -> &'static Mutex<(f64, Option<i64>)> {
    static C: OnceLock<Mutex<(f64, Option<i64>)>> = OnceLock::new();
    C.get_or_init(|| Mutex::new((0.0, None)))
}

/// Сколько VRAM (MiB) занимает процесс сервера; кэш 30 секунд.
pub(crate) fn gpu_engine_mib(p: &paths::Paths) -> Option<i64> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static FETCHING: AtomicBool = AtomicBool::new(false);
    let now = hw::now_s();
    {
        let c = eng_cache().lock().unwrap_or_else(|e| e.into_inner());
        if c.0 != 0.0 && now - c.0 < 30.0 {
            return c.1;
        }
    }
    // singleflight: параллельный вызов не дублирует nvidia-smi — берёт старый кэш
    if FETCHING.swap(true, Ordering::SeqCst) {
        let c = eng_cache().lock().unwrap_or_else(|e| e.into_inner());
        return c.1;
    }
    let _g = hw::FetchGuard(&FETCHING);
    let mut val = None;
    // Поиск nvidia-smi — общий с hw.rs (Windows: стандартные пути + PATH через
    // ';'; Linux: PATH через ':'). Прежняя ветка резала PATH через ':' на всех
    // платформах и на Windows не находила утилиту — VRAM движка не показывалась.
    if let Some(exe) = hw::nvidia_smi() {
        // Таймаут обязателен: зависший драйвер может вечно держать nvidia-smi,
        // а gpu_engine_mib вызывается из воркера снимков состояния
        let txt = run_stdout(
            &exe.to_string_lossy(),
            &[
                "--query-compute-apps=pid,used_memory",
                "--format=csv,noheader,nounits",
            ],
            Duration::from_secs(5),
        );
        let mut rows: Vec<(i32, i64)> = Vec::new();
        for line in txt.trim().lines() {
            let parts: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
            if parts.len() >= 2 && !parts[0].is_empty() && parts[0].bytes().all(|b| b.is_ascii_digit()) {
                if let (Ok(pid), Ok(mib)) = (parts[0].parse::<i32>(), parts[1].parse::<f64>()) {
                    rows.push((pid, mib as i64));
                }
            }
        }
        if !rows.is_empty() {
            let mut mine: Vec<i32> = adopted_server_pids(p);
            if let Some(m) = pidfile_pid(&p.pidfile) {
                if !mine.contains(&m) {
                    mine.push(m);
                }
            }
            val = rows.iter().find(|(pid, _)| mine.contains(pid)).map(|(_, m)| *m);
            if val.is_none() && rows.len() == 1 {
                val = Some(rows[0].1);
            }
        }
    }
    let mut c = eng_cache().lock().unwrap_or_else(|e| e.into_inner());
    c.0 = hw::now_s();
    c.1 = val;
    val
}

