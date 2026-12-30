//! Параметры запуска, общие для `basalt serve` и `basalt launch`: контекст,
//! headroom в стиле Strata (резерв VRAM/ОЗУ + потоки), проверка kv/видения
//! и тело для `config::launch_config`.
//!
//! Поля тела — те же, что отправляет карточка «Запуск» панели (`js/launch.js`,
//! `launchParams()`): file, alias, max_context, kv, vram_reserve_mib,
//! ram_reserve_mib, pool_workers, vision.

use basalt_manager_panel::{config, hw};
use serde_json::{json, Value};

/// Контекст из строки: «32k», «128K», «1m» или число токенов.
/// 32k = 32768 токенов (те же шаги, что CTX_STEPS панели).
pub fn parse_context(s: &str) -> Result<i64, String> {
    let t = s.trim().to_lowercase();
    let (num, mult): (&str, i64) = if let Some(n) = t.strip_suffix('k') {
        (n, 1024)
    } else if let Some(n) = t.strip_suffix('m') {
        (n, 1_048_576)
    } else {
        (t.as_str(), 1)
    };
    let n: i64 = num.trim().parse().map_err(|_| {
        format!("контекст «{s}» — ожидается 32k, 64k, 128k, 256k, 512k, 1m или число токенов")
    })?;
    if n <= 0 || n > 1_048_576 {
        return Err(format!("контекст «{s}» — вне диапазона 1…1048576 токенов"));
    }
    Ok(n * mult)
}

/// Headroom запуска в стиле Strata: резерв VRAM/ОЗУ и число потоков ЦП.
/// `full` — «максимальная производительность»; `reserve` — «оставить место
/// другим» (shared). Формулы те же, что на страницах панели (reserveMib /
/// ramReserveMib / poolWorkers): VRAM full max(512 MiB, 5 %) / shared
/// max(1 GiB, 10 %); ОЗУ full max(2 GiB, 12.5 %) / shared max(4 GiB, 25 %);
/// потоки full — все ядра, shared — ядра минус max(2, 20 %).
/// Если объём VRAM/ОЗУ или число ядер неизвестны, соответствующий резерв — 0
/// (launch_config тогда возьмёт значения из конфига); значения ограничены
/// потолками валидации launch_config (VRAM 16384, ОЗУ 65536 MiB, потоки 4096).
pub struct Headroom {
    pub vram_reserve_mib: i64,
    pub ram_reserve_mib: i64,
    pub pool_workers: i64,
}

pub fn headroom(mode: &str) -> Result<Headroom, String> {
    let full = match mode {
        "full" => true,
        "reserve" => false,
        _ => return Err(format!("--vram: «{mode}» — ожидается full или reserve")),
    };
    let vram_mib = hw::gpu_info().mem_total.unwrap_or(0) / (1024 * 1024);
    let ram_mib = hw::read_meminfo().0 / (1024 * 1024);
    let cores = hw::cpu_count() as i64;

    let vram_reserve_mib = if vram_mib == 0 {
        0
    } else if full {
        (512_i64).max(((vram_mib as f64) * 0.05).round() as i64).min(16_384)
    } else {
        (1024_i64).max(((vram_mib as f64) * 0.10).round() as i64).min(16_384)
    };
    let ram_reserve_mib = if ram_mib == 0 {
        0
    } else if full {
        (2048_i64).max(((ram_mib as f64) * 0.125).round() as i64).min(65_536)
    } else {
        (4096_i64).max(((ram_mib as f64) * 0.25).round() as i64).min(65_536)
    };
    let pool_workers = if cores == 0 {
        0
    } else if full {
        cores.min(4096)
    } else {
        (cores - (2).max(((cores as f64) * 0.2).ceil() as i64)).max(1).min(4096)
    };
    Ok(Headroom { vram_reserve_mib, ram_reserve_mib, pool_workers })
}

/// Проверка значения `--kv` тем же списком, что у панели (config::is_kv).
pub fn check_kv(kv: &str) -> Result<(), String> {
    if config::is_kv(kv) {
        Ok(())
    } else {
        Err(format!(
            "--kv: «{kv}» — ожидается fp16, f32, int8, fp8, nvfp4, k8v4 или k8v5"
        ))
    }
}

/// Разбор `--vision on|off`.
pub fn parse_vision(s: &str) -> Result<bool, String> {
    match s.trim().to_lowercase().as_str() {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(format!("--vision: «{s}» — ожидается on или off")),
    }
}

/// Тело запуска для `config::launch_config`. Ключи ставятся только когда
/// пользователь их задал: отсутствие `vision` — «как у модели», отсутствие
/// `max_context` — «как в конфиге модели». Headroom ставится всегда (как
/// launchParams() панели): 0 — «не трогать конфиг» на стороне launch_config.
pub fn launch_body(
    file: &str,
    ctx: Option<i64>,
    kv: Option<&str>,
    vision: Option<bool>,
    hr: &Headroom,
    alias: Option<&str>,
) -> Value {
    let mut v = json!({
        "file": file,
        "vram_reserve_mib": hr.vram_reserve_mib,
        "ram_reserve_mib": hr.ram_reserve_mib,
        "pool_workers": hr.pool_workers,
    });
    if let Some(c) = ctx {
        v["max_context"] = json!(c);
    }
    if let Some(k) = kv {
        v["kv"] = json!(k);
    }
    if let Some(vis) = vision {
        v["vision"] = json!(vis);
    }
    if let Some(a) = alias {
        v["alias"] = json!(a);
    }
    v
}