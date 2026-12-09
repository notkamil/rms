//! Process-wide pacing for the single service account used by both test spreadsheets.
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Read,
    Write,
}

#[derive(Clone, Copy)]
struct Config {
    read_interval: Duration,
    write_interval: Duration,
    file_interval: Duration,
}

fn env_rate(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| (1..=60).contains(value))
        .unwrap_or(default)
}

fn config() -> Config {
    static CONFIG: OnceLock<Config> = OnceLock::new();
    *CONFIG.get_or_init(|| Config {
        // The service account is one Sheets API user. Leave headroom for setup requests.
        read_interval: Duration::from_secs(60) / env_rate("SHEETS_READS_PER_MINUTE", 45) as u32,
        write_interval: Duration::from_secs(60) / env_rate("SHEETS_WRITES_PER_MINUTE", 45) as u32,
        file_interval: Duration::from_millis(
            std::env::var("SHEETS_MIN_FILE_INTERVAL_MS")
                .ok()
                .and_then(|value| value.parse::<u64>().ok())
                .filter(|value| (250..=60_000).contains(value))
                .unwrap_or(1_000),
        ),
    })
}

#[derive(Default)]
struct Gate {
    next_read: Option<Instant>,
    next_write: Option<Instant>,
    next_file: HashMap<String, Instant>,
    blocked_until: Option<Instant>,
    consecutive_429: u32,
    read_requests: u64,
    write_requests: u64,
    last_successful_request_at_ms: Option<i64>,
    last_429_at_ms: Option<i64>,
    rate_limited_requests: u64,
}

#[derive(serde::Serialize)]
pub struct Diagnostics {
    pub read_requests: u64,
    pub write_requests: u64,
    pub last_successful_request_at_ms: Option<i64>,
    pub last_429_at_ms: Option<i64>,
    pub rate_limited_requests: u64,
    pub retry_after_ms: u64,
}

pub fn diagnostics() -> Diagnostics {
    let state = gate().lock().expect("Sheets pacing mutex poisoned");
    Diagnostics {
        read_requests: state.read_requests,
        write_requests: state.write_requests,
        last_successful_request_at_ms: state.last_successful_request_at_ms,
        last_429_at_ms: state.last_429_at_ms,
        rate_limited_requests: state.rate_limited_requests,
        retry_after_ms: state
            .blocked_until
            .and_then(|until| until.checked_duration_since(Instant::now()))
            .map_or(0, |duration| duration.as_millis() as u64),
    }
}

fn gate() -> &'static Mutex<Gate> {
    static GATE: OnceLock<Mutex<Gate>> = OnceLock::new();
    GATE.get_or_init(|| Mutex::new(Gate::default()))
}

fn reserve(gate: &mut Gate, now: Instant, id: &str, kind: Kind, config: Config) -> Instant {
    let slot = match kind {
        Kind::Read => &mut gate.next_read,
        Kind::Write => &mut gate.next_write,
    };
    let at = now
        .max(slot.unwrap_or(now))
        .max(gate.next_file.get(id).copied().unwrap_or(now))
        .max(gate.blocked_until.unwrap_or(now));
    *slot = Some(
        at + match kind {
            Kind::Read => config.read_interval,
            Kind::Write => config.write_interval,
        },
    );
    gate.next_file
        .insert(id.to_owned(), at + config.file_interval);
    at
}

fn on_429(response: &reqwest::Response) {
    let retry_after = response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    let mut state = gate().lock().expect("Sheets pacing mutex poisoned");
    state.consecutive_429 = state.consecutive_429.saturating_add(1);
    state.rate_limited_requests = state.rate_limited_requests.saturating_add(1);
    let exponential = 2_u64.saturating_pow(state.consecutive_429.min(7));
    let seconds = retry_after.unwrap_or(exponential).clamp(1, 120);
    state.blocked_until = Some(Instant::now() + Duration::from_secs(seconds));
    state.last_429_at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|elapsed| elapsed.as_millis() as i64);
    crate::ops_logging::sheets_rate_limited(seconds);
}

pub async fn send(
    request: reqwest::RequestBuilder,
    spreadsheet_id: &str,
    kind: Kind,
    context: &str,
) -> Result<reqwest::Response, String> {
    // Reserve only when a request is ready to leave. An earlier reservation could
    // otherwise bunch up with others when a later 429 imposes a shared embargo.
    loop {
        let at = {
            let mut state = gate().lock().expect("Sheets pacing mutex poisoned");
            let now = Instant::now();
            let rate_at = match kind {
                Kind::Read => state.next_read.unwrap_or(now),
                Kind::Write => state.next_write.unwrap_or(now),
            };
            let at = now
                .max(rate_at)
                .max(state.next_file.get(spreadsheet_id).copied().unwrap_or(now))
                .max(state.blocked_until.unwrap_or(now));
            if at <= now {
                reserve(&mut state, now, spreadsheet_id, kind, config());
            }
            at
        };
        if at <= Instant::now() {
            break;
        }
        tokio::time::sleep_until(tokio::time::Instant::from_std(at)).await;
    }
    let response = request
        .send()
        .await
        .map_err(|error| format!("{context} failed: {error}"))?;
    if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        on_429(&response);
    }
    let mut state = gate().lock().expect("Sheets pacing mutex poisoned");
    if response.status().is_success() {
        state.consecutive_429 = 0;
        state.last_successful_request_at_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|elapsed| elapsed.as_millis() as i64);
    }
    match kind {
        Kind::Read => state.read_requests += 1,
        Kind::Write => state.write_requests += 1,
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_file_spacing_across_reads_and_writes() {
        let now = Instant::now();
        let config = Config {
            read_interval: Duration::from_secs(2),
            write_interval: Duration::from_secs(2),
            file_interval: Duration::from_secs(1),
        };
        let mut gate = Gate::default();
        assert_eq!(reserve(&mut gate, now, "checkin", Kind::Read, config), now);
        assert_eq!(
            reserve(&mut gate, now, "checkin", Kind::Write, config),
            now + Duration::from_secs(1)
        );
        assert_eq!(
            reserve(&mut gate, now, "badges", Kind::Read, config),
            now + Duration::from_secs(2)
        );
        assert_eq!(
            reserve(&mut gate, now, "badges", Kind::Write, config),
            now + Duration::from_secs(3)
        );
    }

    #[test]
    fn rate_limit_holds_later_reservations() {
        let now = Instant::now();
        let mut gate = Gate {
            blocked_until: Some(now + Duration::from_secs(7)),
            ..Gate::default()
        };
        let config = Config {
            read_interval: Duration::from_secs(1),
            write_interval: Duration::from_secs(1),
            file_interval: Duration::from_secs(1),
        };
        assert_eq!(
            reserve(&mut gate, now, "checkin", Kind::Read, config),
            now + Duration::from_secs(7)
        );
    }
}
