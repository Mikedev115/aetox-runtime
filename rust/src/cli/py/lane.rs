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
use std::sync::{Arc, Mutex};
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
pub struct Lane {
    pool: VecDeque<JoinHandle<Result<Warm, String>>>,
    make: Arc<Make>,
    /// How many wait when jobs come one by one, and how many now.
    size: usize,
    now: usize,
    last: Instant,
}

/// What every interpreter of a lane is made with. The grants end with it, after
/// the last thread that still makes one.
struct Make {
    grants: Grants,
    home: Home,
    with: Vec<PathBuf>,
    preload: Vec<String>,
    /// What the jobs before imported: the next one mostly imports it again.
    guess: Mutex<VecDeque<Want>>,
    env: Vec<String>,
    cwd: Option<PathBuf>,
    limits: Limits,
    made: AtomicU64,
}

/// What one job's code imports.
#[derive(Clone, Default, PartialEq)]
struct Want {
    path: Vec<String>,
    modules: Vec<String>,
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
        let t0 = Instant::now();
        self.p.kill();
        let _ = std::fs::remove_dir_all(&self.scratch);
        timing("cleared", t0);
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
    path: &'a [String],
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
        let mut path: Vec<String> = self.with.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        let mut guess: Vec<String> = Vec::new();
        for w in self.guess.lock().unwrap().iter() {
            path.extend(w.path.iter().filter(|p| !path.contains(p)).cloned().collect::<Vec<_>>());
            guess.extend(w.modules.iter().filter(|m| !guess.contains(m)).cloned().collect::<Vec<_>>());
        }
        argv.extend([path.join("\n"), self.preload.join("\n"), guess.join("\n")]);
        let name = container_name(std::process::id(), n);
        let t0 = Instant::now();
        let spawned = Container::new(&name).and_then(|c| {
            timing("container", t0);
            c.allow_scratch(&scratch)?;
            timing("scratch", t0);
            let p = c.spawn(&argv, self.cwd.as_deref().unwrap_or(&scratch), &env, &self.limits, &self.grants)?;
            timing("process", t0);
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

impl Make {
    /// The packages `code` imports, copied where they are new. One that cannot
    /// be is left for the job to miss: Python says best which import failed.
    fn want(&self, code: &str) -> Want {
        let (packages, modules) = self.home.wanted(code);
        match self.home.packages(&packages) {
            Ok(p) => Want { path: p.iter().map(|p| p.to_string_lossy().into_owned()).collect(), modules },
            Err(e) => {
                failf(format!("py: {}", e));
                Want::default()
            }
        }
    }

    fn learn(&self, w: &Want) {
        // These two do something when they are imported.
        let modules: Vec<String> = w.modules.iter().filter(|m| !matches!(m.as_str(), "this" | "antigravity")).cloned().collect();
        if modules.is_empty() {
            return;
        }
        let w = Want { path: w.path.clone(), modules };
        let mut g = self.guess.lock().unwrap();
        g.retain(|x| *x != w);
        g.push_front(w);
        g.truncate(3);
    }
}

impl Lane {
    fn fill(&mut self) {
        while self.pool.len() < self.now {
            let make = self.make.clone();
            self.pool.push_back(std::thread::spawn(move || make.start(false)));
        }
    }

    /// The oldest one, with its imports done.
    fn take(&mut self) -> Result<Warm, String> {
        // Jobs that come faster than one interpreter starts get more of them at
        // once; a pause gives the memory back.
        if self.last.elapsed() > Duration::from_secs(3) {
            self.now = self.size;
        }
        self.fill();
        let t0 = Instant::now();
        let made = self.pool.pop_front().map(|h| h.join());
        let mut w = made.and_then(|r| r.ok()).unwrap_or_else(|| Err("the thread that starts interpreters failed".into()))?;
        w.ready()?;
        if t0.elapsed() > Duration::from_millis(30) && self.last.elapsed() < Duration::from_secs(3) {
            self.now = (self.now + 1).min(self.size.max(4));
        }
        self.last = Instant::now();
        Ok(w)
    }

    /// One job in a session: what its code imports, an interpreter for it, and
    /// the next one on its way while it runs.
    fn job(&mut self, code: &str, argv: &[String], timeout: Duration, first: Option<Warm>, stop: &AtomicBool) -> Result<(Done, Warm), String> {
        let want = self.make.want(code);
        let mut w = match first {
            Some(w) => w,
            None => self.take()?,
        };
        let t0 = w.send(&Job { name: "<job>", code, argv, path: &want.path });
        self.make.learn(&want);
        self.fill();
        let d = w.finish(t0, timeout, stop);
        Ok((d, w))
    }
}

fn timing(what: &str, t0: Instant) {
    static ON: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("AETOX_TIMING").is_some());
    if *ON {
        eprintln!("timing py {:12} {:7.1} ms", what, t0.elapsed().as_secs_f64() * 1000.0);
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
    match line.trim_end() {
        "ready" => Ok(()),
        l => Err(l.strip_prefix("failed ").unwrap_or("").to_string()),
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
        let t0 = Instant::now();
        let path = job.path.join("\n");
        let fields: Vec<&str> = [job.name, job.code, &path].into_iter().chain(job.argv.iter().map(String::as_str)).collect();
        let mut line = fields.iter().map(|f| f.len().to_string()).collect::<Vec<_>>().join(" ").into_bytes();
        line.push(b'\n');
        for f in &fields {
            line.extend_from_slice(f.as_bytes());
        }
        // Written beside the wait: a job larger than the pipe must not hold
        // its own deadline up. The pipe is closed after it, so input() ends.
        if let Some(mut f) = self.p.stdin.take() {
            std::thread::spawn(move || {
                let _ = f.write_all(&line);
            });
        }
        t0
    }

    fn finish(&mut self, t0: Instant, timeout: Duration, stop: &AtomicBool) -> Done {
        let end = loop {
            let left = timeout.saturating_sub(t0.elapsed());
            if let Some(code) = self.p.wait(left.as_millis().min(50) as u32) {
                break End::Exit(code);
            }
            if STOP.load(Ordering::SeqCst) || stop.load(Ordering::SeqCst) {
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
            let t0 = Instant::now();
            let started = lane.make.start(true).and_then(|mut w| w.ready().map(|()| w));
            timing("ready", t0);
            match started {
                Err(e) => {
                    failf(format!("py: {}", e));
                    2
                }
                Ok(mut w) => {
                    let want = lane.make.want(&code);
                    let t0 = w.send(&Job { name: &name, code: &code, argv: &argv, path: &want.path });
                    let end = w.finish(t0, timeout, &STOP).end;
                    timing("ran", t0);
                    match end {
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

/// What a lane may do and holds.
#[derive(Clone, Default, PartialEq)]
pub struct Options {
    pub python: String,
    pub with: Vec<String>,
    pub preload: Vec<String>,
    /// Folders to read and write.
    pub fs: Vec<String>,
    pub env: Vec<String>,
    pub cwd: String,
    pub memory: u64,
    pub processes: u32,
    pub pool: usize,
}

fn open(fs: &FlagSet, memory: u64) -> Result<Lane, String> {
    unsafe { SetConsoleCtrlHandler(on_ctrl, 1) };
    let split = |k: &str| -> Vec<String> {
        fs.get_list(k).iter().flat_map(|v| v.split(',')).map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
    };
    Lane::open(&Options {
        python: fs.get_str("python"),
        with: split("with"),
        preload: split("preload"),
        fs: split("allow-fs"),
        env: split("allow-env"),
        cwd: fs.get_str("cwd"),
        memory,
        processes: fs.get_int("max-procs") as u32,
        pool: fs.get_int("pool") as usize,
    })
}

impl Lane {
    pub fn open(o: &Options) -> Result<Lane, String> {
        sweep();
        let grants = o.fs.iter().map(|p| grantable(p)).collect::<Result<Vec<_>, _>>()?;
        let cwd = if o.cwd.is_empty() {
            None
        } else {
            let real = std::fs::canonicalize(&o.cwd).map_err(|e| format!("--cwd={}: {}", o.cwd, e))?;
            if !grants.iter().any(|g| real.starts_with(g)) {
                return Err(format!("denied: fs {} (--cwd needs an --allow-fs that covers it)", o.cwd));
            }
            Some(real)
        };
        let home = home::open(&o.python)?;
        let with = home.packages(&o.with)?;
        let system = ["SystemRoot", "windir", "SystemDrive", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE"];
        let env = system
            .iter()
            .map(|k| k.to_string())
            .chain(o.env.iter().cloned())
            .filter_map(|k| std::env::var(&k).ok().map(|v| format!("{}={}", k, v)))
            .collect();
        static LANES: AtomicU64 = AtomicU64::new(0);
        let id = LANES.fetch_add(1, Ordering::SeqCst);
        let mut granted = Grants::new(&format!("aetoxRuntimePython{}x{}", std::process::id(), id))?;
        for g in &grants {
            granted.allow(&g.to_string_lossy())?;
        }
        let make = Make {
            grants: granted,
            home,
            with,
            preload: o.preload.clone(),
            guess: Default::default(),
            env,
            cwd,
            limits: Limits { memory: o.memory, processes: o.processes },
            // One process may have several lanes, and the names of their
            // containers come from this.
            made: AtomicU64::new(id * 1_000_000),
        };
        Ok(Lane { pool: VecDeque::new(), make: Arc::new(make), size: o.pool, now: o.pool, last: Instant::now() })
    }

    /// One job for a caller in this process.
    pub fn run(&mut self, code: &str, argv: &[String], timeout: Duration, stop: &AtomicBool) -> Result<Outcome, String> {
        let (d, _w) = self.job(code, argv, timeout, None, stop)?;
        let (exit, killed) = match d.end {
            End::Exit(c) => (c, ""),
            End::Killed(why) => (1, why),
        };
        Ok(Outcome { exit, killed, ms: d.ms, stdout: d.out.text(), stderr: d.err.text() })
    }
}

pub struct Outcome {
    pub exit: i32,
    /// Why it was stopped, or nothing.
    pub killed: &'static str,
    pub ms: u64,
    pub stdout: String,
    pub stderr: String,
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
        python: lane.make.home.version(),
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
        let limit = job.limits.timeout_ms.map(Duration::from_millis).unwrap_or(timeout);
        let w = match lane.job(&job.code, &job.argv, limit, first.take(), &STOP) {
            Ok((d, w)) => {
                println_line(&answer(op.id, d));
                w
            }
            Err(e) => {
                refuse(op.id, "start", &e);
                continue;
            }
        };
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
