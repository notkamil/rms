//! Runtime events contain only fixed labels and numeric diagnostics. Error text from
//! Google, SQLx, or HTTP may contain URLs, credential paths, or participant data.

use std::time::{SystemTime, UNIX_EPOCH};

pub fn event(level: &'static str, component: &'static str, name: &'static str) {
    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|elapsed| elapsed.as_millis() as u64);
    eprintln!(
        "{}",
        serde_json::json!({"timestamp_ms": timestamp_ms, "level": level, "component": component, "event": name})
    );
}

pub fn sheets_rate_limited(retry_after_seconds: u64) {
    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|elapsed| elapsed.as_millis() as u64);
    eprintln!(
        "{}",
        serde_json::json!({"timestamp_ms": timestamp_ms, "level": "warn", "component": "sheets", "event": "rate_limited", "retry_after_seconds": retry_after_seconds})
    );
}
