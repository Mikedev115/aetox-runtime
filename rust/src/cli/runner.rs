//! Drives a host: one process, jobs one at a time, a wall guard per job, and an
//! RSS watchdog that kills the host rather than letting one job take the
//! machine down with it.

use super::protocol::{self, Allow, Deterministic, Job, Limits, Loc};
use super::rtd::{self, Host, HostEv, Sampler};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const DET_CLOCK_MS: i64 = 1_700_000_000_000;
pub const DET_SEED: i64 = 42;
const WALL_GRACE: Duration = Duration::from_secs(5);
const CANCEL_GRACE: Duration = Duration::from_secs(2);
/// How often a job that can be cancelled looks at its flag.
const CANCEL_POLL: Duration = Duration::from_millis(25);

pub type EventFn = Arc<dyn Fn(&str) + Send + Sync>;
pub type ResultFn = Arc<dyn Fn(&TestResult) + Send + Sync>;

#[derive(Clone, Default)]
pub struct Options {
    pub rtd_path: PathBuf,
    pub cwd: String,
    pub timeout: Duration,
    pub heap_mb: i64,
    pub max_rss_mb: i64,
    pub deterministic: bool,
    pub allow_fs: Vec<String>,
    pub allow_net: Vec<String>,
    pub allow_env: Vec<String>,
    pub allow_run: Vec<String>,
    pub allow_native: Vec<String>,
    /// When set, the only names whose values the job gets, whatever `allow_env`
    /// says: under a `*` grant every other name reads as undefined.
    pub env_names: Option<Vec<String>>,
    /// Raised by another thread when nobody wants the job any more.
    pub cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    pub workers: usize,
    pub audit_path: String,
    pub on_event: Option<EventFn>,
    pub on_result: Option<ResultFn>,
}

/// How one job ended. `ev` is a protocol event name, or "internal" when the
/// host died without saying.
#[derive(Clone, Debug, Default)]
pub struct Terminal {
    pub ev: String,
    pub ok: bool,
    pub ms: i64,
    pub code: String,
    pub message: String,
    pub reason: String,
    pub raw: Option<String>,
    pub internal: String,
    pub loc: Option<Loc>,
}

#[derive(Clone, Debug, Default)]
pub struct TestResult {
    pub file: String,
    pub ok: bool,
    pub ms: i64,
    pub code: String,
    /// Whose failure it is (`protocol::failure_kind`); empty asks `code`.
    pub kind: String,
    pub reason: String,
    pub internal: String,
    /// The name of every test that failed; `internal` tells about the first.
    pub failed: Vec<String>,
    pub loc: Option<Loc>,
    pub via: String,
    pub skipped: i64,
}

pub struct Runner {
    opts: Options,
    host: Option<Host>,
    samp: Option<Sampler>,
    hosts: usize,
    kills: usize,
    next_id: i64,
    peak: i64,
    jobs: usize,
    job_wall: Duration,
    started: Instant,
}

impl Runner {
    pub fn new(mut opts: Options) -> Runner {
        if opts.timeout.is_zero() {
            opts.timeout = Duration::from_secs(30);
        }
        if opts.heap_mb <= 0 {
            opts.heap_mb = 64;
        }
        if opts.workers == 0 {
            opts.workers = 1;
        }
        if opts.cwd.is_empty() {
            opts.cwd = super::getwd();
        }
        Runner {
            opts,
            host: None,
            samp: None,
            hosts: 0,
            kills: 0,
            next_id: 0,
            peak: 0,
            jobs: 0,
            job_wall: Duration::ZERO,
            started: Instant::now(),
        }
    }

    pub fn hosts(&self) -> usize {
        self.hosts
    }
    pub fn kills(&self) -> usize {
        self.kills
    }
    pub fn peak_rss_mb(&self) -> i64 {
        self.peak / (1024 * 1024)
    }
    pub fn self_peak_rss_mb(&self) -> i64 {
        rtd::self_peak_rss_mb()
    }

    fn ensure_host(&mut self) -> Result<(), String> {
        if self.host.is_some() {
            return Ok(());
        }
        let h = Host::start(&self.opts.rtd_path)?;
        let s = Sampler::start(h.pid, self.opts.max_rss_mb * 1024 * 1024, h.tx.clone());
        self.host = Some(h);
        self.samp = Some(s);
        self.hosts += 1;
        Ok(())
    }

    fn emit(&self, raw: &str) {
        if let Some(f) = &self.opts.on_event {
            f(raw);
        }
    }

    pub fn close(&mut self) {
        let Some(h) = self.host.take() else { return };
        self.fold_peak();
        if let Some(mut s) = self.samp.take() {
            s.stop();
        }
        h.close(Duration::from_secs(3));
        if std::env::var_os("AETOX_TIMING").is_some() {
            eprintln!(
                "timing cli-summary jobs={} job-wall={:.2} ms run-wall={:.2} ms",
                self.jobs,
                self.job_wall.as_secs_f64() * 1e3,
                self.started.elapsed().as_secs_f64() * 1e3
            );
        }
    }

    fn fold_peak(&mut self) {
        if let Some(s) = &self.samp {
            self.peak = self.peak.max(s.peak());
        }
    }

    fn kill_host(&mut self) {
        let Some(h) = self.host.take() else { return };
        self.fold_peak();
        if let Some(mut s) = self.samp.take() {
            s.stop();
        }
        h.kill();
        let until = Instant::now() + Duration::from_secs(3);
        while !h.done.load(std::sync::atomic::Ordering::SeqCst) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(2));
        }
        h.wait_timeout(Duration::from_secs(3));
        self.kills += 1;
    }

    /// The job.start body for one entry.
    pub fn spec(&self, entry: &str, argv: &[String]) -> Job {
        let mut env = std::collections::BTreeMap::new();
        for name in self.opts.env_names.as_ref().unwrap_or(&self.opts.allow_env) {
            if name == "*" {
                for (k, v) in std::env::vars_os() {
                    if let (Some(k), Some(v)) = (k.to_str(), v.to_str()) {
                        env.insert(k.to_string(), v.to_string());
                    }
                }
                continue;
            }
            if let Ok(v) = std::env::var(name) {
                env.insert(name.clone(), v);
            }
        }
        Job {
            entry: entry_for_host(entry),
            cwd: self.opts.cwd.clone(),
            argv: argv.to_vec(),
            env,
            allow: Allow {
                fs: self.opts.allow_fs.clone(),
                net: self.opts.allow_net.clone(),
                env: self.opts.allow_env.clone(),
                run: self.opts.allow_run.clone(),
                native: self.opts.allow_native.clone(),
            },
            limits: Limits {
                heap_mb: self.opts.heap_mb,
                timeout_ms: self.opts.timeout.as_millis() as i64,
            },
            deterministic: self.opts.deterministic.then_some(Deterministic {
                clock_ms: DET_CLOCK_MS,
                seed: DET_SEED,
            }),
            audit: self.opts.audit_path.clone(),
            raw: false,
            stateful: None,
        }
    }

    /// Runs one entry and waits for how it ended.
    pub fn job(&mut self, entry: &str, argv: &[String]) -> Terminal {
        if let Err(e) = self.ensure_host() {
            return Terminal {
                ev: "internal".into(),
                internal: e,
                ..Default::default()
            };
        }
        self.next_id += 1;
        let id = self.next_id;
        let job = self.spec(entry, argv);
        if !self.opts.audit_path.is_empty() {
            if let Err(e) = super::audit::write_job(&self.opts.audit_path, id, &job) {
                eprintln!("aetox-rt: audit record {}: {}", self.opts.audit_path, e);
            }
        }
        let sent = Instant::now();
        let line = protocol::start_op(id, &job);
        if let Err(e) = self.host.as_ref().unwrap().send(&line) {
            return self.host_gone(id, Instant::now(), Some(e.to_string()));
        }
        let gen = self.samp.as_ref().unwrap().arm();
        let t = self.wait_job(id, gen);
        if let Some(s) = &self.samp {
            s.disarm();
        }
        self.jobs += 1;
        self.job_wall += sent.elapsed();
        t
    }

    fn wait_job(&mut self, id: i64, gen: u64) -> Terminal {
        let start = Instant::now();
        let mut deadline = start + self.opts.timeout + WALL_GRACE;
        let mut cancelled = false;
        loop {
            let now = Instant::now();
            let mut wait = deadline.saturating_duration_since(now);
            if let Some(c) = &self.opts.cancel {
                if c.load(std::sync::atomic::Ordering::SeqCst) {
                    let ms = start.elapsed().as_millis() as i64;
                    self.kill_host();
                    return Terminal { ev: "job.killed".into(), reason: "canceled".into(), ms, ..Default::default() };
                }
                wait = wait.min(CANCEL_POLL);
            }
            let got = self.host.as_ref().unwrap().rx.recv_timeout(wait);
            match got {
                Ok(HostEv::Line(msg)) => {
                    let ev = &msg.ev;
                    if ev.id != 0 && ev.id != id {
                        continue;
                    }
                    let ms = |m: Option<i64>| m.unwrap_or_else(|| start.elapsed().as_millis() as i64);
                    match ev.ev.as_str() {
                        "job.result" => {
                            return Terminal {
                                ev: "job.result".into(),
                                ok: ev.ok == Some(true),
                                ms: ms(ev.ms),
                                raw: Some(msg.raw),
                                ..Default::default()
                            }
                        }
                        "job.error" => {
                            if cancelled && ev.code == "canceled" {
                                return Terminal {
                                    ev: "job.killed".into(),
                                    reason: "timeout".into(),
                                    ms: start.elapsed().as_millis() as i64,
                                    ..Default::default()
                                };
                            }
                            return Terminal {
                                ev: "job.error".into(),
                                code: ev.code.clone(),
                                message: ev.message.clone(),
                                ms: ms(ev.ms),
                                loc: ev.loc.clone(),
                                raw: Some(msg.raw),
                                ..Default::default()
                            };
                        }
                        "job.killed" => {
                            return Terminal {
                                ev: "job.killed".into(),
                                reason: ev.reason.clone(),
                                ms: ms(ev.ms),
                                raw: Some(msg.raw),
                                ..Default::default()
                            }
                        }
                        _ => self.emit(&msg.raw),
                    }
                }
                Ok(HostEv::Eof(err)) => return self.host_gone_after_eof(id, start, err),
                Ok(HostEv::Trip(g)) => {
                    if g != gen {
                        continue;
                    }
                    let ms = start.elapsed().as_millis() as i64;
                    self.kill_host();
                    return Terminal {
                        ev: "job.killed".into(),
                        reason: "rss".into(),
                        ms,
                        ..Default::default()
                    };
                }
                Ok(HostEv::Cancel) => {}
                Err(_) if Instant::now() < deadline => {}
                Err(_) => {
                    if !cancelled {
                        cancelled = true;
                        let _ = self.host.as_ref().unwrap().send(&protocol::cancel_op(id));
                        deadline = Instant::now() + CANCEL_GRACE;
                        eprintln!(
                            "aetox-rt: job {} passed its wall guard ({}), sent job.cancel",
                            id,
                            super::units::go_duration_string(self.opts.timeout + WALL_GRACE)
                        );
                        continue;
                    }
                    let ms = start.elapsed().as_millis() as i64;
                    self.kill_host();
                    return Terminal {
                        ev: "job.killed".into(),
                        reason: "timeout".into(),
                        ms,
                        ..Default::default()
                    };
                }
            }
        }
    }

    /// The host stopped talking after `send` failed: read what it already wrote.
    fn host_gone(&mut self, id: i64, start: Instant, send_err: Option<String>) -> Terminal {
        let mut read_err = None;
        let until = Instant::now() + Duration::from_secs(5);
        let mut term = None;
        loop {
            let wait = until.saturating_duration_since(Instant::now());
            match self.host.as_ref().unwrap().rx.recv_timeout(wait) {
                Ok(HostEv::Line(msg)) => {
                    if term.is_none() {
                        term = terminal_of(&msg, id, start);
                    }
                }
                Ok(HostEv::Eof(e)) => {
                    read_err = e;
                    break;
                }
                Ok(HostEv::Trip(_) | HostEv::Cancel) => {}
                Err(_) => break,
            }
        }
        self.finish_gone(id, start, term, read_err, send_err)
    }

    fn host_gone_after_eof(&mut self, id: i64, start: Instant, read_err: Option<String>) -> Terminal {
        self.finish_gone(id, start, None, read_err, None)
    }

    fn finish_gone(
        &mut self,
        _id: i64,
        start: Instant,
        term: Option<Terminal>,
        read_err: Option<String>,
        send_err: Option<String>,
    ) -> Terminal {
        let tripped = self.samp.as_ref().is_some_and(|s| s.tripped());
        if tripped && term.is_none() {
            self.kill_host();
            return Terminal {
                ev: "job.killed".into(),
                reason: "rss".into(),
                ms: start.elapsed().as_millis() as i64,
                ..Default::default()
            };
        }
        if let Some(t) = term {
            self.kill_host();
            return t;
        }
        let exit_str = {
            let h = self.host.as_ref().unwrap();
            if h.wait_timeout(Duration::from_secs(1)) {
                h.exit_string()
            } else {
                String::new()
            }
        };
        self.kill_host();
        let mut msg = "aetox-rtd exited without a terminal event".to_string();
        if !exit_str.is_empty() {
            msg = format!(
                "aetox-rtd exited without a terminal event ({}); its stderr has the reason",
                exit_str
            );
        }
        if let Some(e) = read_err {
            msg = e;
        }
        if send_err.is_some() {
            msg = "aetox-rtd stopped reading before the job started".into();
            if !exit_str.is_empty() {
                msg = format!("aetox-rtd stopped reading before the job started ({})", exit_str);
            }
        }
        Terminal {
            ev: "internal".into(),
            internal: msg,
            ms: start.elapsed().as_millis() as i64,
            ..Default::default()
        }
    }

    /// Runs one file and folds the terminal event into a result.
    fn test_file(&mut self, f: &str) -> (TestResult, Option<String>) {
        let term = self.job(f, &[]);
        let mut res = TestResult {
            file: f.to_string(),
            ms: term.ms,
            ..Default::default()
        };
        match term.ev.as_str() {
            "job.result" => {
                res.ok = term.ok;
                if !term.ok {
                    res.code = "not-ok".into();
                }
            }
            "job.error" => {
                res.code = term.code.clone();
                res.loc = term.loc.clone();
                if res.code.is_empty() {
                    res.code = "error".into();
                }
            }
            "job.killed" => {
                res.reason = term.reason.clone();
                res.code = format!("killed:{}", term.reason);
            }
            _ => {
                res.code = "internal".into();
                res.internal = term.internal.clone();
            }
        }
        if !res.ok && res.code.is_empty() {
            res.code = "failed".into();
        }
        let mut err = None;
        if term.ev == "internal" {
            eprintln!("aetox-rt: {}: {}", f, term.internal);
            if let Err(e) = self.ensure_host() {
                err = Some(format!("restart aetox-rtd: {}", e));
            }
        }
        (res, err)
    }

    fn emit_result(&self, res: &TestResult) {
        if let Some(f) = &self.opts.on_result {
            f(res);
        }
    }

    /// Runs every file; with workers > 1, that many hosts at once. Results come
    /// back in file order.
    pub fn test(&mut self, files: &[String]) -> (Vec<TestResult>, Option<String>) {
        let n = self.opts.workers.max(1).min(files.len());
        if n <= 1 {
            let mut out = Vec::with_capacity(files.len());
            for f in files {
                let (res, err) = self.test_file(f);
                self.emit_result(&res);
                out.push(res);
                if err.is_some() {
                    return (out, err);
                }
            }
            return (out, None);
        }
        self.test_parallel(files, n)
    }

    fn test_parallel(&mut self, files: &[String], n: usize) -> (Vec<TestResult>, Option<String>) {
        let out: Mutex<Vec<TestResult>> = Mutex::new(vec![TestResult::default(); files.len()]);
        let next = Mutex::new(0usize);
        let first_err: Mutex<Option<String>> = Mutex::new(None);
        let mut others: Vec<Runner> = (1..n)
            .map(|_| {
                let mut o = self.opts.clone();
                o.workers = 1;
                Runner::new(o)
            })
            .collect();
        let on_result = self.opts.on_result.clone();
        {
            let mut all: Vec<&mut Runner> = vec![self];
            all.extend(others.iter_mut());
            std::thread::scope(|sc| {
                for rn in all {
                    let (out, next, first_err, on_result) = (&out, &next, &first_err, on_result.clone());
                    sc.spawn(move || loop {
                        let i = {
                            let mut g = next.lock().unwrap();
                            if *g >= files.len() || first_err.lock().unwrap().is_some() {
                                return;
                            }
                            *g += 1;
                            *g - 1
                        };
                        let (res, err) = rn.test_file(&files[i]);
                        if let Some(f) = &on_result {
                            f(&res);
                        }
                        out.lock().unwrap()[i] = res;
                        if let Some(e) = err {
                            let mut g = first_err.lock().unwrap();
                            if g.is_none() {
                                *g = Some(e);
                            }
                            return;
                        }
                    });
                }
            });
        }
        for mut rn in others {
            rn.close();
            self.peak += rn.peak;
            self.hosts += 1;
        }
        (out.into_inner().unwrap(), first_err.into_inner().unwrap())
    }
}

fn terminal_of(msg: &rtd::Msg, id: i64, start: Instant) -> Option<Terminal> {
    let ev = &msg.ev;
    if ev.id != 0 && ev.id != id {
        return None;
    }
    let ms = ev.ms.unwrap_or_else(|| start.elapsed().as_millis() as i64);
    match ev.ev.as_str() {
        "job.result" => Some(Terminal {
            ev: "job.result".into(),
            ok: ev.ok == Some(true),
            ms,
            raw: Some(msg.raw.clone()),
            ..Default::default()
        }),
        "job.error" => Some(Terminal {
            ev: "job.error".into(),
            code: ev.code.clone(),
            message: ev.message.clone(),
            ms,
            raw: Some(msg.raw.clone()),
            loc: ev.loc.clone(),
            ..Default::default()
        }),
        "job.killed" => Some(Terminal {
            ev: "job.killed".into(),
            reason: ev.reason.clone(),
            ms,
            raw: Some(msg.raw.clone()),
            ..Default::default()
        }),
        _ => None,
    }
}

/// A bare relative path gets a "./" so the host resolves it against the job's
/// cwd instead of reading it as a package name.
pub fn entry_for_host(p: &str) -> String {
    if p.is_empty() || Path::new(p).is_absolute() || p.starts_with("./") || p.starts_with("../") {
        return p.to_string();
    }
    format!("./{}", p)
}

const TEST_EXTS: [&str; 4] = ["ts", "mts", "js", "mjs"];
const SKIP_DIRS: [&str; 6] = ["node_modules", "dist", "build", ".svelte-kit", ".aetox-rt", ".git"];

fn test_ext(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| TEST_EXTS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// Test files under root, skipping generated and installed trees and any
/// dot-directory, sorted by path in byte order.
pub fn discover(root: &str) -> Result<Vec<String>, String> {
    let md = std::fs::metadata(root).map_err(|e| super::io_err(Path::new(root), e))?;
    if !md.is_dir() {
        if !test_ext(Path::new(root)) {
            return Err(format!("{} is not a .ts/.mts/.js/.mjs file", root));
        }
        return Ok(vec![root.to_string()]);
    }
    let mut files = Vec::new();
    walk(&super::clean(root), &mut files)?;
    files.sort();
    Ok(files)
}

/// filepath.WalkDir's order and its path spelling: root as cleaned, then
/// filepath.Join of each name.
fn walk(dir: &str, out: &mut Vec<String>) -> Result<(), String> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| super::io_err(Path::new(dir), e))?
        .filter_map(|e| e.ok())
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        let p = super::join(&[dir, &name]);
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            if name.starts_with('.') || SKIP_DIRS.contains(&name.as_str()) {
                continue;
            }
            walk(&p, out)?;
        } else if test_ext(Path::new(&p)) {
            out.push(p);
        }
    }
    Ok(())
}
