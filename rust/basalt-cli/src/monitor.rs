//! `basalt monitor` — монитор сервера Basalt (зеркало `strata monitor`).
//!
//! * `basalt monitor` — TUI: виды обзор/сервер/запросы/железо/журнал/
//!   подключение, клавиши 1–6 и ←→, `l` — язык (ru/en), `?` — справка,
//!   `q` — выход (сервер продолжает работать:
//!   монитор его не запускал и не останавливал);
//! * `--once` — один снимок текстом (сырой режим не включается);
//! * `--output json` — снимок JSON'ом;
//! * не-интерактивный stdout (пайп) — автоматически снимок текстом.
//!
//! Данные — те же, что у панели: железо через hw.rs (nvidia-smi/procfs),
//! метрики движка через proc::engine_metrics (/metrics), журнал — server.log.
//!
//! TUI-модуль объявлен в main.rs (корень): у некорневого файла вложенный
//! `mod` ищется в каталоге с именем этого файла, а не рядом.

use crate::{args, env::Env, i18n::tr, out};
use basalt_manager_panel::{clients, hw, models, proc, state};
use serde_json::{json, Value};
use std::io::IsTerminal;
use std::time::Duration;

const VALUE_FLAGS: &[&str] = &["url", "output", "view"];

pub fn help(lang: &str) -> String {
    let t = |ru: &str, en: &str| -> String { tr(lang, ru, en).to_string() };
    format!(
        "usage: basalt monitor [--url URL] [--view V] [--once] [--output human|json]\n\
         \n\
         {tui}\n\
         {f}{once}\n\
         {f}{url}\n\
         {f}{view}\n\
         {f}{out}\n\
         \n\
         {keys}",
        tui = t("Терминальный монитор: железо, показатели движка и сервер в одном\n\
         \x20          экране; обновляется каждую секунду.",
                "The terminal monitor: hardware, engine metrics and the server on one\n\
         \x20          screen, refreshed every second."),
        f = "  ",
        once = t("--once             один снимок текстом и выход (для скриптов)",
                 "--once             one text snapshot and exit (for scripts)"),
        url = t("--url URL            чужой сервер (по умолчанию — адрес этого ПК)",
                "--url URL            a remote server (default: this PC's address)"),
        view = t("--view V             вид при открытии: overview, serving, requests,\n\
         \x20                             hardware, logs, connect",
                 "--view V             starting view: overview, serving, requests,\n\
         \x20                             hardware, logs, connect"),
        out = t("--output FORMAT      human (TUI или снимок) или json (снимок)",
                "--output FORMAT      human (TUI or snapshot) or json (snapshot)"),
        keys = t("Клавиши TUI: 1–6 — виды, ←/→ — переключение, l — язык (ru/en),\n\
         \x20          ? — справка, q или Esc — выход (сервер продолжает работать).",
                 "TUI keys: 1–6 — views, ←/→ — switch, l — language (en/ru),\n\
         \x20          ? — help, q or Esc — quit (the server keeps running)."),
    )
}

/// Снимок состояния для TUI и снимка-текста.
pub struct Snapshot {
    pub url: String,
    pub running: bool,
    pub model: Option<String>,
    pub cpu: f64,
    pub cpu_model: String,
    pub cpu_count: usize,
    pub ram_total: u64,
    pub ram_free: u64,
    pub gpu_name: Option<String>,
    pub gpu_util: Option<f64>,
    pub gpu_mem_total: Option<u64>,
    pub gpu_mem_used: Option<u64>,
    pub gpu_temp: Option<f64>,
    pub gpu_power: Option<f64>,
    pub disk_free: Option<u64>,
    pub os: String,
    pub kernel: String,
    pub lan_ip: Option<String>,
    pub mode: String,
    pub key_on: bool,
    pub metrics: Option<Value>,
    pub log_tail: String,
    pub clients: Vec<Value>,
}

/// Собрать снимок. `prev_cpu` — прошлый отсчёт ЦП для процента загрузки.
pub fn collect(env: &Env, url: &str, prev_cpu: Option<hw::CpuSnap>) -> (Snapshot, hw::CpuSnap) {
    let local = url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost");
    let (cpu, snap) = hw::cpu_percent(prev_cpu);
    let (ram_total, ram_free) = hw::read_meminfo();
    let gpu = hw::gpu_info();
    let osi = hw::os_info();
    let net = env.net();
    let running = proc::health_ok(url, Duration::from_secs(1), "");
    let model = if local { models::running_model_file(&env.p) } else { None };
    let metrics = if local && running {
        Some(state::engine_stats(&env.p, &env.st))
    } else if running {
        // удалённый сервер: /metrics напрямую (ключ — BASALT_API_KEY)
        let bearer = std::env::var("BASALT_API_KEY").ok();
        proc::http_get(&format!("{url}/metrics"), Duration::from_secs(3), bearer.as_deref())
            .and_then(|body| serde_json::from_str::<Value>(&body).ok())
            .map(|m| {
                json!({
                    "ok": true,
                    "tok_s": m.get("live").and_then(|l| l.get("tok_s")).cloned().unwrap_or(Value::Null),
                    "prefill_tok_s": m.get("live").and_then(|l| l.get("prefill_tok_s_mean")).cloned().unwrap_or(Value::Null),
                    "requests": m.get("totals").and_then(|t| t.get("requests")).cloned().unwrap_or(Value::Null),
                })
            })
    } else {
        None
    };
    let s = Snapshot {
        url: url.to_string(),
        running,
        model,
        cpu,
        cpu_model: hw::cpu_model(),
        cpu_count: hw::cpu_count(),
        ram_total,
        ram_free,
        gpu_name: gpu.name,
        gpu_util: gpu.util,
        gpu_mem_total: gpu.mem_total,
        gpu_mem_used: gpu.mem_used,
        gpu_temp: gpu.temp_c,
        gpu_power: gpu.power_w,
        disk_free: hw::disk_free(&env.p.models),
        os: osi.get("os").and_then(|v| v.as_str()).unwrap_or("—").to_string(),
        kernel: osi.get("kernel").and_then(|v| v.as_str()).unwrap_or("—").to_string(),
        lan_ip: hw::lan_ip(),
        mode: net.mode.clone(),
        key_on: !net.key.is_empty(),
        metrics,
        log_tail: state::log_tail_lines(&env.p.log, 18),
        clients: clients::state(&env.st),
    };
    let _ = local;
    (s, snap)
}

pub fn run(env: &Env, argv: &[String]) -> i32 {
    let a = args::Args::parse(argv, VALUE_FLAGS);
    if a.has("help") || a.has("h") {
        print!("{}", help(&env.lang));
        return 0;
    }
    let unknown = a.unknown_flags(&["url", "output", "view", "once", "help", "h"]);
    if !unknown.is_empty() {
        out::err(&format!(
            "basalt monitor: неизвестный флаг {} — см. `basalt monitor --help`",
            unknown.join(", ")
        ));
        return 2;
    }
    let output = a.value("output").unwrap_or("human");
    if output != "human" && output != "json" {
        out::err("basalt monitor: --output: ожидается human или json");
        return 2;
    }
    let view = a.value("view").unwrap_or("overview");
    let url = a
        .value("url")
        .map(str::to_string)
        .unwrap_or_else(|| env.url());

    if output == "json" {
        let (s, _) = collect(env, &url, None);
        out::json(&json!({
            "url": s.url,
            "running": s.running,
            "model": s.model,
            "cpu_percent": round1(s.cpu),
            "ram": {"total": s.ram_total, "free": s.ram_free},
            "gpu": {"name": s.gpu_name, "util": s.gpu_util, "mem_total": s.gpu_mem_total, "mem_used": s.gpu_mem_used, "temp_c": s.gpu_temp, "power_w": s.gpu_power},
            "disk_free": s.disk_free,
            "os": s.os,
            "kernel": s.kernel,
            "metrics": s.metrics.unwrap_or_else(|| json!({"ok": false})),
        }));
        return 0;
    }

    // TUI — только в интерактивном терминале и не --once
    let interactive = std::io::stdout().is_terminal() && !a.has("once");
    if interactive {
        return match crate::monitor_tui::run(env, &url, view, false) {
            Ok(code) => code,
            Err(e) => {
                // сырой режим не удался (нет терминала) — печатаем снимок текстом
                out::err(&format!("монитор: {e} — печатаю снимок"));
                snapshot_view(env, &url, view)
            }
        };
    }
    snapshot_view(env, &url, view)
}

/// Снимок текстом (--once и фолбэк без сырого режима): та же раскладка, что
/// у TUI для запрошенного вида, но без цветов.
fn snapshot_view(env: &Env, url: &str, view: &str) -> i32 {
    let (s, _) = collect(env, url, None);
    let lang = env.lang.as_str();
    for l in crate::monitor_tui::plain_lines(&s, view, lang, 100) {
        out::msg(&l);
    }
    0
}

pub fn gib(bytes: u64) -> f64 {
    bytes as f64 / 1_073_741_824.0
}

pub fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}