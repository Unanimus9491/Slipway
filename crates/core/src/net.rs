//! Every network call goes through one of these agents, so each one can give up instead of
//! hanging forever (resilience rule 7), plus ESI's rate limits: wait briefly, retry a hiccup,
//! and stop early rather than keep knocking when EVE asks us to slow down.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use ureq::Agent;

/// How long to wait to connect, and for a whole normal call (login, ESI, update check).
const CONNECT: Duration = Duration::from_secs(10);
const CALL: Duration = Duration::from_secs(30);
/// Site icons: small and optional.
const ICON: Duration = Duration::from_secs(10);
/// Big downloads (game data, app updates): give up if nothing arrives for this long…
const STALL: Duration = Duration::from_secs(30);
/// …but let a slow connection take up to this long overall.
const DOWNLOAD: Duration = Duration::from_secs(30 * 60);

/// Waits ESI asks for up to this long are waited out and retried once; longer ones stop the sync.
const SHORT_WAIT: u64 = 10;
/// Stop syncing when ESI's error allowance falls below this (it allows 100 errors a minute).
const LOW_ERROR_ALLOWANCE: u64 = 10;

fn agent(global: Duration, per_read: Option<Duration>, status_as_error: bool) -> Agent {
    Agent::config_builder()
        .timeout_connect(Some(CONNECT))
        .timeout_global(Some(global))
        .timeout_per_read(per_read)
        .timeout_recv_response(Some(CALL))
        .http_status_as_error(status_as_error)
        .build()
        .new_agent()
}

/// Normal calls: EVE login, the GitHub update check.
pub fn api() -> &'static Agent {
    static A: OnceLock<Agent> = OnceLock::new();
    A.get_or_init(|| agent(CALL, None, true))
}

/// ESI: like `api`, but non-2xx statuses come back as responses so their headers can be read.
fn esi_agent() -> &'static Agent {
    static A: OnceLock<Agent> = OnceLock::new();
    A.get_or_init(|| agent(CALL, None, false))
}

/// Site icons.
pub fn icons() -> &'static Agent {
    static A: OnceLock<Agent> = OnceLock::new();
    A.get_or_init(|| agent(ICON, None, true))
}

/// Big downloads: the game data zip and app updates.
pub fn download() -> &'static Agent {
    static A: OnceLock<Agent> = OnceLock::new();
    A.get_or_init(|| agent(DOWNLOAD, Some(STALL), true))
}

/// A plain-English message for a failed call to `service` ("EVE's servers", "GitHub", …).
pub fn describe(e: &ureq::Error, service: &str) -> String {
    match e {
        ureq::Error::Timeout(_) => format!("{service} didn't answer in time. Check your connection and try again."),
        ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => {
            format!("Couldn't reach {service}. Check your connection and try again.")
        }
        e => format!("{service}: {e}"),
    }
}

// ----------------------------------------------------------------------------- ESI
/// Why an ESI request didn't return data.
#[derive(Debug, PartialEq)]
pub enum EsiError {
    /// ESI asked us to stop for this many seconds (rate limit, or error allowance used up).
    Busy(u64),
    /// Any other non-2xx status (e.g. 403 = missing scope).
    Status(u16),
    /// Timeouts, connection problems, unreadable replies.
    Other(String),
}

impl std::fmt::Display for EsiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EsiError::Busy(secs) => write!(f, "{}", busy_message(*secs)),
            EsiError::Status(s @ 502..=504) => write!(f, "EVE's API is having trouble (HTTP {s}). Try again in a few minutes."),
            EsiError::Status(s) => write!(f, "EVE's API answered HTTP {s}"),
            EsiError::Other(e) => write!(f, "{e}"),
        }
    }
}

pub fn busy_message(secs: u64) -> String {
    let when = if secs < 90 { format!("{} seconds", secs.max(1)) } else { format!("{} minutes", secs.div_ceil(60)) };
    format!("EVE's API is busy. Sync again in about {when}.")
}

/// Unix time until which no ESI requests are made (after a long 429, a 420, or a low error allowance).
static PAUSED_UNTIL: AtomicU64 = AtomicU64::new(0);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Seconds left on an ESI pause, if one is running.
pub fn esi_paused_for() -> Option<u64> {
    let until = PAUSED_UNTIL.load(Ordering::Relaxed);
    let now = now();
    (until > now).then(|| until - now)
}

fn pause_esi(secs: u64) {
    PAUSED_UNTIL.fetch_max(now() + secs, Ordering::Relaxed);
}

fn header_secs(resp: &ureq::http::Response<ureq::Body>, name: &str) -> Option<u64> {
    resp.headers().get(name)?.to_str().ok()?.trim().parse().ok()
}

/// GET an ESI route with the sync's token, handling ESI's limits:
/// - 429 (rate limited): wait out a short `Retry-After` and retry once; a long one pauses ESI.
/// - 420 (error allowance used up): pause ESI until `X-ESI-Error-Limit-Reset`.
/// - 502/503/504 (a hiccup, free under the rate limit): wait 2 s and retry once.
/// - Error allowance nearly gone: this response is returned, but ESI pauses afterwards.
pub fn esi_get(url: &str, headers: &[(&str, &str)]) -> Result<ureq::http::Response<ureq::Body>, EsiError> {
    esi_get_with(esi_agent(), url, headers, &|d| std::thread::sleep(d))
}

fn esi_get_with(
    agent: &Agent,
    url: &str,
    headers: &[(&str, &str)],
    sleep: &dyn Fn(Duration),
) -> Result<ureq::http::Response<ureq::Body>, EsiError> {
    for attempt in 0..2 {
        if let Some(secs) = esi_paused_for() {
            return Err(EsiError::Busy(secs));
        }
        let mut req = agent.get(url);
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let resp = req.call().map_err(|e| EsiError::Other(describe(&e, "EVE's API")))?;
        if let Some(remain) = header_secs(&resp, "x-esi-error-limit-remain")
            && remain < LOW_ERROR_ALLOWANCE
        {
            pause_esi(header_secs(&resp, "x-esi-error-limit-reset").unwrap_or(60));
        }
        let status = resp.status().as_u16();
        match status {
            200..=299 => return Ok(resp),
            429 => {
                let wait = header_secs(&resp, "retry-after").unwrap_or(60);
                if attempt == 0 && wait <= SHORT_WAIT {
                    sleep(Duration::from_secs(wait));
                    continue;
                }
                pause_esi(wait);
                return Err(EsiError::Busy(wait));
            }
            420 => {
                let wait = header_secs(&resp, "x-esi-error-limit-reset").unwrap_or(60);
                pause_esi(wait);
                return Err(EsiError::Busy(wait));
            }
            502..=504 if attempt == 0 => {
                sleep(Duration::from_secs(2));
                continue;
            }
            s => return Err(EsiError::Status(s)),
        }
    }
    Err(EsiError::Other("EVE's API didn't answer after a retry.".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Mutex;

    /// Tests share `PAUSED_UNTIL`, so they take turns.
    static SERIAL: Mutex<()> = Mutex::new(());

    /// Answers each connection with the next canned reply ("" = accept and never answer).
    fn server(replies: Vec<&'static str>) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for reply in replies {
                let Ok((mut s, _)) = l.accept() else { return };
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf);
                if reply.is_empty() {
                    std::thread::sleep(Duration::from_secs(5));
                    continue;
                }
                let _ = s.write_all(reply.as_bytes());
            }
        });
        format!("http://127.0.0.1:{port}/x")
    }

    const OK: &str = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n[]";

    fn test_agent() -> Agent {
        Agent::config_builder()
            .timeout_global(Some(Duration::from_millis(500)))
            .http_status_as_error(false)
            .build()
            .new_agent()
    }

    fn get(url: &str, slept: &Mutex<Vec<u64>>) -> Result<u16, EsiError> {
        PAUSED_UNTIL.store(0, Ordering::Relaxed);
        let r = esi_get_with(&test_agent(), url, &[], &|d| slept.lock().unwrap().push(d.as_secs()));
        r.map(|r| r.status().as_u16())
    }

    #[test]
    fn short_rate_limit_waits_and_retries() {
        let _g = SERIAL.lock().unwrap();
        let slept = Mutex::new(Vec::new());
        let url = server(vec!["HTTP/1.1 429 Too Many Requests\r\nRetry-After: 3\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", OK]);
        assert_eq!(get(&url, &slept), Ok(200));
        assert_eq!(*slept.lock().unwrap(), [3]);
    }

    #[test]
    fn long_rate_limit_stops_and_pauses() {
        let _g = SERIAL.lock().unwrap();
        let slept = Mutex::new(Vec::new());
        let url = server(vec!["HTTP/1.1 429 Too Many Requests\r\nRetry-After: 300\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"]);
        assert_eq!(get(&url, &slept), Err(EsiError::Busy(300)));
        assert!(slept.lock().unwrap().is_empty(), "no long wait inside a sync");
        assert!(esi_paused_for().is_some_and(|s| s > 290));
        // while paused, nothing is sent at all
        let r = esi_get_with(&test_agent(), "http://127.0.0.1:1/never", &[], &|_| {});
        assert!(matches!(r, Err(EsiError::Busy(_))));
        assert_eq!(busy_message(300), "EVE's API is busy. Sync again in about 5 minutes.");
        PAUSED_UNTIL.store(0, Ordering::Relaxed);
    }

    #[test]
    fn error_limit_420_pauses() {
        let _g = SERIAL.lock().unwrap();
        let slept = Mutex::new(Vec::new());
        let url = server(vec!["HTTP/1.1 420 Error Limited\r\nX-ESI-Error-Limit-Remain: 0\r\nX-ESI-Error-Limit-Reset: 42\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"]);
        assert_eq!(get(&url, &slept), Err(EsiError::Busy(42)));
        PAUSED_UNTIL.store(0, Ordering::Relaxed);
    }

    #[test]
    fn low_error_allowance_pauses_after_this_reply() {
        let _g = SERIAL.lock().unwrap();
        let slept = Mutex::new(Vec::new());
        let url = server(vec!["HTTP/1.1 200 OK\r\nX-ESI-Error-Limit-Remain: 3\r\nX-ESI-Error-Limit-Reset: 20\r\nContent-Length: 2\r\nConnection: close\r\n\r\n[]"]);
        assert_eq!(get(&url, &slept), Ok(200), "this reply is still used");
        assert!(esi_paused_for().is_some(), "but no more requests until the reset");
        PAUSED_UNTIL.store(0, Ordering::Relaxed);
    }

    #[test]
    fn hiccup_retries_once() {
        let _g = SERIAL.lock().unwrap();
        let slept = Mutex::new(Vec::new());
        let url = server(vec!["HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", OK]);
        assert_eq!(get(&url, &slept), Ok(200));
        assert_eq!(*slept.lock().unwrap(), [2]);
        let slept = Mutex::new(Vec::new());
        let bad = "HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        let url = server(vec![bad, bad]);
        let e = get(&url, &slept).unwrap_err();
        assert_eq!(e, EsiError::Status(502));
        assert!(e.to_string().contains("having trouble"));
    }

    #[test]
    fn other_statuses_pass_through() {
        let _g = SERIAL.lock().unwrap();
        let slept = Mutex::new(Vec::new());
        let url = server(vec!["HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"]);
        assert_eq!(get(&url, &slept), Err(EsiError::Status(403)));
    }

    #[test]
    fn silent_server_times_out() {
        let _g = SERIAL.lock().unwrap();
        let slept = Mutex::new(Vec::new());
        let url = server(vec![""]);
        let started = std::time::Instant::now();
        let e = get(&url, &slept).unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(3), "gave up instead of hanging");
        assert!(e.to_string().contains("didn't answer in time"), "{e}");
    }
}
