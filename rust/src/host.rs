//! Job state and the job lifecycle.

use crate::proto::{Deterministic, JobSpec};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

pub const PRELUDE: &str = include_str!("js/prelude.js");

pub enum Ev {
    Line(String),
    Done,
}

pub struct Cancel {
    pub cancelled: AtomicBool,
    pub timed_out: AtomicBool,
    pub heap_out: AtomicBool,
    pub handle: Mutex<Option<v8::IsolateHandle>>,
}

impl Cancel {
    pub fn new() -> Arc<Cancel> {
        Arc::new(Cancel {
            cancelled: AtomicBool::new(false),
            timed_out: AtomicBool::new(false),
            heap_out: AtomicBool::new(false),
            handle: Mutex::new(None),
        })
    }
    pub fn stop(&self) {
        if let Ok(h) = self.handle.lock() {
            if let Some(h) = h.as_ref() {
                h.terminate_execution();
            }
        }
    }
}

pub struct Pending {
    pub resolver: v8::Global<v8::PromiseResolver>,
    pub ns: v8::Global<v8::Value>,
    pub promise: v8::Global<v8::Promise>,
}

pub struct Timer {
    pub deadline: f64,
    pub seq: u64,
    pub id: u64,
    pub repeat: bool,
    pub interval: f64,
}

pub struct Job {
    pub id: u64,
    pub cwd: PathBuf,
    pub store: PathBuf,
    pub cwd_real: PathBuf,
    pub entry_dir: Option<PathBuf>,
    pub argv: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub allow_fs: Vec<PathBuf>,
    pub allow_net: Vec<String>,
    pub allow_env: Vec<String>,
    pub heap_max: usize,
    pub clock_base: Cell<f64>,
    pub clock: Cell<f64>,
    pub deterministic: bool,
    pub rng: Cell<u32>,
    pub cancel: Arc<Cancel>,
    pub tx: mpsc::Sender<Ev>,
    pub exit_code: Cell<Option<i32>>,
    pub heap_peak: Cell<usize>,
    pub modules: RefCell<HashMap<PathBuf, v8::Global<v8::Module>>>,
    pub cjs: RefCell<HashMap<PathBuf, v8::Global<v8::Object>>>,
    pub cjs_by_sid: RefCell<HashMap<u32, v8::Global<v8::Value>>>,
    pub pending: RefCell<Vec<Pending>>,
    pub mod_ids: RefCell<HashMap<i32, PathBuf>>,
    pub abs_by_display: RefCell<HashMap<String, PathBuf>>,
    pub next_sid: Cell<i32>,
    pub timers: RefCell<Vec<Timer>>,
    pub timer_seq: Cell<u64>,
    pub started: Instant,
    pub compile_ms: Cell<f64>,
    pub module_count: Cell<u32>,
    pub resolve_ms: Cell<f64>,
    pub resolve_count: Cell<u32>,
    pub read_ms: Cell<f64>,
    pub ansi_clock: Cell<f64>,
    pub isolate: Cell<*mut v8::Isolate>,
}

static JOB: AtomicPtr<Job> = AtomicPtr::new(std::ptr::null_mut());

pub fn job() -> &'static Job {
    let p = JOB.load(Ordering::SeqCst);
    assert!(!p.is_null(), "no job installed");
    unsafe { &*p }
}

impl Job {
    fn new(spec: &JobSpec, id: u64, cancel: Arc<Cancel>, tx: mpsc::Sender<Ev>) -> Box<Job> {
        let cwd = match &spec.cwd {
            Some(c) if !c.is_empty() => {
                let p = PathBuf::from(c);
                if p.is_absolute() {
                    p
                } else {
                    std::env::current_dir().unwrap_or_default().join(p)
                }
            }
            _ => std::env::current_dir().unwrap_or_default(),
        };
        let cwd = norm(&cwd);
        let allow_fs = spec
            .allow
            .fs
            .iter()
            .map(|p| {
                let p = PathBuf::from(p);
                let p = if p.is_absolute() {
                    norm(&p)
                } else {
                    norm(&cwd.join(p))
                };
                real_path(&p).unwrap_or(p)
            })
            .collect();
        let limits = spec.limits.clone().unwrap_or_default();
        let det: Option<Deterministic> = spec.deterministic;
        let seed = det.map(|d| d.seed as u32).unwrap_or_else(|| {
            let n = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(12345);
            n ^ (std::process::id() << 7) ^ 0x9E37_79B9
        });
        let clock_base = det.map(|d| d.clock_ms).unwrap_or(0.0);
        // Node's argv is [execPath, entry, ...args], and a script written for
        // node reads its own arguments from argv.slice(2). Without the first
        // element every such script receives the entry path as its first
        // argument instead — a silent wrong answer that the harness components
        // hit on 7 Dec. The name is the product's, not the host binary's path:
        // argv[0] is printed by real scripts, and a machine path there would
        // put a local directory into output that F12 compares verbatim.
        let mut argv = Vec::new();
        argv.push("aetox-rt".to_string());
        argv.push(spec.entry.clone());
        argv.extend(spec.argv.iter().cloned());
        // The entry is the program the caller chose to run, so its own
        // directory stays readable: a run of ../proj/main.ts still resolves
        // its siblings, while an import of any other path outside the cwd
        // and the grants is refused.
        let entry_dir = {
            let e = PathBuf::from(&spec.entry);
            let e = if e.is_absolute() { e } else { cwd.join(e) };
            real_path(&e).and_then(|p| p.parent().map(|d| d.to_path_buf()))
        };
        Box::new(Job {
            id,
            cwd: cwd.clone(),
            cwd_real: real_path(&cwd).unwrap_or_else(|| cwd.clone()),
            entry_dir,
            store: cwd.join(".aetox-rt").join("store"),
            argv,
            env: spec.env.clone(),
            allow_fs,
            allow_net: spec.allow.net.clone(),
            allow_env: spec.allow.env.clone(),
            heap_max: (limits.heap_mb as usize).saturating_mul(1024 * 1024),
            clock_base: Cell::new(clock_base),
            clock: Cell::new(clock_base),
            deterministic: det.is_some(),
            rng: Cell::new(seed),
            cancel,
            tx,
            exit_code: Cell::new(None),
            heap_peak: Cell::new(0),
            modules: RefCell::new(HashMap::new()),
            cjs: RefCell::new(HashMap::new()),
            cjs_by_sid: RefCell::new(HashMap::new()),
            pending: RefCell::new(Vec::new()),
            mod_ids: RefCell::new(HashMap::new()),
            abs_by_display: RefCell::new(HashMap::new()),
            next_sid: Cell::new(1),
            timers: RefCell::new(Vec::new()),
            timer_seq: Cell::new(0),
            started: Instant::now(),
            compile_ms: Cell::new(0.0),
            module_count: Cell::new(0),
            resolve_ms: Cell::new(0.0),
            resolve_count: Cell::new(0),
            read_ms: Cell::new(0.0),
            ansi_clock: Cell::new(0.0),
            isolate: Cell::new(std::ptr::null_mut()),
        })
    }

    // ---- clock -----------------------------------------------------------
    pub fn now_ms(&self) -> f64 {
        if self.deterministic {
            self.clock.get()
        } else {
            self.started.elapsed().as_secs_f64() * 1000.0 + self.clock_base.get()
        }
    }
    pub fn perf_ms(&self) -> f64 {
        if self.deterministic {
            self.clock.get() - self.clock_base.get()
        } else {
            self.started.elapsed().as_secs_f64() * 1000.0
        }
    }
    pub fn advance_to(&self, t: f64) {
        if t > self.clock.get() {
            self.clock.set(t);
        }
        self.ansi_clock.set(t);
    }
    pub fn sleep_real(&self, ms: f64) {
        if ms > 0.0 {
            std::thread::sleep(Duration::from_secs_f64((ms / 1000.0).min(0.25)));
        }
    }

    // ---- prng ------------------------------------------------------------
    pub fn next_u32(&self) -> u32 {
        let mut a = self.rng.get();
        a = a.wrapping_add(0x6D2B_79F5);
        self.rng.set(a);
        let mut t = a;
        t = (t ^ (t >> 15)).wrapping_mul(1 | t);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        t ^ (t >> 14)
    }
    pub fn next_f64(&self) -> f64 {
        (self.next_u32() as f64) / 4_294_967_296.0
    }

    // ---- permissions -----------------------------------------------------
    /// Allowed when the path's real form sits under a granted root. The typed
    /// path is not enough: a link inside a granted tree reaches anything the
    /// process can read, which is the hole every such gate has had.
    pub fn allow_path(&self, p: &Path) -> bool {
        match real_path(p) {
            Some(rp) => self.allow_real(&rp),
            None => false,
        }
    }
    pub fn allow_real(&self, rp: &Path) -> bool {
        self.allow_fs.iter().any(|a| rp == a || rp.starts_with(a))
    }
    /// The refusal a job gets when it reaches outside its grants. The path alone
    /// does not say which grant is missing, so the roots it was given are
    /// appended: that is the line the caller has to change.
    pub fn denied(&self, kind: &str, what: &str) -> String {
        let allowed: Vec<String> = match kind {
            "fs" => self.allow_fs.iter().map(|p| p.display().to_string()).collect(),
            "net" => self.allow_net.clone(),
            _ => self.allow_env.clone(),
        };
        if allowed.is_empty() {
            format!("denied: {} {} (allowed: nothing — no {} grant)", kind, what, kind)
        } else {
            format!("denied: {} {} (allowed: {})", kind, what, allowed.join(", "))
        }
    }
    /// Module sources come from the job's cwd, its granted roots, or the
    /// directory of the entry the caller asked to run. The loader is the
    /// largest reader in the runtime; before this gate it could read any file
    /// the process could and run it.
    pub fn allow_module(&self, p: &Path) -> bool {
        match real_path(p) {
            Some(rp) => {
                rp.starts_with(&self.cwd_real)
                    || self.allow_real(&rp)
                    || self
                        .entry_dir
                        .as_ref()
                        .is_some_and(|d| rp.starts_with(d))
            }
            None => false,
        }
    }
    pub fn resolve_path(&self, s: &str) -> PathBuf {
        let p = PathBuf::from(s);
        let p = if p.is_absolute() { p } else { self.cwd.join(p) };
        norm(&p)
    }
    pub fn allow_host(&self, host: &str) -> bool {
        self.allow_net.iter().any(|g| g == host)
    }
    pub fn allow_env_key(&self, k: &str) -> bool {
        // "*" is the grant a test runner asks for: a project's own tests read
        // whatever name they like, the way they do under vitest, and the spec
        // still says so in one token.
        self.allow_env.iter().any(|e| e == k || e == "*")
    }

    // ---- events ----------------------------------------------------------
    pub fn send(&self, v: serde_json::Value) {
        let line = serde_json::to_string(&with_runtime(v)).unwrap_or_else(|_| "{}".into());
        let _ = self.tx.send(Ev::Line(line));
    }
    pub fn out_lines(&self, text: &str) {
        let t = text.strip_suffix('\n').unwrap_or(text);
        for seg in t.split('\n') {
            self.send(json!({"v":0,"ev":"out","id":self.id,"text":seg}));
        }
    }
    pub fn err_lines(&self, text: &str) {
        let t = text.strip_suffix('\n').unwrap_or(text);
        for seg in t.split('\n') {
            self.send(json!({"v":0,"ev":"err","id":self.id,"text":seg}));
        }
    }
    pub fn ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }
    pub fn sample_heap(&self, _scope: &v8::PinScope) {
        let st = self.iso().get_heap_statistics();
        let used = st.used_heap_size();
        if used > self.heap_peak.get() {
            self.heap_peak.set(used);
        }
    }
    pub fn iso(&self) -> &'static mut v8::Isolate {
        unsafe { &mut *self.isolate.get() }
    }
    pub fn peak_mb(&self) -> u64 {
        let b = self.heap_peak.get();
        if b == 0 {
            return 1;
        }
        b.div_ceil(1024 * 1024) as u64
    }

    pub fn error_event(&self, c: Caught) -> serde_json::Value {
        let loc = match c.file {
            Some(f) => json!({"file": f, "line": c.line, "col": c.col}),
            None => serde_json::Value::Null,
        };
        json!({"v":0,"ev":"job.error","id":self.id,"code":c.code,
               "message":c.message,"loc":loc,"ms":self.ms()})
    }
}

#[derive(Debug, Clone)]
pub struct Caught {
    pub code: String,
    pub message: String,
    pub file: Option<String>,
    pub line: u32,
    pub col: u32,
}

impl Caught {
    pub fn plain(msg: String) -> Caught {
        Caught {
            code: "error".into(),
            message: msg,
            file: None,
            line: 0,
            col: 0,
        }
    }
    pub fn internal(msg: String) -> Caught {
        Caught {
            code: "internal".into(),
            message: msg,
            file: None,
            line: 0,
            col: 0,
        }
    }
}

#[cfg(windows)]
pub fn file_url(p: &Path) -> String {
    // Windows paths need forward slashes and a drive letter behind three
    // slashes: D:\\work\\a.ts -> file:///D:/work/a.ts. A UNC path keeps its
    // server as the URL host: \\\\host\\share -> file://host/share.
    let s = p.to_string_lossy().replace('\\', "/");
    if let Some(rest) = s.strip_prefix("//") {
        return format!("file://{rest}");
    }
    format!("file:///{}", s.trim_start_matches('/'))
}

#[cfg(not(windows))]
pub fn file_url(p: &Path) -> String {
    format!("file://{}", p.display())
}

/// The real path of `p`, with symlinks and junctions resolved. When `p` does
/// not exist yet, the deepest existing ancestor is resolved and the rest is
/// appended, so a write to a new file is checked against the directory it
/// will land in instead of being refused for not existing.
pub fn real_path(p: &Path) -> Option<PathBuf> {
    if let Ok(c) = std::fs::canonicalize(p) {
        return Some(c);
    }
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = p;
    loop {
        let parent = cur.parent()?;
        if let Some(name) = cur.file_name() {
            rest.push(name.to_os_string());
        }
        if let Ok(c) = std::fs::canonicalize(parent) {
            let mut out = c;
            for n in rest.iter().rev() {
                out.push(n);
            }
            return Some(out);
        }
        cur = parent;
    }
}

pub fn norm(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

// ---- v8 value helpers ----------------------------------------------------

pub fn js_str(scope: &v8::PinScope, v: v8::Local<v8::Value>) -> String {
    v.to_string(scope)
        .map(|s| s.to_rust_string_lossy(scope))
        .unwrap_or_default()
}

pub fn get_prop<'s>(
    scope: &v8::PinScope<'s, '_>,
    obj: v8::Local<'s, v8::Object>,
    key: &str,
) -> Option<v8::Local<'s, v8::Value>> {
    let k = v8::String::new(scope, key)?;
    obj.get(scope, k.into())
}

pub fn throw_code(scope: &mut v8::PinScope, code: &str, msg: &str) {
    throw_full(scope, code, msg, None);
}

pub fn throw_full(
    scope: &mut v8::PinScope,
    code: &str,
    msg: &str,
    loc: Option<(String, u32, u32)>,
) {
    let m = match v8::String::new(scope, msg) {
        Some(m) => m,
        None => return,
    };
    let err = v8::Exception::error(scope, m);
    if let Ok(obj) = v8::Local::<v8::Object>::try_from(err) {
        if let Some(k) = v8::String::new(scope, "code") {
            if let Some(v) = v8::String::new(scope, code) {
                let _ = obj.set(scope, k.into(), v.into());
            }
        }
        if let Some((file, line, col)) = loc {
            if let Some(k) = v8::String::new(scope, "__aetoxLoc") {
                let o = v8::Object::new(scope);
                if let Some(f) = v8::String::new(scope, &file) {
                    if let Some(fk) = v8::String::new(scope, "file") {
                        let _ = o.set(scope, fk.into(), f.into());
                    }
                }
                if let Some(lk) = v8::String::new(scope, "line") {
                    let _ = o.set(scope, lk.into(), v8::Number::new(scope, line as f64).into());
                }
                if let Some(ck) = v8::String::new(scope, "col") {
                    let _ = o.set(scope, ck.into(), v8::Number::new(scope, col as f64).into());
                }
                let _ = obj.set(scope, k.into(), o.into());
            }
        }
    }
    scope.throw_exception(err);
}

// ---- heap guard ----------------------------------------------------------

struct HeapGuard {
    handle: v8::IsolateHandle,
    cancel: Arc<Cancel>,
}

thread_local! {
    static GUARD: RefCell<Option<HeapGuard>> = const { RefCell::new(None) };
}

unsafe extern "C" fn near_limit(_data: *mut std::ffi::c_void, cur: usize, _init: usize) -> usize {
    GUARD.with(|g| {
        if let Some(guard) = g.borrow().as_ref() {
            guard.cancel.heap_out.store(true, Ordering::SeqCst);
            guard.handle.terminate_execution();
        }
    });
    cur * 2
}

// ------------------------------------------------------------------ run

/// Who ran the job, on every `job.*` line: a bug report that cannot name the
/// runtime and its version is a report nobody can reproduce (AETOX-RT-CORE
/// §7.4). `out`/`err` are the user's own bytes and are left alone.
pub const RUNTIME: &str = concat!("aetox-rt ", env!("CARGO_PKG_VERSION"));

pub fn with_runtime(mut v: serde_json::Value) -> serde_json::Value {
    let job_event = v
        .get("ev")
        .and_then(|e| e.as_str())
        .map(|e| e.starts_with("job."))
        .unwrap_or(false);
    if job_event {
        if let Some(o) = v.as_object_mut() {
            o.insert("runtime".into(), serde_json::json!(RUNTIME));
        }
    }
    v
}

pub fn timing(label: &str, t0: std::time::Instant) {
    if std::env::var_os("AETOX_TIMING").is_some() {
        eprintln!(
            "timing {:<12} {:7.2} ms",
            label,
            t0.elapsed().as_secs_f64() * 1000.0
        );
    }
}

pub fn run_job(spec: JobSpec, id: u64, cancel: Arc<Cancel>, tx: mpsc::Sender<Ev>) {
    let t_job = std::time::Instant::now();
    crate::loader::clear_probes();
    let boxed = Job::new(&spec, id, cancel.clone(), tx.clone());
    timing("job-new", t_job);
    if spec.deterministic.is_none() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64() * 1000.0)
            .unwrap_or(0.0);
        boxed.clock.set(now);
        boxed.clock_base.set(now);
    }
    let jp: *mut Job = Box::into_raw(boxed);
    JOB.store(jp, Ordering::SeqCst);

    tx.send(Ev::Line(
        json!({"v":0,"ev":"job.start","id":id}).to_string(),
    ))
    .ok();

    let limits = spec.limits.clone().unwrap_or_default();
    let heap_max = unsafe { &*jp }.heap_max.max(8 * 1024 * 1024);
    let heap_init = (heap_max / 8).max(1024 * 1024);

    let params = v8::CreateParams::default().heap_limits(heap_init, heap_max);
    let isolate = &mut v8::Isolate::new(params);
    timing("isolate", t_job);
    let iso_ptr: *mut v8::Isolate = &mut **isolate;
    unsafe { &*jp }.isolate.set(iso_ptr);
    let handle = isolate.thread_safe_handle();
    if let Ok(mut g) = cancel.handle.lock() {
        *g = Some(handle.clone());
    }
    GUARD.with(|g| {
        *g.borrow_mut() = Some(HeapGuard {
            handle: handle.clone(),
            cancel: cancel.clone(),
        })
    });
    isolate.add_near_heap_limit_callback(near_limit, std::ptr::null_mut());
    isolate.set_host_initialize_import_meta_object_callback(crate::module::import_meta_cb);
    isolate.set_host_import_module_dynamically_callback(crate::module::dyn_import_cb);

    // watchdog: the host's own time limit, enforced off the isolate thread
    let (dtx, drx) = mpsc::channel::<()>();
    let c2 = cancel.clone();
    let h2 = handle.clone();
    let timeout_ms = limits.timeout_ms;
    let watchdog = std::thread::spawn(move || {
        if timeout_ms == 0 {
            return;
        }
        if let Err(mpsc::RecvTimeoutError::Timeout) =
            drx.recv_timeout(Duration::from_millis(timeout_ms))
        {
            c2.timed_out.store(true, Ordering::SeqCst);
            let _ = h2.terminate_execution();
        }
    });

    let outcome: Option<serde_json::Value>;
    {
        let scope = std::pin::pin!(v8::HandleScope::new(isolate));
        let scope = &mut scope.init();
        let context = v8::Context::new(scope, Default::default());
        timing("context", t_job);
        let scope = &mut v8::ContextScope::new(scope, context);
        outcome = run(scope, &spec, id);
        timing("execute", t_job);
    }

    drop(dtx);
    let _ = watchdog.join();
    if let Ok(mut g) = cancel.handle.lock() {
        *g = None;
    }
    GUARD.with(|g| *g.borrow_mut() = None);
    {
        let j = unsafe { &*jp };
        j.pending.borrow_mut().clear();
        j.modules.borrow_mut().clear();
    }
    JOB.store(std::ptr::null_mut(), Ordering::SeqCst);
    unsafe {
        drop(Box::from_raw(jp));
    }
    if let Some(ev) = outcome {
        tx.send(Ev::Line(with_runtime(ev).to_string())).ok();
    }
    tx.send(Ev::Done).ok();
}

pub fn run(scope: &mut v8::PinScope, spec: &JobSpec, id: u64) -> Option<serde_json::Value> {
    crate::module::execute(scope, spec, id)
}
