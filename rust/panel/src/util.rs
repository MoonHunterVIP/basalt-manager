//! Мелкие общие помощники модулей панели крейта (ранее дублировались
//! в нескольких модулях одновременно).

use std::time::{SystemTime, UNIX_EPOCH};

/// Текущее время в секундах epoch (дробное).
pub(crate) fn now_f() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}
