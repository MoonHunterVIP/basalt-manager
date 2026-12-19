//! Партия 0: spike — сколько ОЗУ и времени нужно Rust-панели на самом деле.
//!
//! Здесь намеренно нет ни одной зависимости и всей будущей логики: только
//! HTTP/1.1 keep-alive, одна страница из `include_str!` и `/api/state`.
//! Цель — измерить пол по памяти и запуску и сравнить с `basalt-manager2.py`
//! (замеры Python — в docs/АУДИТ-RUST.md, раздел 1).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;

const PAGE: &str = include_str!("../assets/page-ru.html"); // ~155 КиБ, как ru-страница панели
const ICON: &str = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg'/%3E";

fn send(conn: &mut TcpStream, status: &str, ctype: &str, body: &[u8], keep_alive: bool) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nConnection: {}\r\nServer: BasaltManager/spike\r\n\r\n",
        body.len(),
        if keep_alive { "keep-alive" } else { "close" }
    );
    let _ = conn.write_all(head.as_bytes());
    let _ = conn.write_all(body);
    let _ = conn.flush();
}

fn handle(mut conn: TcpStream, served: &AtomicUsize) {
    let mut reader = BufReader::new(conn.try_clone().unwrap());
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return; // клиент закрыл соединение
        }
        let mut parts = line.split_whitespace();
        let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
            return;
        };
        // съедаем заголовки, помня Content-Length и Connection
        let mut clen = 0usize;
        let mut keep = true;
        loop {
            let mut h = String::new();
            let n = reader.read_line(&mut h).unwrap_or(0);
            if n == 0 {
                return;
            }
            if h == "\r\n" || h == "\n" {
                break;
            }
            let (k, v) = h.split_once(':').unwrap_or(("", ""));
            match k.trim().to_ascii_lowercase().as_str() {
                "content-length" => clen = v.trim().parse().unwrap_or(0),
                "connection" => keep = !v.trim().eq_ignore_ascii_case("close"),
                _ => {}
            }
        }
        if clen > 0 {
            let mut junk = vec![0u8; clen];
            let _ = reader.read_exact(&mut junk);
        }
        let path = target.split('?').next().unwrap_or("/").to_string();
        let keep_alive = keep;
        if method == "GET" && (path == "/" || path == "/index.html") {
            served.fetch_add(1, Ordering::Relaxed);
            send(&mut conn, "200 OK", "text/html; charset=utf-8", PAGE.as_bytes(), keep_alive);
        } else if path == "/api/state" {
            // форма как у настоящего снимка: тот же набор верхнеуровневых ключей
            let body = "{\"server\":{\"running\":false,\"pid\":null},\"net\":{\"mode\":\"local\",\
                        \"port\":8080,\"key\":false},\"hw\":{\"cpu_pct\":3.0,\"ram_used_mib\":52000,\
                        \"ram_total_mib\":61000,\"vram_used_mib\":11000},\"models\":[],\"downloads\":[],\
                        \"update\":{\"latest\":null},\"fork\":{\"state\":\"ok\",\"fork\":\"ada\"},\
                        \"clients\":[],\"log_tail\":[],\"lang\":\"ru\"}";
            send(&mut conn, "200 OK", "application/json; charset=utf-8", body.as_bytes(), keep_alive);
        } else if path == "/icon.svg" {
            send(&mut conn, "200 OK", "image/svg+xml", ICON.as_bytes(), keep_alive);
        } else {
            send(&mut conn, "404 Not Found", "text/plain; charset=utf-8", b"Not found", keep_alive);
        }
        if !keep_alive {
            return;
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut port = 8097usize;
    let mut bind = "127.0.0.1".to_string();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--port" if i + 1 < args.len() => {
                port = args[i + 1].parse().unwrap_or(8097);
                i += 1;
            }
            "--bind" if i + 1 < args.len() => {
                bind = args[i + 1].clone();
                i += 1;
            }
            _ => {}
        }
        i += 1;
    }
    let listener = TcpListener::bind(format!("{bind}:{port}")).expect("порт занят");
    println!("spike: http://{bind}:{port}");
    let served = Arc::new(AtomicUsize::new(0));
    for conn in listener.incoming() {
        match conn {
            Ok(c) => {
                let s = Arc::clone(&served);
                // ровно как в планере: на соединение — поток (Python тут ThreadingHTTPServer)
                thread::Builder::new()
                    .stack_size(256 * 1024)
                    .spawn(move || handle(c, &s))
                    .unwrap();
            }
            Err(_) => continue,
        }
    }
}
