//! The numbers one install cost, from the parts that spend them to the one
//! line that prints them (internal/pkg/report). Off unless
//! AETOX_INSTALL_REPORT is set. FetchMS/ExtractMS are sums over workers; the
//! *_wall_ms pair is the clock from first start to last end.

use serde::Serialize;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Serialize, Clone, Default)]
pub struct Report {
    pub resolve_ms: i64,
    pub packuments: i64,
    pub packument_bytes: i64,
    pub fetch_ms: i64,
    pub fetch_wall_ms: i64,
    pub tarballs: i64,
    pub tarball_bytes: i64,
    pub extract_ms: i64,
    pub extract_wall_ms: i64,
    pub link_ms: i64,
    pub files: i64,
    pub hardlinks: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub protocol: String,
    pub scripts_ran: Vec<String>,
    pub scripts_skipped: Vec<String>,
}

#[derive(Default)]
struct State {
    cur: Report,
    fetch: Option<(Instant, Instant)>,
    extract: Option<(Instant, Instant)>,
}

static ST: Mutex<Option<State>> = Mutex::new(None);

fn with<F: FnOnce(&mut State)>(f: F) {
    let mut g = ST.lock().unwrap();
    f(g.get_or_insert_with(State::default));
}

pub fn enabled() -> bool {
    std::env::var("AETOX_INSTALL_REPORT").is_ok_and(|v| !v.is_empty())
}

fn ms(d: Duration) -> i64 {
    d.as_millis() as i64
}

pub fn add_resolve(d: Duration) {
    if d.is_zero() || !enabled() {
        return;
    }
    with(|s| s.cur.resolve_ms += ms(d));
}

pub fn add_packument(n: usize) {
    if !enabled() {
        return;
    }
    with(|s| {
        s.cur.packuments += 1;
        s.cur.packument_bytes += n as i64;
    });
}

fn widen(span: &mut Option<(Instant, Instant)>, d: Duration) {
    let end = Instant::now();
    let start = end.checked_sub(d).unwrap_or(end);
    match span {
        None => *span = Some((start, end)),
        Some((a, b)) => {
            if start < *a {
                *a = start;
            }
            if end > *b {
                *b = end;
            }
        }
    }
}

pub fn add_fetch(d: Duration, n: usize) {
    if !enabled() {
        return;
    }
    with(|s| {
        s.cur.fetch_ms += ms(d);
        s.cur.tarballs += 1;
        s.cur.tarball_bytes += n as i64;
        widen(&mut s.fetch, d);
    });
}

pub fn add_extract(d: Duration) {
    if !enabled() {
        return;
    }
    with(|s| {
        s.cur.extract_ms += ms(d);
        widen(&mut s.extract, d);
    });
}

pub fn set_link(d: Duration, files: usize, hardlinks: usize) {
    if !enabled() {
        return;
    }
    with(|s| {
        s.cur.link_ms = ms(d);
        s.cur.files = files as i64;
        s.cur.hardlinks = hardlinks as i64;
    });
}

pub fn set_protocol(p: &str) {
    if p.is_empty() || !enabled() {
        return;
    }
    with(|s| {
        if s.cur.protocol.is_empty() {
            s.cur.protocol = p.to_string();
        }
    });
}

pub fn set_scripts(ran: Vec<String>, skipped: Vec<String>) {
    if !enabled() {
        return;
    }
    with(|s| {
        s.cur.scripts_ran = ran;
        s.cur.scripts_skipped = skipped;
    });
}

pub fn snapshot() -> Report {
    let mut g = ST.lock().unwrap();
    let s = g.get_or_insert_with(State::default);
    let mut r = s.cur.clone();
    if let Some((a, b)) = s.fetch {
        r.fetch_wall_ms = ms(b - a);
    }
    if let Some((a, b)) = s.extract {
        r.extract_wall_ms = ms(b - a);
    }
    r
}

pub fn line() -> String {
    format!("install.report {}", super::json_line(&snapshot()))
}

pub fn write_if_enabled() {
    if enabled() {
        super::println_line(&line());
    }
}
