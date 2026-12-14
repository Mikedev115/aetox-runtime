//! One MCP session's host: started on the first run_js, kept across calls,
//! dropped and restarted when it dies.

use super::tools::{Failure, JsResult};
use crate::cli::audit;
use crate::cli::protocol::{self, Allow, Job, Limits, Loc};
use crate::cli::rtd::{Host, HostEv};
use crate::cli::runtime_tag;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

const WALL_GRACE: Duration = Duration::from_secs(5);
const CANCEL_GRACE: Duration = Duration::from_secs(2);
const READY_WAIT: Duration = Duration::from_secs(2);
const PREWARM_WAIT: Duration = Duration::from_millis(200);
const PREWARM_N: i64 = 2;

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
    pub next_id: i64,
}

impl Session {
    pub fn new(rtd_path: String, cwd: String, audit: String, allow: Allow, stateful: Option<bool>) -> Session {
        Session { rtd_path, cwd, audit, allow, stateful, host: None, next_id: 0 }
    }

    pub fn logf(&self, msg: String) {
        eprintln!("{msg}");
    }

    pub fn close(&mut self) {
        if let Some(h) = self.host.take() {
            h.close(Duration::from_secs(2));
        }
    }

    fn ensure(&mut self) -> Result<(), String> {
        if self.host.is_some() {
            return Ok(());
        }
        let h = Host::start(Path::new(&self.rtd_path))?;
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
        h.send(r#"{"v":0,"op":"prewarm","n":2}"#).map_err(|e| e.to_string())?;
        let _ = PREWARM_N;
        let until = Instant::now() + PREWARM_WAIT;
        let res = loop {
            let left = until.saturating_duration_since(Instant::now());
            match h.rx.recv_timeout(left) {
                Ok(HostEv::Line(m)) if m.ev.ev == "prewarmed" => break Ok(()),
                Ok(HostEv::Eof(_)) | Err(RecvTimeoutError::Disconnected) => {
                    break Err("host exited during prewarm".to_string());
                }
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => {
                    self.logf(format!(
                        "aetox-rt: host did not answer prewarm in {}; running without a warm pool",
                        super::go_duration(PREWARM_WAIT.as_millis() as i64)
                    ));
                    break Ok(());
                }
            }
        };
        if res.is_ok() {
            self.host = Some(h);
        }
        res
    }

    pub fn run(&mut self, mut c: Call) -> Result<JsResult, RuntimeError> {
        if c.entry.trim().is_empty() {
            return Err(RuntimeError::new("invalid-arguments", "entry is required"));
        }
        if c.timeout_ms <= 0 {
            c.timeout_ms = 30000;
        }
        if c.max_heap_mb <= 0 {
            c.max_heap_mb = 64;
        }
        let mut cwd = c.cwd.clone();
        if cwd.is_empty() {
            cwd = self.cwd.clone();
        }
        if cwd.is_empty() {
            cwd = crate::cli::getwd();
        }
        if let Err(e) = self.ensure() {
            return Err(RuntimeError::new("host.unavailable", e));
        }
        self.next_id += 1;
        let id = self.next_id;
        let env_names = union(&self.allow.env, &c.allow_env);
        let job = Job {
            entry: entry_for_host(&c.entry),
            cwd,
            argv: c.args.clone(),
            env: env_for(&env_names),
            allow: Allow {
                fs: union(&self.allow.fs, &c.allow_fs),
                net: union(&self.allow.net, &c.allow_net),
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
        let (mut stdout, mut stderr) = (String::new(), String::new());
        loop {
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
                        "out" => {
                            stdout.push_str(&ev.text);
                            stdout.push('\n');
                        }
                        "err" => {
                            stderr.push_str(&ev.text);
                            stderr.push('\n');
                        }
                        "job.result" => {
                            return Ok(JsResult {
                                ok: ev.ok == Some(true),
                                ms: ev.ms.unwrap_or_else(elapsed),
                                runtime: runtime_tag(),
                                stdout,
                                stderr,
                                failure: None,
                            });
                        }
                        "job.error" => {
                            if cancelled && ev.code == "canceled" {
                                return Ok(killed_result("timeout", None, elapsed(), stdout, stderr));
                            }
                            return Ok(JsResult {
                                ok: false,
                                ms: ev.ms.unwrap_or_else(elapsed),
                                runtime: runtime_tag(),
                                stdout,
                                stderr,
                                failure: Some(Failure {
                                    code: ev.code,
                                    message: ev.message,
                                    loc: ev.loc,
                                    api: ev.api,
                                    alternative: ev.alternative,
                                    reason: String::new(),
                                }),
                            });
                        }
                        "job.killed" => return Ok(killed_result(&ev.reason, ev.loc, elapsed(), stdout, stderr)),
                        _ => {}
                    }
                }
                Ok(HostEv::Trip(_)) => {}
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
                    self.drop_host();
                    return Ok(killed_result("timeout", None, elapsed(), stdout, stderr));
                }
            }
        }
    }

    fn drop_host(&mut self) {
        if let Some(h) = self.host.take() {
            h.kill();
            h.wait_timeout(Duration::from_secs(3));
        }
    }
}

fn killed_result(reason: &str, loc: Option<Loc>, ms: i64, stdout: String, stderr: String) -> JsResult {
    let reason = if reason.is_empty() { "unknown" } else { reason };
    JsResult {
        ok: false,
        ms,
        runtime: runtime_tag(),
        stdout,
        stderr,
        failure: Some(Failure {
            code: "killed".into(),
            message: format!("killed: {reason}"),
            reason: reason.into(),
            loc,
            ..Default::default()
        }),
    }
}

fn union(a: &[String], b: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(a.len() + b.len());
    for v in a.iter().chain(b) {
        if !out.contains(v) {
            out.push(v.clone());
        }
    }
    out
}

fn env_for(names: &[String]) -> BTreeMap<String, String> {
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
