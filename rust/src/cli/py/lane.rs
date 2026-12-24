use super::super::flag::FlagSet;
use super::super::sandbox_win::spawn::{self, Contained, Container, Grants, Limits};
use super::super::{failf, json_line, println_line, runtime_tag, units, PROTOCOL_V};
use super::home::{self, Home};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Kept of each stream of a session's job; the rest is read and dropped.
const KEEP: usize = 1 << 20;
/// How long an interpreter may take to start and to import.
const BOOT: Duration = Duration::from_secs(120);

/// How a scratch folder in TEMP is named, before "PID-NUMBER".
const SCRATCH: &str = "aetox-py-";

/// Set by Ctrl-C. The grants on the person's folders have to be taken back, so
/// the process ends by its own way out and not where it stands.
static STOP: AtomicBool = AtomicBool::new(false);

extern "system" fn on_ctrl(_: u32) -> i32 {
    STOP.store(true, Ordering::SeqCst);
    1
}

#[link(name = "kernel32")]
extern "system" {
    fn SetConsoleCtrlHandler(f: extern "system" fn(u32) -> i32, add: i32) -> i32;
}

/// The interpreters that are ready or on their way. They are made on threads
/// of their own: making one takes longer than a small job does.
struct Lane {
    pool: VecDeque<JoinHandle<Result<Warm, String>>>,
    make: Arc<Make>,
    size: usize,
}

/// What every interpreter of a lane is made with. The grants end with it, after
/// the last thread that still makes one.
struct Make {
    grants: Grants,
    home: Home,
    preload: Vec<String>,
    env: Vec<String>,
    cwd: Option<PathBuf>,
    limits: Limits,
    made: AtomicU64,
}

impl Drop for Lane {
    fn drop(&mut self) {
        for h in self.pool.drain(..) {
            drop(h.join());
        }
    }
}

/// An interpreter that waits for its job, in a container of its own: a later
/// job finds neither its files nor its container's TEMP.
struct Warm {
    p: Contained,
    scratch: PathBuf,
    _container: Container,
    /// None once it has said that it is ready.
    ready: Option<Receiver<Result<(), String>>>,
    out: Option<JoinHandle<Kept>>,
    err: Option<JoinHandle<Kept>>,
}

impl Drop for Warm {
    fn drop(&mut self) {
        self.p.kill();
        let _ = std::fs::remove_dir_all(&self.scratch);
    }
}

#[derive(Default)]
struct Kept {
    bytes: Vec<u8>,
    cut: bool,
}

impl Kept {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).replace("\r\n", "\n")
    }
}

struct Job<'a> {
    name: &'a str,
    code: &'a str,
    argv: &'a [String],
}

enum End {
    Exit(i32),
    Killed(&'static str),
}

struct Done {
    end: End,
    ms: u64,
    peak_mb: u64,
    cpu_ms: u64,
    out: Kept,
    err: Kept,
}

impl Make {
    fn start(&self, through: bool) -> Result<Warm, String> {
        let n = self.made.fetch_add(1, Ordering::SeqCst) + 1;
        let scratch = std::env::temp_dir().join(format!("{}{}-{}", SCRATCH, std::process::id(), n));
        std::fs::create_dir_all(&scratch).map_err(|e| format!("{}: {}", scratch.display(), e))?;
        let s = scratch.to_string_lossy();
        let mut env = self.env.clone();
        // LOCALAPPDATA has to be there: Windows points it and TEMP into the
        // container's own folder, and refuses to start without it.
        env.extend(["USERPROFILE", "LOCALAPPDATA"].iter().map(|k| format!("{}={}", k, s)));
        // -I: no PYTHON* variables, no user packages, not the current folder.
        let mut argv = vec![self.home.exe.to_string_lossy().into_owned()];
        argv.extend(["-I", "-B", "-X", "utf8"].map(String::from));
        argv.push(self.home.boot.to_string_lossy().into_owned());
        argv.extend(self.preload.iter().cloned());
        let name = container_name(std::process::id(), n);
        let spawned = Container::new(&name).and_then(|c| {
            c.allow_scratch(&scratch)?;
            let p = c.spawn(&argv, self.cwd.as_deref().unwrap_or(&scratch), &env, &self.limits, &self.grants)?;
            Ok((p, c))
        });
        let (mut p, container) = match spawned {
            Ok(x) => x,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&scratch);
                return Err(e);
            }
        };
        let (tx, ready) = channel();
        let stdout = p.stdout.take().expect("a new process has its pipes");
        let stderr = p.stderr.take().expect("a new process has its pipes");
        let out = std::thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            let mut line = String::new();
            let _ = r.read_line(&mut line);
            let _ = tx.send(first_answer(&line));
            keep(r, through.then(|| Box::new(std::io::stdout()) as Box<dyn Write>))
        });
        let err = std::thread::spawn(move || keep(stderr, through.then(|| Box::new(std::io::stderr()) as Box<dyn Write>)));
        Ok(Warm { p, scratch, _container: container, ready: Some(ready), out: Some(out), err: Some(err) })
    }

}

impl Lane {
    fn fill(&mut self) {
        while self.pool.len() < self.size {
            let make = self.make.clone();
            self.pool.push_back(std::thread::spawn(move || make.start(false)));
        }
    }

    /// The oldest one, with its imports done.
    fn take(&mut self) -> Result<Warm, String> {
        self.fill();
        let made = self.pool.pop_front().map(|h| h.join());
        let mut w = made.and_then(|r| r.ok()).unwrap_or_else(|| Err("the thread that starts interpreters failed".into()))?;
        w.ready()?;
        Ok(w)
    }
}

fn container_name(pid: u32, n: u64) -> String {
    format!("Aetox.Runtime.Python.{}.{}", pid, n)
}

/// Clears what a killed lane could not: its scratch folders and the profiles of
/// their containers. The names carry the process, and only a dead one's go.
fn sweep() {
    let Ok(dir) = std::fs::read_dir(std::env::temp_dir()) else { return };
    for e in dir.flatten() {
        let name = e.file_name();
        let ids = name.to_str().and_then(|n| n.strip_prefix(SCRATCH)).and_then(|n| n.split_once('-'));
        let Some((Ok(pid), Ok(n))) = ids.map(|(p, n)| (p.parse(), n.parse())) else { continue };
        if !spawn::alive(pid) {
            spawn::forget(&container_name(pid, n));
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

fn first_answer(line: &str) -> Result<(), String> {
    #[derive(Deserialize)]
    struct Boot {
        ready: bool,
        #[serde(default)]
        error: String,
    }
    match serde_json::from_str::<Boot>(line) {
        Ok(b) if b.ready => Ok(()),
        Ok(b) => Err(b.error),
        Err(_) => Err(String::new()),
    }
}

fn keep(mut r: impl Read, mut through: Option<Box<dyn Write>>) -> Kept {
    let mut k = Kept::default();
    let mut buf = [0u8; 16 * 1024];
    while let Ok(n) = r.read(&mut buf) {
        if n == 0 {
            break;
        }
        if let Some(w) = &mut through {
            let _ = w.write_all(&buf[..n]).and_then(|()| w.flush());
            continue;
        }
        let take = n.min(KEEP - k.bytes.len());
        k.bytes.extend_from_slice(&buf[..take]);
        k.cut |= take < n;
    }
    k
}

impl Warm {
    /// Waits until its imports are done.
    fn ready(&mut self) -> Result<(), String> {
        let until = Instant::now() + BOOT;
        while let Some(ready) = &self.ready {
            match ready.recv_timeout(Duration::from_millis(50)) {
                Ok(Ok(())) => self.ready = None,
                Ok(Err(e)) if !e.is_empty() => return Err(format!("preload: {}", e)),
                Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => {
                    self.p.kill();
                    let why = self.err.take().and_then(|h| h.join().ok()).unwrap_or_default().text();
                    let code = self.p.wait(0).unwrap_or(-1);
                    return Err(format!("the interpreter did not start (exit 0x{:08X}): {}", code as u32, why.trim()));
                }
                Err(RecvTimeoutError::Timeout) if STOP.load(Ordering::SeqCst) => return Err("canceled".into()),
                Err(RecvTimeoutError::Timeout) if Instant::now() > until => {
                    return Err(format!("the interpreter was not ready after {} s", BOOT.as_secs()))
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        Ok(())
    }

    /// Hands the job over; `finish` waits for it. Apart, so that a session can
    /// start the next interpreter while this one already works.
    fn send(&mut self, job: &Job) -> Instant {
        #[derive(Serialize)]
        struct Line<'a> {
            name: &'a str,
            argv: &'a [String],
            code: &'a str,
        }
        let t0 = Instant::now();
        let mut line = serde_json::to_vec(&Line { name: job.name, argv: job.argv, code: job.code }).unwrap_or_default();
        line.push(b'\n');
        // Written beside the wait: a job larger than the pipe must not hold
        // its own deadline up. The pipe is closed after it, so input() ends.
        if let Some(mut f) = self.p.stdin.take() {
            std::thread::spawn(move || {
                let _ = f.write_all(&line);
            });
        }
        t0
    }

    fn finish(&mut self, t0: Instant, timeout: Duration) -> Done {
        let end = loop {
            let left = timeout.saturating_sub(t0.elapsed());
            if let Some(code) = self.p.wait(left.as_millis().min(50) as u32) {
                break End::Exit(code);
            }
            if STOP.load(Ordering::SeqCst) {
                break End::Killed("canceled");
            }
            if left.is_zero() {
                break End::Killed("timeout");
            }
        };
        let ms = t0.elapsed().as_millis() as u64;
        // Also after an exit: what it started may still hold the pipes.
        self.p.kill();
        let join = |h: &mut Option<JoinHandle<Kept>>| h.take().and_then(|h| h.join().ok()).unwrap_or_default();
        let (out, err) = (join(&mut self.out), join(&mut self.err));
        let u = self.p.usage();
        Done { end, ms, peak_mb: u.peak >> 20, cpu_ms: u.cpu_ms, out, err }
    }
}

/// A folder that may be opened to the job. Granting one rewrites the ACL of
/// everything below it, so the roots of this computer are refused.
fn grantable(path: &str) -> Result<PathBuf, String> {
    let real = std::fs::canonicalize(path).map_err(|e| format!("--allow-fs={}: {}", path, e))?;
    let system = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramData", "USERPROFILE"];
    let too_wide = system
        .iter()
        .filter_map(std::env::var_os)
        .filter_map(|v| std::fs::canonicalize(v).ok())
        .any(|s| s.starts_with(&real));
    if real.parent().is_none() || too_wide {
        return Err(format!("--allow-fs={}: too wide, name a project folder", path));
    }
    Ok(real)
}

pub fn cmd(args: &[String]) -> i32 {
    let mut fs = FlagSet::new();
    fs.bool("session", false);
    fs.string("c", "");
    fs.string("python", "python");
    fs.list("with");
    fs.list("preload");
    fs.list("allow-fs");
    fs.list("allow-env");
    fs.string("cwd", "");
    fs.string("timeout", "30s");
    fs.string("max-memory", "1024MB");
    fs.int("max-procs", 1);
    fs.int("pool", 1);
    if let Err(e) = fs.parse(args) {
        failf(format!("py: {}", e));
        return 2;
    }
    let session = fs.get_bool("session");
    let rest = fs.args().to_vec();
    let bad = ["max-procs", "pool"].iter().find(|k| fs.get_int(k) < 1);
    if let Some(k) = bad {
        failf(format!("py: --{} must be at least 1", k));
        return 2;
    }
    let program = if session {
        None
    } else if fs.visited("c") {
        Some(("<string>".to_string(), fs.get_str("c"), rest))
    } else if let Some(f) = rest.first() {
        match std::fs::read_to_string(f) {
            Ok(code) => Some((f.clone(), code, rest[1..].to_vec())),
            Err(e) => {
                failf(format!("py: {}: {}", f, e));
                return 2;
            }
        }
    } else {
        failf("py: want a FILE.py, -c CODE or --session");
        return 2;
    };
    let (timeout, memory) = match (units::duration(&fs.get_str("timeout")), units::size_mb(&fs.get_str("max-memory"))) {
        (Ok(t), Ok(m)) if !t.is_zero() && m > 0 => (t, (m as u64) << 20),
        (Err(e), _) | (_, Err(e)) => {
            failf(format!("py: {}", e));
            return 2;
        }
        _ => {
            failf("py: --timeout and --max-memory must be above zero");
            return 2;
        }
    };
    let mut lane = match open(&fs, memory) {
        Ok(l) => l,
        Err(e) => {
            failf(format!("py: {}", e));
            return 2;
        }
    };
    match program {
        None => serve(&mut lane, timeout),
        Some((name, code, argv)) => {
            let started = lane.make.start(true).and_then(|mut w| w.ready().map(|()| w));
            match started {
                Err(e) => {
                    failf(format!("py: {}", e));
                    2
                }
                Ok(mut w) => {
                    let t0 = w.send(&Job { name: &name, code: &code, argv: &argv });
                    match w.finish(t0, timeout).end {
                        End::Exit(code) => code,
                        End::Killed(why) => {
                            failf(format!("py: killed: {}", why));
                            1
                        }
                    }
                }
            }
        }
    }
}

fn open(fs: &FlagSet, memory: u64) -> Result<Lane, String> {
    unsafe { SetConsoleCtrlHandler(on_ctrl, 1) };
    sweep();
    let split = |k: &str| -> Vec<String> {
        fs.get_list(k).iter().flat_map(|v| v.split(',')).map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
    };
    let grants = split("allow-fs").iter().map(|p| grantable(p)).collect::<Result<Vec<_>, _>>()?;
    let cwd = match fs.get_str("cwd") {
        d if d.is_empty() => None,
        d => {
            let real = std::fs::canonicalize(&d).map_err(|e| format!("--cwd={}: {}", d, e))?;
            if !grants.iter().any(|g| real.starts_with(g)) {
                return Err(format!("denied: fs {} (--cwd needs an --allow-fs that covers it)", d));
            }
            Some(real)
        }
    };
    let home = home::open(&fs.get_str("python"), &split("with"))?;
    let mut env: Vec<String> = ["SystemRoot", "windir", "SystemDrive", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE"]
        .iter()
        .filter_map(|k| std::env::var(k).ok().map(|v| format!("{}={}", k, v)))
        .collect();
    for k in split("allow-env") {
        if let Ok(v) = std::env::var(&k) {
            env.push(format!("{}={}", k, v));
        }
    }
    let mut granted = Grants::new(&format!("aetoxRuntimePython{}", std::process::id()))?;
    for g in &grants {
        granted.allow(&g.to_string_lossy())?;
    }
    let make = Make {
        grants: granted,
        home,
        preload: split("preload"),
        env,
        cwd,
        limits: Limits { memory, processes: fs.get_int("max-procs") as u32 },
        made: AtomicU64::new(0),
    };
    Ok(Lane { pool: VecDeque::new(), make: Arc::new(make), size: fs.get_int("pool") as usize })
}

// ---------------------------------------------------------------- session

#[derive(Deserialize)]
struct Op {
    op: String,
    #[serde(default)]
    id: i64,
    #[serde(default)]
    job: Option<OpJob>,
}

#[derive(Deserialize)]
struct OpJob {
    code: String,
    #[serde(default)]
    argv: Vec<String>,
    #[serde(default)]
    limits: OpLimits,
}

#[derive(Deserialize, Default)]
struct OpLimits {
    timeout_ms: Option<u64>,
}

#[derive(Serialize)]
struct Answer<'a> {
    v: i64,
    ev: &'a str,
    id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    ok: Option<bool>,
    #[serde(skip_serializing_if = "str::is_empty")]
    reason: &'a str,
    #[serde(skip_serializing_if = "String::is_empty")]
    code: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    message: String,
    ms: u64,
    cpu_ms: u64,
    peak_mb: u64,
    stdout: String,
    stderr: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    truncated: bool,
}

fn answer(id: i64, d: Done) -> String {
    let (ev, ok, reason, code) = match d.end {
        End::Exit(0) => ("job.result", Some(true), "", String::new()),
        End::Exit(c) => ("job.error", None, "", format!("exit:{}", c)),
        End::Killed(why) => ("job.killed", None, why, String::new()),
    };
    let stderr = d.err.text();
    let message = if ev == "job.error" { stderr.trim_end().lines().last().unwrap_or_default().to_string() } else { String::new() };
    json_line(&Answer {
        v: PROTOCOL_V,
        ev,
        id,
        ok,
        reason,
        code,
        message,
        ms: d.ms,
        cpu_ms: d.cpu_ms,
        peak_mb: d.peak_mb,
        stdout: d.out.text(),
        stderr,
        truncated: d.out.cut || d.err.cut,
    })
}

fn refuse(id: i64, code: &str, message: &str) {
    #[derive(Serialize)]
    struct L<'a> {
        v: i64,
        ev: &'a str,
        id: i64,
        code: &'a str,
        message: &'a str,
    }
    println_line(&json_line(&L { v: PROTOCOL_V, ev: "job.error", id, code, message }));
}

fn serve(lane: &mut Lane, timeout: Duration) -> i32 {
    #[derive(Serialize)]
    struct Ready<'a> {
        v: i64,
        ev: &'a str,
        runtime: String,
        python: &'a str,
        sandbox: &'a str,
        preload: &'a [String],
    }
    // The first one is waited for: a preload that fails is a wrong command
    // line, and it is said before a job is taken.
    let mut first = match lane.take() {
        Ok(w) => Some(w),
        Err(e) => {
            failf(format!("py: {}", e));
            return 2;
        }
    };
    println_line(&json_line(&Ready {
        v: PROTOCOL_V,
        ev: "ready",
        runtime: runtime_tag(),
        python: &lane.make.home.version,
        sandbox: "appcontainer",
        preload: &lane.make.preload,
    }));
    let (tx, lines) = channel::<String>();
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines() {
            let Ok(l) = l else { break };
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    loop {
        let line = match lines.recv_timeout(Duration::from_millis(100)) {
            Ok(l) => l,
            Err(RecvTimeoutError::Timeout) if !STOP.load(Ordering::SeqCst) => continue,
            Err(_) => return 0,
        };
        if line.trim().is_empty() {
            continue;
        }
        let op: Op = match serde_json::from_str(&line) {
            Ok(o) => o,
            Err(e) => {
                refuse(0, "protocol", &e.to_string());
                continue;
            }
        };
        let job = match (op.op.as_str(), op.job) {
            ("shutdown", _) => return 0,
            ("job.start", Some(j)) => j,
            ("job.start", None) => {
                refuse(op.id, "protocol", "job.start without a job");
                continue;
            }
            (other, _) => {
                refuse(op.id, "protocol", &format!("unknown op {}", other));
                continue;
            }
        };
        let mut w = match first.take().map(Ok).unwrap_or_else(|| lane.take()) {
            Ok(w) => w,
            Err(e) => {
                refuse(op.id, "start", &e);
                continue;
            }
        };
        let t0 = w.send(&Job { name: "<job>", code: &job.code, argv: &job.argv });
        // The next one starts now and imports while this job runs.
        lane.fill();
        let d = w.finish(t0, job.limits.timeout_ms.map(Duration::from_millis).unwrap_or(timeout));
        println_line(&answer(op.id, d));
        // Its folder and its container go after the answer, not before it.
        drop(w);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn the_roots_of_the_computer_are_not_granted() {
        for k in ["SystemRoot", "USERPROFILE", "ProgramFiles"] {
            let dir = std::env::var(k).unwrap();
            assert!(grantable(&dir).is_err(), "{dir}");
            let above = Path::new(&dir).ancestors().last().unwrap().to_string_lossy().into_owned();
            assert!(grantable(&above).is_err(), "{above}");
        }
        assert!(grantable(&std::env::temp_dir().to_string_lossy()).is_ok());
    }

    #[test]
    fn a_stream_is_kept_to_its_limit_and_read_to_its_end() {
        let k = keep(&vec![b'x'; KEEP + 5][..], None);
        assert_eq!((k.bytes.len(), k.cut), (KEEP, true));
        let k = keep(&b"a\r\nb"[..], None);
        assert_eq!((k.text().as_str(), k.cut), ("a\nb", false));
    }

    #[test]
    fn an_exit_code_is_an_error_with_its_last_line() {
        let d = Done { end: End::Exit(1), ms: 1, peak_mb: 2, cpu_ms: 3, out: Kept::default(), err: Kept { bytes: b"Traceback\nValueError: no\n".to_vec(), cut: false } };
        let v: serde_json::Value = serde_json::from_str(&answer(7, d)).unwrap();
        assert_eq!((v["ev"].as_str(), v["code"].as_str(), v["message"].as_str()), (Some("job.error"), Some("exit:1"), Some("ValueError: no")));
    }
}
