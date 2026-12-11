//! `--coverage`: V8's precise coverage for the job's own scripts, written as
//! lcov plus one summary line per file.
//!
//! There is no `v8::debug::Coverage` in the `v8` crate this host pins
//! (158.0.0): the crate binds neither `Coverage::collect` nor a precise-coverage
//! callback. What it does bind is the inspector, and V8 exposes the same
//! precise coverage through it — `Profiler.startPreciseCoverage` /
//! `Profiler.takePreciseCoverage`, which is the door Node's own
//! `--experimental-test-coverage` walks through. So the numbers here are V8's
//! precise coverage, not a sampled or instrumented approximation, and nothing
//! is invented when the profiler refuses: a refusal is reported and the verb
//! fails rather than writing a report of zeroes.
//!
//! The hook runs on the job's own thread, inside the job's isolate and between
//! the same scopes the program ran in (`host::run_job`): start before the entry
//! module is compiled, take after it has finished. Coverage of the runtime's
//! own scripts is dropped by name — the prelude and every builtin module are
//! this host's code, not the caller's.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::Mutex;

use v8::inspector::{
    Channel, ChannelImpl, StringBuffer, StringView, V8Inspector, V8InspectorClient,
    V8InspectorClientImpl, V8InspectorClientTrustLevel, V8InspectorSession,
};

/// The inspector context group this session owns. `inspector.rs` holds 1 for
/// the debugger, so the profiler cannot overwrite the debugger's default
/// context.
const GROUP: i32 = 2;

/// The directory the report goes to, set by `--coverage[=DIR]` in main.
static FLAG_DIR: OnceLock<Option<String>> = OnceLock::new();

/// Whether coverage was asked for at all, resolved once: `note_source` runs on
/// every module compile, and an environment lookup there would be per-module
/// work for a feature that is off.
static ON: OnceLock<bool> = OnceLock::new();

/// Set when coverage was requested and could not be collected. The report is
/// then refused by name instead of being written empty.
static FAILED: Mutex<Option<String>> = Mutex::new(None);

/// display name -> the exact source text V8 compiled for it. The offsets in a
/// coverage range are UTF-16 units of this text, so the text has to be the
/// compiler's, not the file's: a TypeScript module is measured after its
/// transform, and re-reading the .ts file would put every line at the wrong
/// place.
fn sources() -> &'static Mutex<std::collections::HashMap<String, String>> {
    static S: OnceLock<Mutex<std::collections::HashMap<String, String>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

/// One file's coverage, merged across the jobs of this process and then across
/// the hosts of one CLI run (a `test` run starts more than one).
#[derive(Default, Clone)]
struct FileCov {
    /// line (1-based) -> how many times the innermost range covering it ran.
    lines: BTreeMap<u32, u64>,
    /// name -> (line, count)
    funcs: BTreeMap<String, (u32, u64)>,
}

fn acc() -> &'static Mutex<BTreeMap<String, FileCov>> {
    static A: OnceLock<Mutex<BTreeMap<String, FileCov>>> = OnceLock::new();
    A.get_or_init(|| Mutex::new(BTreeMap::new()))
}

// ---- what the job was asked to do ----------------------------------------

/// Record the `--coverage[=DIR]` flag. A later call does not override the
/// first: one process is one request.
pub fn remember(dir: Option<String>) {
    let _ = FLAG_DIR.set(dir);
}

fn report_dir() -> Option<PathBuf> {
    if let Some(d) = FLAG_DIR.get() {
        return d.as_ref().map(PathBuf::from);
    }
    std::env::var("AETOX_COVERAGE_DIR")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

/// Whether this process was asked for coverage.
pub fn requested() -> bool {
    *ON.get_or_init(|| report_dir().is_some())
}

/// Throw away a report an earlier run left behind.
///
/// A `run` is one process and one report, so a stale lcov.info must not be
/// folded into it. Only the verb that owns the report calls this: the hosts a
/// CLI spawns never do — `test` runs several of them, and each folds into what
/// the one before wrote.
pub fn reset_report() {
    if let Some(dir) = report_dir() {
        let _ = std::fs::remove_file(dir.join("lcov.info"));
    }
}

fn fail(msg: String) {
    if let Ok(mut g) = FAILED.lock() {
        if g.is_none() {
            *g = Some(msg);
        }
    }
}

/// The exact text the compiler was given, for the offset-to-line mapping.
pub fn note_source(display: &str, source: &str) {
    if !requested() {
        return;
    }
    if let Ok(mut g) = sources().lock() {
        g.insert(display.to_string(), source.to_string());
    }
}

// ---- the CDP session ------------------------------------------------------

// Responses to the messages this module dispatched. The channel V8 writes them
// to is heap-owned by the session, so the buffer it fills has to be reachable
// without a reference: a thread-local, written and read on the isolate's own
// thread, inside one synchronous `dispatch_protocol_message`.
thread_local! {
    static RESP: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static SESS: Cell<*mut Session> = const { Cell::new(std::ptr::null_mut()) };
}

struct Session {
    /// Declared before the inspector on purpose: the session points into the
    /// inspector that owns it, and Rust drops fields in declaration order.
    session: V8InspectorSession,
    inspector: V8Inspector,
    error: RefCell<Option<String>>,
}

fn view_to_string(sv: &StringView) -> String {
    if let Some(b) = sv.characters8() {
        String::from_utf8_lossy(b).into_owned()
    } else if let Some(u) = sv.characters16() {
        String::from_utf16_lossy(u)
    } else {
        String::new()
    }
}

/// The channel: every message V8 sends back lands in `RESP`. Notifications
/// (`Debugger.scriptParsed` and friends) are dropped — nothing here enables a
/// domain that emits one.
struct Capture;

impl ChannelImpl for Capture {
    fn send_response(&self, _call_id: i32, mut message: v8::UniquePtr<StringBuffer>) {
        if let Some(m) = message.as_mut() {
            let text = view_to_string(&m.string());
            RESP.with(|r| r.borrow_mut().push(text));
        }
    }

    fn send_notification(&self, _message: v8::UniquePtr<StringBuffer>) {}

    fn flush_protocol_notifications(&self) {}
}

/// The embedder callbacks the profiler needs: none. Nothing pauses, so there is
/// no message loop to run.
struct Client;

impl V8InspectorClientImpl for Client {}

fn sess() -> Option<&'static Session> {
    let p = SESS.with(|c| c.get());
    if p.is_null() {
        None
    } else {
        Some(unsafe { &*p })
    }
}

/// Create the profiler session for this job. Called where the isolate exists
/// and before the context does, which is the same moment `inspector::attach`
/// runs.
pub fn attach(isolate: &mut v8::Isolate) {
    if !requested() {
        return;
    }
    if crate::inspector::configured().is_some() {
        // V8 has one debug delegate per isolate: a second inspector would take
        // it from the debugger, and breakpoints would stop arriving with no
        // sign of it. Refused by name instead of degrading the run silently.
        fail("coverage: cannot be collected together with --inspect (one V8 inspector per isolate)".into());
        return;
    }
    let client = V8InspectorClient::new(Box::new(Client));
    let inspector = V8Inspector::create(isolate, client);
    let channel = Channel::new(Box::new(Capture));
    let session = inspector.connect(
        GROUP,
        channel,
        StringView::from(&b""[..]),
        V8InspectorClientTrustLevel::FullyTrusted,
    );
    let owned = Box::new(Session {
        session,
        inspector,
        error: RefCell::new(None),
    });
    SESS.with(|c| c.set(Box::into_raw(owned)));
}

/// Tell the session about the job's context: without a context of its group the
/// inspector refuses `Profiler.*` with "Cannot find default execution context".
pub fn context_created(_scope: &mut v8::PinScope<'_, '_, ()>, context: v8::Local<v8::Context>) {
    let Some(s) = sess() else { return };
    let aux = serde_json::json!({
        "isDefault": true,
        "type": "node",
        "name": "aetox-rt",
    })
    .to_string();
    s.inspector.context_created(
        context,
        GROUP,
        StringView::from(&b"aetox-rt"[..]),
        StringView::from(aux.as_bytes()),
    );
}

/// Send one protocol message and take the answer it produced.
fn dispatch(s: &Session, msg: &str) -> Vec<String> {
    RESP.with(|r| r.borrow_mut().clear());
    s.session
        .dispatch_protocol_message(StringView::from(msg.as_bytes()));
    RESP.with(|r| r.borrow_mut().drain(..).collect())
}

/// Turn a protocol error answer into the sentence a person can act on.
fn refusal(out: &[String]) -> Option<String> {
    for m in out {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(m) {
            if let Some(e) = v.get("error") {
                let msg = e
                    .get("message")
                    .and_then(|m| m.as_str())
                    .unwrap_or("refused the profiler");
                return Some(msg.to_string());
            }
        }
    }
    None
}

/// Start counting, before any script of the job compiles.
pub fn start() {
    let Some(s) = sess() else { return };
    dispatch(s, r#"{"id":1,"method":"Profiler.enable"}"#);
    let out = dispatch(
        s,
        r#"{"id":2,"method":"Profiler.startPreciseCoverage","params":{"callCount":true,"detailed":true}}"#,
    );
    if let Some(msg) = refusal(&out) {
        *s.error.borrow_mut() = Some(msg.clone());
        fail(format!("coverage: V8 refused precise coverage: {}", msg));
    }
}

/// Take the numbers, at the end of the job and before the isolate goes.
pub fn finish(_scope: &mut v8::PinScope<'_, '_, ()>) {
    let Some(s) = sess() else { return };
    if s.error.borrow().is_some() {
        return;
    }
    let out = dispatch(s, r#"{"id":3,"method":"Profiler.takePreciseCoverage"}"#);
    if let Some(msg) = refusal(&out) {
        fail(format!("coverage: V8 refused precise coverage: {}", msg));
        return;
    }
    for m in &out {
        record_message(m);
    }
}

/// Drop the session before the isolate does — the same ordering rule as the
/// debugger's session.
pub fn detach() {
    let p = SESS.with(|c| c.replace(std::ptr::null_mut()));
    if p.is_null() {
        return;
    }
    unsafe {
        drop(Box::from_raw(p));
    }
}

// ---- the numbers ----------------------------------------------------------

/// One line of the compiled source: where it begins and where its first
/// non-space character sits (both in UTF-16 units, which is what V8's offsets
/// count), and whether it holds nothing but a comment.
struct Line {
    start: usize,
    first: Option<usize>,
    comment: bool,
}

fn scan_lines(src: &str) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    let mut cur = Line {
        start: 0,
        first: None,
        comment: false,
    };
    let bytes = src.as_bytes();
    let mut off = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let ch = match src[i..].chars().next() {
            Some(c) => c,
            None => break,
        };
        if ch == '\n' {
            out.push(cur);
            cur = Line {
                start: off + 1,
                first: None,
                comment: false,
            };
            off += 1;
            i += 1;
            continue;
        }
        if cur.first.is_none() {
            let next = bytes.get(i + 1).copied();
            if ch == '/' && matches!(next, Some(b'/') | Some(b'*')) {
                cur.comment = true;
                cur.first = Some(off);
            } else if ch == '*' && next != Some(b'/') {
                // A wrapped block comment's continuation line; `*/` alone ends
                // one and is still comment.
                cur.comment = true;
                cur.first = Some(off);
            } else if !(ch == ' ' || ch == '\t' || ch == '\r') {
                cur.first = Some(off);
            }
        }
        off += ch.len_utf16();
        i += ch.len_utf8();
    }
    out.push(cur);
    out
}

/// One range as V8 reports it: the offsets it spans, in UTF-16 units of the
/// compiled text, and how many times execution entered it.
type Range = (usize, usize, u64);

/// A function's name and the ranges inside it, outermost first.
type Func = (String, Vec<Range>);

/// The innermost range holding `off`: the block a line's first statement sits
/// in, rather than the function around it.
fn innermost(ranges: &[Range], off: usize) -> Option<u64> {
    let mut best: Option<&Range> = None;
    for r in ranges {
        if r.0 <= off && off < r.1 && best.is_none_or(|b| (r.1 - r.0) < (b.1 - b.0)) {
            best = Some(r);
        }
    }
    best.map(|r| r.2)
}

fn line_of(first_offsets: &[usize], off: usize) -> usize {
    match first_offsets.binary_search(&off) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    }
}

fn lcov_name(name: &str) -> String {
    let n: String = name
        .chars()
        .map(|c| if c == ',' || c == '\n' || c == '\r' { '_' } else { c })
        .collect();
    if n.is_empty() {
        "(anonymous)".to_string()
    } else {
        n
    }
}

/// Fold one script's coverage into a `FileCov`.
fn add_script(src: &str, funcs: &[Func]) -> FileCov {
    let lines = scan_lines(src);
    // One entry per line, blank ones included: the index into this list is the
    // line number, and leaving blank lines out would shift every line after
    // the first one.
    let starts: Vec<usize> = lines.iter().map(|l| l.start).collect();
    let all: Vec<Range> = funcs.iter().flat_map(|f| f.1.iter().copied()).collect();
    let mut cov = FileCov::default();
    for line in lines.iter().filter(|l| l.first.is_some() && !l.comment) {
        let off = match line.first {
            Some(o) => o,
            None => continue,
        };
        if let Some(count) = innermost(&all, off) {
            let n = (line_of(&starts, off) + 1) as u32;
            cov.lines.insert(n, count);
        }
    }
    let mut used: BTreeMap<String, u32> = BTreeMap::new();
    for (name, ranges) in funcs {
        let Some(&(start, _end, count)) = ranges.first() else {
            continue;
        };
        let line = (line_of(&starts, start) + 1) as u32;
        let base = if name.is_empty() {
            if start == 0 {
                "(top-level)".to_string()
            } else {
                format!("(anonymous_{})", line)
            }
        } else {
            lcov_name(name)
        };
        let n = used.entry(base.clone()).or_insert(0);
        *n += 1;
        let key = if *n == 1 {
            base
        } else {
            format!("{}_{}", base, n)
        };
        cov.funcs.insert(key, (line, count));
    }
    cov
}

/// Parse one `Profiler.takePreciseCoverage` answer and add what it measured of
/// the caller's own files.
fn record_message(msg: &str) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(msg) else {
        return;
    };
    let Some(arr) = v
        .pointer("/result/result")
        .and_then(|r| r.as_array())
    else {
        return;
    };
    let j = crate::host::job();
    let mut scripts: Vec<(String, PathBuf)> = Vec::new();
    {
        let by_display = j.abs_by_display.borrow();
        for script in arr {
            let url = script.get("url").and_then(|u| u.as_str()).unwrap_or("");
            // The runtime's own code is not the caller's coverage: the prelude
            // and every builtin module are this host's.
            if url.is_empty() || url.starts_with("<aetox:") || url.starts_with("node:") {
                continue;
            }
            let Some(abs) = by_display.get(url) else {
                continue;
            };
            if abs.to_string_lossy().starts_with("builtin:") {
                continue;
            }
            scripts.push((url.to_string(), abs.clone()));
        }
    }
    if scripts.is_empty() {
        return;
    }
    let Ok(srcs) = sources().lock() else { return };
    let mut recorded: Vec<(String, FileCov)> = Vec::new();
    for (url, abs) in &scripts {
        let Some(src) = srcs.get(url) else { continue };
        let Some(list) = arr
            .iter()
            .find(|s| s.get("url").and_then(|u| u.as_str()) == Some(url.as_str()))
        else {
            continue;
        };
        let Some(fns) = list.get("functions").and_then(|f| f.as_array()) else {
            continue;
        };
        let mut parsed: Vec<Func> = Vec::new();
        for f in fns {
            let name = f
                .get("functionName")
                .and_then(|n| n.as_str())
                .unwrap_or("")
                .to_string();
            let mut ranges = Vec::new();
            for r in f.get("ranges").and_then(|r| r.as_array()).into_iter().flatten() {
                let start = r.get("startOffset").and_then(|o| o.as_u64()).unwrap_or(0) as usize;
                let end = r.get("endOffset").and_then(|o| o.as_u64()).unwrap_or(0) as usize;
                let count = r.get("count").and_then(|c| c.as_u64()).unwrap_or(0);
                if end > start {
                    ranges.push((start, end, count));
                }
            }
            if !ranges.is_empty() {
                parsed.push((name, ranges));
            }
        }
        recorded.push((abs.to_string_lossy().replace('\\', "/"), add_script(src, &parsed)));
    }
    drop(srcs);
    if let Ok(mut g) = acc().lock() {
        for (path, cov) in recorded {
            let e = g.entry(path).or_default();
            for (line, count) in cov.lines {
                let c = e.lines.entry(line).or_insert(0);
                *c = (*c).max(count);
            }
            for (name, (line, count)) in cov.funcs {
                let f = e.funcs.entry(name).or_insert((line, count));
                // The first line a function was reported on wins: a function is
                // one line, and two jobs measuring the same file must agree.
                if line < f.0 {
                    f.0 = line;
                }
                if count > f.1 {
                    f.1 = count;
                }
            }
        }
    }
}

// ---- the report -----------------------------------------------------------

/// An lcov report already on disk. A `test` run starts more than one host
/// (plain files on one, vitest suites on another), each writing when it exits,
/// so the second has to fold the first's numbers in rather than replace them.
fn read_existing(path: &std::path::Path) -> BTreeMap<String, FileCov> {
    let mut out: BTreeMap<String, FileCov> = BTreeMap::new();
    let Ok(text) = std::fs::read_to_string(path) else {
        return out;
    };
    let mut cur: Option<(String, FileCov)> = None;
    for line in text.lines() {
        if let Some(p) = line.strip_prefix("SF:") {
            cur = Some((p.to_string(), FileCov::default()));
            continue;
        }
        if line == "end_of_record" {
            if let Some((p, cov)) = cur.take() {
                out.insert(p, cov);
            }
            continue;
        }
        let Some((_, cov)) = cur.as_mut() else { continue };
        if let Some(rest) = line.strip_prefix("DA:") {
            let (l, c) = rest.split_once(',').unwrap_or((rest, "0"));
            if let (Ok(l), Ok(c)) = (l.parse::<u32>(), c.parse::<u64>()) {
                let e = cov.lines.entry(l).or_insert(0);
                *e = (*e).max(c);
            }
        } else if let Some(rest) = line.strip_prefix("FN:") {
            if let Some((l, name)) = rest.split_once(',') {
                let l = l.parse::<u32>().unwrap_or(0);
                let e = cov.funcs.entry(name.to_string()).or_insert((l, 0));
                if e.0 == 0 {
                    e.0 = l;
                }
            }
        } else if let Some(rest) = line.strip_prefix("FNDA:") {
            if let Some((c, name)) = rest.split_once(',') {
                let c = c.parse::<u64>().unwrap_or(0);
                let e = cov.funcs.entry(name.to_string()).or_insert((0, 0));
                e.1 = e.1.max(c);
            }
        }
    }
    out
}

fn merge(into: &mut BTreeMap<String, FileCov>, from: BTreeMap<String, FileCov>) {
    for (path, cov) in from {
        let e = into.entry(path).or_default();
        for (line, count) in cov.lines {
            let c = e.lines.entry(line).or_insert(0);
            *c = (*c).max(count);
        }
        for (name, (line, count)) in cov.funcs {
            let f = e.funcs.entry(name).or_insert((line, count));
            if f.0 == 0 || (line != 0 && line < f.0) {
                f.0 = line;
            }
            if count > f.1 {
                f.1 = count;
            }
        }
    }
}

fn lcov_text(files: &BTreeMap<String, FileCov>) -> String {
    let mut s = String::new();
    for (path, cov) in files {
        s.push_str("TN:\n");
        s.push_str("SF:");
        s.push_str(path);
        s.push('\n');
        for (name, (line, count)) in &cov.funcs {
            s.push_str(&format!("FN:{},{}\n", line, name));
            s.push_str(&format!("FNDA:{},{}\n", count, name));
        }
        s.push_str(&format!("FNF:{}\n", cov.funcs.len()));
        let fh = cov.funcs.values().filter(|(_, c)| *c > 0).count();
        s.push_str(&format!("FNH:{}\n", fh));
        for (line, count) in &cov.lines {
            s.push_str(&format!("DA:{},{}\n", line, count));
        }
        s.push_str(&format!("LF:{}\n", cov.lines.len()));
        let lh = cov.lines.values().filter(|c| **c > 0).count();
        s.push_str(&format!("LH:{}\n", lh));
        s.push_str("end_of_record\n");
    }
    s
}

/// How a file reads in the summary: under the working directory when it is
/// there, which is how the person typed it.
fn shown(path: &str, cwd: &std::path::Path) -> String {
    let p = std::path::Path::new(path);
    match p.strip_prefix(cwd) {
        Ok(rel) => rel.to_string_lossy().replace('\\', "/"),
        Err(_) => path.to_string(),
    }
}

/// Write the report and one summary line per file this process measured. Called
/// once, when the process that collected the numbers is about to end — for
/// `run` after its one job, for `--host` after the last one.
///
/// The summary is a person's line, so it goes to stderr: stdout is the protocol
/// and stays JSON-only (docs/RUN-01.md §4).
pub fn write_report() -> Result<(), String> {
    let Some(dir) = report_dir() else {
        return Ok(());
    };
    if let Ok(g) = FAILED.lock() {
        if let Some(e) = g.as_ref() {
            return Err(e.clone());
        }
    }
    let acc = match acc().lock() {
        Ok(mut g) => std::mem::take(&mut *g),
        Err(_) => return Err("coverage: the coverage accumulator was poisoned".into()),
    };
    if acc.is_empty() {
        return Err("coverage: no script was measured".into());
    }
    let mine: Vec<String> = acc.keys().cloned().collect();
    let report = dir.join("lcov.info");
    let mut merged = read_existing(&report);
    merge(&mut merged, acc);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return Err(format!("coverage: {}: {}", dir.display(), e));
    }
    if let Err(e) = std::fs::write(&report, lcov_text(&merged)) {
        return Err(format!("coverage: {}: {}", report.display(), e));
    }
    let cwd = std::env::current_dir().unwrap_or_default();
    for path in &mine {
        let Some(cov) = merged.get(path) else { continue };
        let lh = cov.lines.values().filter(|c| **c > 0).count();
        let fh = cov.funcs.values().filter(|(_, c)| *c > 0).count();
        eprintln!(
            "{}  lines-{}/{}  functions-{}/{}",
            shown(path, &cwd),
            lh,
            cov.lines.len(),
            fh,
            cov.funcs.len()
        );
    }
    Ok(())
}
