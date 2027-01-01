//! One MCP session's host: started on the first run_js, kept across calls,
//! dropped and restarted when it dies.

use super::clip::{self, Clip};
use super::control::Control;
use super::elsewhere::Ran;
use super::grants;
use super::tools::{resolve_path, Failure, JsResult};
use crate::cli::audit;
use crate::cli::protocol::{self, Allow, Job, Limits, Loc};
use crate::cli::rtd::{Host, HostEv, RssReader, Sampler};
use crate::cli::runtime_tag;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const WALL_GRACE: Duration = Duration::from_secs(5);
const CANCEL_GRACE: Duration = Duration::from_secs(2);
const READY_WAIT: Duration = Duration::from_secs(2);
/// Isolates a `--clean` session keeps ready. One is taken per call and replaced
/// beside it; the others are for calls that follow closer than that takes.
const WARM_ISOLATES: usize = 3;
/// The resident set one `run_js` may take its host to when the call names no
/// limit. The V8 cap does not see a Buffer, so without this one a job under a
/// 64 MB cap can still take the machine's memory.
const DEFAULT_RSS_MB: i64 = 256;
const DEFAULT_HEAP_MB: i64 = 64;
/// What the host itself needs beside a job's V8 heap.
const HOST_RSS_MB: i64 = 192;

pub struct RuntimeError {
    pub code: String,
    pub message: String,
}

impl RuntimeError {
    fn new(code: &str, message: impl Into<String>) -> RuntimeError {
        RuntimeError { code: code.into(), message: message.into() }
    }
}

#[derive(Default)]
pub struct Call {
    pub entry: String,
    pub args: Vec<String>,
    pub timeout_ms: i64,
    pub max_heap_mb: i64,
    pub max_rss_mb: i64,
    pub max_output_bytes: i64,
    pub allow_fs: Vec<String>,
    pub allow_net: Vec<String>,
    pub allow_env: Vec<String>,
    pub cwd: String,
}

pub struct Session {
    pub rtd_path: String,
    pub cwd: String,
    pub audit: String,
    pub allow: Allow,
    pub stateful: Option<bool>,
    host: Option<Host>,
    samp: Option<Sampler>,
    /// The host being started ahead of the first call.
    starting: Option<JoinHandle<Result<Host, String>>>,
    control: Arc<Control>,
    pub next_id: i64,
}

impl Session {
    pub fn new(rtd_path: String, cwd: String, audit: String, allow: Allow, stateful: Option<bool>, control: Arc<Control>) -> Session {
        Session { rtd_path, cwd, audit, allow, stateful, host: None, samp: None, starting: None, control, next_id: 0 }
    }

    pub fn logf(&self, msg: String) {
        eprintln!("{msg}");
    }

    pub fn close(&mut self) {
        self.samp = None;
        let starting = self.starting.take().and_then(|t| t.join().ok()).and_then(|r| r.ok());
        if let Some(h) = self.host.take().or(starting) {
            h.close(Duration::from_secs(2));
        }
    }

    /// Start the host now, beside whatever the client is still saying: an agent
    /// asks for its first call seconds after it connects, and V8 can be ready
    /// by then.
    pub fn start_ahead(&mut self) {
        if self.host.is_some() || self.starting.is_some() {
            return;
        }
        let rtd = self.rtd_path.clone();
        let warm = self.warm_op();
        self.starting = Some(std::thread::spawn(move || start_host(&rtd, &warm)));
    }

    /// Take the host over from the thread that started it, so that the first call
    /// does not have to. One that failed to start is that call's to report, and
    /// to try again.
    pub fn settle_in(&mut self) {
        let _ = self.ensure();
    }

    /// What the host is told to have ready: this session's own kind of job, as a
    /// call that names nothing runs it.
    fn warm_op(&self) -> String {
        let cwd = if self.cwd.is_empty() { crate::cli::getwd() } else { self.cwd.clone() };
        let kept = self.stateful.unwrap_or(false);
        let job = Job {
            cwd,
            allow: self.allow.clone(),
            limits: Limits { heap_mb: DEFAULT_HEAP_MB, timeout_ms: 0 },
            stateful: Some(kept),
            ..Default::default()
        };
        crate::cli::json_line(&serde_json::json!({
            "v": 0, "op": "prewarm", "n": if kept { 0 } else { WARM_ISOLATES }, "job": job,
        }))
    }

    fn ensure(&mut self) -> Result<(), String> {
        if self.host.is_some() {
            return Ok(());
        }
        self.start_ahead();
        let h = match self.starting.take().map(JoinHandle::join) {
            Some(Ok(r)) => r?,
            _ => return Err("the host's starter thread is gone".into()),
        };
        self.samp = Some(Sampler::start_parked(h.pid, h.tx.clone()));
        self.host = Some(h);
        Ok(())
    }

    /// The answer, and for a job that failed what it ran with.
    pub fn run(&mut self, mut c: Call) -> Result<(JsResult, Option<Ran>), RuntimeError> {
        if c.entry.trim().is_empty() {
            return Err(RuntimeError::new("invalid-arguments", "entry is required"));
        }
        if c.timeout_ms <= 0 {
            c.timeout_ms = 30000;
        }
        if c.max_heap_mb <= 0 {
            c.max_heap_mb = DEFAULT_HEAP_MB;
        }
        if c.max_rss_mb <= 0 {
            c.max_rss_mb = DEFAULT_RSS_MB.max(c.max_heap_mb.saturating_add(HOST_RSS_MB));
        }
        let max_out = if c.max_output_bytes > 0 { c.max_output_bytes as usize } else { clip::DEFAULT_MAX };
        let mut cwd = self.cwd.clone();
        if cwd.is_empty() {
            cwd = crate::cli::getwd();
        }
        if !c.cwd.is_empty() {
            cwd = resolve_path(&cwd, &c.cwd);
        }
        // The session's grants are the ceiling: a call may ask for less, and one
        // that asks for more is told so instead of running without it.
        let narrowed = grants::narrow_fs(&c.allow_fs, &self.allow.fs, &cwd).and_then(|fs| {
            let net = grants::narrow_net(&c.allow_net, &self.allow.net)?;
            Ok((fs, net, grants::narrow_env(&c.allow_env, &self.allow.env)?))
        });
        let (fs, net, env_names) = match narrowed {
            Ok(g) => g,
            Err(f) => return Ok((failed(f.judged(), 0, String::new(), String::new()), None)),
        };
        let cap = c.max_rss_mb.saturating_mul(1024 * 1024);
        // A host that already holds half of this call's limit — modules, or what
        // earlier calls left on `globalThis` — would have the call pay for them.
        if let Some(h) = &self.host {
            if RssReader::new(h.pid).read().is_some_and(|rss| rss > cap / 2) {
                self.close();
            }
        }
        if let Err(e) = self.ensure() {
            return Err(RuntimeError::new("host.unavailable", e));
        }
        self.next_id += 1;
        let id = self.next_id;
        let job = Job {
            entry: entry_for_host(&c.entry),
            cwd,
            argv: c.args.clone(),
            env: env_for(&env_names),
            allow: Allow {
                fs,
                net,
                env: env_names,
                run: vec![],
                native: vec![],
            },
            limits: Limits { heap_mb: c.max_heap_mb, timeout_ms: c.timeout_ms },
            deterministic: None,
            audit: self.audit.clone(),
            raw: false,
            stateful: self.stateful,
        };
        if !self.audit.is_empty() {
            if let Err(e) = audit::write_job(&self.audit, id, &job) {
                self.logf(format!("aetox-rt: audit record {}: {}", self.audit, e));
            }
        }
        if self.host.as_ref().unwrap().send(&protocol::start_op(id, &job)).is_err() {
            self.drop_host();
            return Err(RuntimeError::new("host.unavailable", "aetox-rtd stopped reading before the job started"));
        }
        let start = Instant::now();
        let mut deadline = start + Duration::from_millis(c.timeout_ms as u64) + WALL_GRACE;
        let mut cancelled = false;
        let gen = self.samp.as_ref().map(|s| s.arm_with(cap)).unwrap_or(0);
        // The wake is in place before the flag is read, so a cancellation that
        // lands between the two is seen by one or the other.
        self.control.wake_with(self.host.as_ref().unwrap().tx.clone());
        if self.control.is_cancelled() {
            let _ = self.host.as_ref().unwrap().tx.send(HostEv::Cancel);
        }
        let (mut stdout, mut stderr) = (Clip::new(max_out), Clip::new(max_out));
        let mut effects = false;
        let res = loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let got = self.host.as_ref().unwrap().rx.recv_timeout(left);
            let elapsed = || start.elapsed().as_millis() as i64;
            match got {
                Ok(HostEv::Line(msg)) => {
                    let ev = msg.ev;
                    if ev.id != 0 && ev.id != id {
                        continue;
                    }
                    match ev.ev.as_str() {
                        "out" => stdout.line(&ev.text),
                        "err" => stderr.line(&ev.text),
                        "job.result" => {
                            break JsResult {
                                ok: ev.ok == Some(true),
                                ms: ev.ms.unwrap_or_else(elapsed),
                                runtime: runtime_tag(),
                                stdout: stdout.finish(),
                                stderr: stderr.finish(),
                                failure: None,
                                lane: String::new(),
                                fallback: None,
                            };
                        }
                        "job.error" => {
                            if cancelled && ev.code == "canceled" {
                                break failed(killed("timeout", None), elapsed(), stdout.finish(), stderr.finish());
                            }
                            effects = ev.effects;
                            let f = Failure {
                                kind: ev.kind,
                                runtime_limits: ev.runtime_limits,
                                code: ev.code,
                                message: clip::clip(ev.message, max_out),
                                loc: ev.loc,
                                api: ev.api,
                                alternative: ev.alternative,
                                reason: String::new(),
                            };
                            break failed(f, ev.ms.unwrap_or_else(elapsed), stdout.finish(), stderr.finish());
                        }
                        "job.killed" => {
                            break failed(killed(&ev.reason, ev.loc), elapsed(), stdout.finish(), stderr.finish());
                        }
                        _ => {}
                    }
                }
                Ok(HostEv::Trip(g)) if g != gen => {}
                Ok(HostEv::Trip(_)) => {
                    let ms = elapsed();
                    self.drop_host();
                    let mut f = killed("rss", None);
                    f.message = format!("killed: rss above {} MB (max_rss_mb)", c.max_rss_mb);
                    break failed(f, ms, stdout.finish(), stderr.finish());
                }
                // One left over from an earlier call names a cancellation that
                // is no longer raised.
                Ok(HostEv::Cancel) if cancelled || !self.control.is_cancelled() => {}
                Ok(HostEv::Cancel) => {
                    cancelled = true;
                    let _ = self.host.as_ref().unwrap().send(&protocol::cancel_op(id));
                    deadline = Instant::now() + CANCEL_GRACE;
                }
                Ok(HostEv::Eof(_)) | Err(RecvTimeoutError::Disconnected) => {
                    self.drop_host();
                    return Err(RuntimeError::new("host.exit", "aetox-rtd exited without a terminal event"));
                }
                Err(RecvTimeoutError::Timeout) => {
                    if !cancelled {
                        cancelled = true;
                        let _ = self.host.as_ref().unwrap().send(&protocol::cancel_op(id));
                        deadline = Instant::now() + CANCEL_GRACE;
                        self.logf(format!("aetox-rt: job {id} passed its wall guard, sent job.cancel"));
                        continue;
                    }
                    let ms = elapsed();
                    self.drop_host();
                    break failed(killed("timeout", None), ms, stdout.finish(), stderr.finish());
                }
            }
        };
        if let Some(s) = &self.samp {
            s.disarm();
        }
        let ran = res.failure.is_some().then(|| Ran {
            entry: c.entry,
            args: c.args,
            cwd: job.cwd,
            fs: job.allow.fs,
            net: job.allow.net,
            env: job.env.into_iter().collect(),
            timeout_ms: c.timeout_ms,
            max_rss_mb: c.max_rss_mb,
            max_output: max_out,
            effects,
        });
        Ok((res, ran))
    }

    fn drop_host(&mut self) {
        self.samp = None;
        if let Some(h) = self.host.take() {
            h.kill();
            h.wait_timeout(Duration::from_secs(3));
        }
    }
}

fn failed(failure: Failure, ms: i64, stdout: String, stderr: String) -> JsResult {
    JsResult { ok: false, ms, runtime: runtime_tag(), stdout, stderr, failure: Some(failure), lane: String::new(), fallback: None }
}

fn killed(reason: &str, loc: Option<Loc>) -> Failure {
    let reason = if reason.is_empty() { "unknown" } else { reason };
    Failure {
        code: "killed".into(),
        message: format!("killed: {reason}"),
        reason: reason.into(),
        kind: "limit".into(),
        loc,
        ..Default::default()
    }
}

pub fn env_for(names: &[String]) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for name in names {
        if name == "*" {
            for (k, v) in std::env::vars_os() {
                env.insert(k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned());
            }
            continue;
        }
        if let Ok(v) = std::env::var(name) {
            env.insert(name.clone(), v);
        }
    }
    env
}

fn entry_for_host(p: &str) -> String {
    if p.is_empty() || crate::cli::bundle::is_abs(p) || p.starts_with("./") || p.starts_with("../") {
        return p.to_string();
    }
    format!("./{p}")
}

/// A host that is up and has been told what to warm. Its `prewarmed` line is
/// nobody's event and is skipped by the first call that reads past it.
fn start_host(rtd: &str, warm: &str) -> Result<Host, String> {
    let h = Host::start(Path::new(rtd))?;
    let until = Instant::now() + READY_WAIT;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        match h.rx.recv_timeout(left) {
            Ok(HostEv::Line(m)) if m.ev.ev == "ready" => break,
            Ok(HostEv::Eof(_)) | Err(RecvTimeoutError::Disconnected) => {
                return Err("host exited before it was ready".into());
            }
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => break,
        }
    }
    h.send(warm).map_err(|e| e.to_string())?;
    Ok(h)
}
