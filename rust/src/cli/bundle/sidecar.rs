//! The esbuild sidecar (ADR 0005). A pinned esbuild binary runs as
//! `esbuild --service=<VERSION> --ping` and we speak its stdio protocol:
//! length-prefixed packets, each a request or a response, carrying a small
//! tagged value format. Builds, transforms and `build.Resolve` go out as our
//! requests; esbuild calls back into our plugins with `on-resolve` and
//! `on-load` requests of its own, and pings us while idle.
//!
//! The plugin model is the Go API's: callbacks run in plugin order, a
//! resolve result with no path (and not external) or a load result with no
//! contents passes to the next callback, and an `Err` stops the chain with
//! that text under the plugin's name. esbuild's service folds all of our
//! plugins into one with a `.*` filter and asks us with the ids whose own
//! filter matched, in order, so the order holds.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock};

/// The esbuild release the sidecar must be. The Go build linked the same
/// version as a module, so output hashes do not move with the port.
pub const VERSION: &str = "0.28.2";

static CB_RESOLVE_N: AtomicU64 = AtomicU64::new(0);
static CB_RESOLVE_NS: AtomicU64 = AtomicU64::new(0);
static CB_LOAD_N: AtomicU64 = AtomicU64::new(0);
static CB_LOAD_NS: AtomicU64 = AtomicU64::new(0);
static BUILD_N: AtomicU64 = AtomicU64::new(0);
static BUILD_NS: AtomicU64 = AtomicU64::new(0);
static TRANSFORM_N: AtomicU64 = AtomicU64::new(0);
static TRANSFORM_NS: AtomicU64 = AtomicU64::new(0);

pub fn stats_line() -> String {
    let bu = BUILD_NS.load(Ordering::Relaxed);
    let tr = TRANSFORM_NS.load(Ordering::Relaxed);
    let rn = CB_RESOLVE_NS.load(Ordering::Relaxed);
    let ln = CB_LOAD_NS.load(Ordering::Relaxed);
    format!(
        "timing sidecar esbuild_build_ms={} build_n={} esbuild_transform_ms={} transform_n={} resolve_n={} resolve_ms={} load_n={} load_ms={} callback_ms={}",
        bu / 1_000_000,
        BUILD_N.load(Ordering::Relaxed),
        tr / 1_000_000,
        TRANSFORM_N.load(Ordering::Relaxed),
        CB_RESOLVE_N.load(Ordering::Relaxed),
        rn / 1_000_000,
        CB_LOAD_N.load(Ordering::Relaxed),
        ln / 1_000_000,
        (rn + ln) / 1_000_000,
    )
}

struct CbJob {
    svc: Service,
    id: u32,
    req: V,
    resolve: bool,
    t0: std::time::Instant,
}

struct CbPool {
    q: Mutex<VecDeque<CbJob>>,
    cv: Condvar,
    threads: AtomicUsize,
    idle: AtomicUsize,
    max: usize,
}

static CB_POOL: OnceLock<Arc<CbPool>> = OnceLock::new();

fn cb_pool() -> &'static Arc<CbPool> {
    CB_POOL.get_or_init(|| {
        let base = std::env::var("AETOX_CALLBACK_THREADS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&v| v > 0)
            .unwrap_or(32);
        let max = base.saturating_mul(32).max(1024);
        let pool = Arc::new(CbPool {
            q: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            threads: AtomicUsize::new(0),
            idle: AtomicUsize::new(0),
            max,
        });
        for _ in 0..base {
            spawn_cb_worker(&pool);
        }
        pool
    })
}

fn spawn_cb_worker(pool: &Arc<CbPool>) {
    let idx = pool.threads.fetch_add(1, Ordering::SeqCst);
    let p = pool.clone();
    std::thread::Builder::new()
        .name(format!("esbuild-cb-{idx}"))
        .spawn(move || cb_worker(p))
        .expect("callback pool thread");
}

fn cb_worker(pool: Arc<CbPool>) {
    loop {
        let job = {
            let mut q = pool.q.lock().unwrap();
            loop {
                if let Some(j) = q.pop_front() {
                    break j;
                }
                pool.idle.fetch_add(1, Ordering::SeqCst);
                q = pool.cv.wait(q).unwrap();
                pool.idle.fetch_sub(1, Ordering::SeqCst);
            }
        };
        let reply = job.svc.callback(&job.req);
        let _ = job.svc.write(&packet(job.id, false, &reply));
        let ns = job.t0.elapsed().as_nanos() as u64;
        if job.resolve {
            CB_RESOLVE_N.fetch_add(1, Ordering::Relaxed);
            CB_RESOLVE_NS.fetch_add(ns, Ordering::Relaxed);
        } else {
            CB_LOAD_N.fetch_add(1, Ordering::Relaxed);
            CB_LOAD_NS.fetch_add(ns, Ordering::Relaxed);
        }
    }
}

fn cb_submit(job: CbJob) {
    let pool = cb_pool();
    {
        pool.q.lock().unwrap().push_back(job);
    }
    if pool.idle.load(Ordering::SeqCst) == 0 && pool.threads.load(Ordering::SeqCst) < pool.max {
        spawn_cb_worker(pool);
    }
    pool.cv.notify_one();
}

// ---------------------------------------------------------------- values

#[derive(Clone, Debug, PartialEq)]
pub enum V {
    Null,
    Bool(bool),
    Int(u32),
    Str(String),
    Bytes(Vec<u8>),
    Arr(Vec<V>),
    Map(BTreeMap<String, V>),
}

impl V {
    pub fn get(&self, k: &str) -> Option<&V> {
        match self {
            V::Map(m) => m.get(k),
            _ => None,
        }
    }
    pub fn str(&self) -> &str {
        match self {
            V::Str(s) => s,
            _ => "",
        }
    }
    pub fn bytes(&self) -> Vec<u8> {
        match self {
            V::Bytes(b) => b.clone(),
            V::Str(s) => s.as_bytes().to_vec(),
            _ => Vec::new(),
        }
    }
    pub fn arr(&self) -> &[V] {
        match self {
            V::Arr(a) => a,
            _ => &[],
        }
    }
    pub fn int(&self) -> Option<u32> {
        match self {
            V::Int(i) => Some(*i),
            _ => None,
        }
    }
    pub fn gs(&self, k: &str) -> String {
        self.get(k).map(|v| v.str().to_string()).unwrap_or_default()
    }
}

impl From<&str> for V {
    fn from(s: &str) -> V {
        V::Str(s.to_string())
    }
}
impl From<String> for V {
    fn from(s: String) -> V {
        V::Str(s)
    }
}
impl From<bool> for V {
    fn from(b: bool) -> V {
        V::Bool(b)
    }
}
impl From<u32> for V {
    fn from(i: u32) -> V {
        V::Int(i)
    }
}

pub fn map(pairs: Vec<(&str, V)>) -> V {
    V::Map(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn strs(list: &[String]) -> V {
    V::Arr(list.iter().map(|s| V::Str(s.clone())).collect())
}

fn put_u32(out: &mut Vec<u8>, n: u32) {
    out.extend_from_slice(&n.to_le_bytes());
}

pub fn encode(v: &V, out: &mut Vec<u8>) {
    match v {
        V::Null => out.push(0),
        V::Bool(b) => {
            out.push(1);
            out.push(*b as u8);
        }
        V::Int(i) => {
            out.push(2);
            put_u32(out, *i);
        }
        V::Str(s) => {
            out.push(3);
            put_u32(out, s.len() as u32);
            out.extend_from_slice(s.as_bytes());
        }
        V::Bytes(b) => {
            out.push(4);
            put_u32(out, b.len() as u32);
            out.extend_from_slice(b);
        }
        V::Arr(a) => {
            out.push(5);
            put_u32(out, a.len() as u32);
            for x in a {
                encode(x, out);
            }
        }
        V::Map(m) => {
            out.push(6);
            put_u32(out, m.len() as u32);
            for (k, x) in m {
                put_u32(out, k.len() as u32);
                out.extend_from_slice(k.as_bytes());
                encode(x, out);
            }
        }
    }
}

fn get_u32(b: &[u8], at: &mut usize) -> Result<u32, String> {
    if *at + 4 > b.len() {
        return Err("esbuild sidecar: short packet".into());
    }
    let n = u32::from_le_bytes([b[*at], b[*at + 1], b[*at + 2], b[*at + 3]]);
    *at += 4;
    Ok(n)
}

fn get_slice<'a>(b: &'a [u8], at: &mut usize) -> Result<&'a [u8], String> {
    let n = get_u32(b, at)? as usize;
    if *at + n > b.len() {
        return Err("esbuild sidecar: short packet".into());
    }
    let s = &b[*at..*at + n];
    *at += n;
    Ok(s)
}

pub fn decode(b: &[u8], at: &mut usize) -> Result<V, String> {
    if *at >= b.len() {
        return Err("esbuild sidecar: short packet".into());
    }
    let tag = b[*at];
    *at += 1;
    Ok(match tag {
        0 => V::Null,
        1 => {
            if *at >= b.len() {
                return Err("esbuild sidecar: short packet".into());
            }
            *at += 1;
            V::Bool(b[*at - 1] != 0)
        }
        2 => V::Int(get_u32(b, at)?),
        3 => V::Str(String::from_utf8_lossy(get_slice(b, at)?).into_owned()),
        4 => V::Bytes(get_slice(b, at)?.to_vec()),
        5 => {
            let n = get_u32(b, at)?;
            let mut a = Vec::with_capacity(n.min(4096) as usize);
            for _ in 0..n {
                a.push(decode(b, at)?);
            }
            V::Arr(a)
        }
        6 => {
            let n = get_u32(b, at)?;
            let mut m = BTreeMap::new();
            for _ in 0..n {
                let k = String::from_utf8_lossy(get_slice(b, at)?).into_owned();
                let x = decode(b, at)?;
                m.insert(k, x);
            }
            V::Map(m)
        }
        t => return Err(format!("esbuild sidecar: unknown value tag {t}")),
    })
}

pub fn packet(id: u32, is_request: bool, v: &V) -> Vec<u8> {
    let mut body = Vec::with_capacity(64);
    put_u32(&mut body, (id << 1) | (!is_request as u32));
    encode(v, &mut body);
    let mut out = Vec::with_capacity(body.len() + 4);
    put_u32(&mut out, body.len() as u32);
    out.extend_from_slice(&body);
    out
}

// ---------------------------------------------------------------- plugins

#[derive(Clone, Debug, Default)]
pub struct ResolveArgs {
    pub path: String,
    pub importer: String,
    pub namespace: String,
    pub resolve_dir: String,
    pub kind: String,
}

#[derive(Clone, Debug, Default)]
pub struct ResolveResult {
    pub path: String,
    pub namespace: String,
    pub external: bool,
    pub plugin_data: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct LoadArgs {
    pub path: String,
    pub namespace: String,
    pub plugin_data: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct LoadResult {
    pub contents: Option<Vec<u8>>,
    pub loader: String,
    pub resolve_dir: String,
    pub watch_files: Vec<String>,
}

impl LoadResult {
    pub fn text(contents: String, loader: &str) -> LoadResult {
        LoadResult { contents: Some(contents.into_bytes()), loader: loader.to_string(), ..Default::default() }
    }
    pub fn dir(mut self, d: &str) -> LoadResult {
        self.resolve_dir = d.to_string();
        self
    }
    pub fn watch(mut self, f: &str) -> LoadResult {
        self.watch_files.push(f.to_string());
        self
    }
}

/// What a callback can do besides answer: ask esbuild to resolve.
pub struct Ctx<'a> {
    svc: &'a Service,
    key: u32,
    plugin: String,
}

#[derive(Clone, Debug, Default)]
pub struct Resolved {
    pub path: String,
    pub namespace: String,
}

impl Ctx<'_> {
    /// `build.Resolve(path, {ResolveDir, Kind})`.
    pub fn resolve(&self, path: &str, resolve_dir: &str, kind: &str) -> Resolved {
        let req = map(vec![
            ("command", "resolve".into()),
            ("key", self.key.into()),
            ("path", path.into()),
            ("pluginName", self.plugin.clone().into()),
            ("resolveDir", resolve_dir.into()),
            ("kind", kind.into()),
        ]);
        match self.svc.request(req) {
            Ok(r) => {
                if r.get("error").is_some() {
                    return Resolved::default();
                }
                Resolved { path: r.gs("path"), namespace: r.gs("namespace") }
            }
            Err(_) => Resolved::default(),
        }
    }
}

pub type ResolveFn = Arc<dyn Fn(&ResolveArgs, &Ctx) -> Result<ResolveResult, String> + Send + Sync>;
pub type LoadFn = Arc<dyn Fn(&LoadArgs, &Ctx) -> Result<LoadResult, String> + Send + Sync>;

#[derive(Clone)]
pub struct Plugin {
    pub name: String,
    pub on_resolve: Vec<(String, String, ResolveFn)>,
    pub on_load: Vec<(String, String, LoadFn)>,
}

impl Plugin {
    pub fn new(name: &str) -> Plugin {
        Plugin { name: name.to_string(), on_resolve: Vec::new(), on_load: Vec::new() }
    }
    pub fn resolve<F>(mut self, filter: &str, namespace: &str, f: F) -> Plugin
    where
        F: Fn(&ResolveArgs, &Ctx) -> Result<ResolveResult, String> + Send + Sync + 'static,
    {
        self.on_resolve.push((filter.to_string(), namespace.to_string(), Arc::new(f)));
        self
    }
    pub fn load<F>(mut self, filter: &str, namespace: &str, f: F) -> Plugin
    where
        F: Fn(&LoadArgs, &Ctx) -> Result<LoadResult, String> + Send + Sync + 'static,
    {
        self.on_load.push((filter.to_string(), namespace.to_string(), Arc::new(f)));
        self
    }
}

// ---------------------------------------------------------------- options

#[derive(Clone, Debug, Default)]
pub struct Location {
    pub file: String,
    pub namespace: String,
    pub line: i64,
    pub column: i64,
}

#[derive(Clone, Debug, Default)]
pub struct Message {
    pub text: String,
    pub location: Option<Location>,
}

impl Message {
    pub fn text(t: &str) -> Message {
        Message { text: t.to_string(), ..Default::default() }
    }
}

fn messages(v: &V) -> Vec<Message> {
    v.arr()
        .iter()
        .map(|m| Message {
            text: m.gs("text"),
            location: match m.get("location") {
                Some(l @ V::Map(_)) => Some(Location {
                    file: l.gs("file"),
                    namespace: l.gs("namespace"),
                    line: l.get("line").and_then(V::int).unwrap_or(0) as i64,
                    column: l.get("column").and_then(V::int).unwrap_or(0) as i64,
                }),
                _ => None,
            },
        })
        .collect()
}

/// Go's `formatMessage`: `ns:file:line:col: text`, or the text alone.
pub fn format_message(m: &Message) -> String {
    let Some(loc) = &m.location else { return m.text.clone() };
    let mut file = loc.file.clone();
    if !loc.namespace.is_empty() {
        file = format!("{}:{}", loc.namespace, file);
    }
    if loc.line > 0 {
        format!("{}:{}:{}: {}", file, loc.line, loc.column, m.text)
    } else {
        format!("{}: {}", file, m.text)
    }
}

pub fn format_messages(msgs: &[Message]) -> String {
    msgs.iter().map(format_message).collect::<Vec<_>>().join("\n")
}

#[derive(Clone, Debug, Default)]
pub struct Stdin {
    pub contents: String,
    pub resolve_dir: String,
    pub sourcefile: String,
    pub loader: String,
}

/// The subset of `api.BuildOptions` the bundler sets. Empty strings and
/// `false` mean "not set", as the Go zero values did.
#[derive(Clone, Default)]
pub struct BuildOptions {
    pub abs_working_dir: String,
    pub entry_points: Vec<String>,
    pub outdir: String,
    pub outfile: String,
    pub out_extension: BTreeMap<String, String>,
    pub bundle: bool,
    pub splitting: bool,
    pub format: String,
    pub platform: String,
    pub target: String,
    pub minify_whitespace: bool,
    pub minify_identifiers: bool,
    pub minify_syntax: bool,
    pub entry_names: String,
    pub chunk_names: String,
    pub asset_names: String,
    pub public_path: String,
    pub loader: BTreeMap<String, String>,
    pub plugins: Vec<Plugin>,
    pub node_paths: Vec<String>,
    pub external: Vec<String>,
    pub define: BTreeMap<String, String>,
    pub conditions: Option<Vec<String>>,
    /// esbuild's `--jsx`; empty leaves it to the project's tsconfig.
    pub jsx: String,
    pub write: bool,
    pub metafile: bool,
    pub preserve_symlinks: bool,
    pub log_override: BTreeMap<String, String>,
    pub stdin: Option<Stdin>,
}

impl BuildOptions {
    /// The CLI spelling of every option, as esbuild's JS API builds them.
    pub fn flags(&self) -> Vec<String> {
        let mut f = Vec::new();
        let mut push = |s: String| f.push(s);
        push("--log-level=silent".into());
        push("--log-limit=0".into());
        for (k, v) in &self.log_override {
            push(format!("--log-override:{k}={v}"));
        }
        if !self.target.is_empty() {
            push(format!("--target={}", self.target));
        }
        if !self.format.is_empty() {
            push(format!("--format={}", self.format));
        }
        if !self.platform.is_empty() {
            push(format!("--platform={}", self.platform));
        }
        if !self.jsx.is_empty() {
            push(format!("--jsx={}", self.jsx));
        }
        if self.minify_whitespace {
            push("--minify-whitespace".into());
        }
        if self.minify_identifiers {
            push("--minify-identifiers".into());
        }
        if self.minify_syntax {
            push("--minify-syntax".into());
        }
        for (k, v) in &self.define {
            push(format!("--define:{k}={v}"));
        }
        if self.bundle {
            push("--bundle".into());
        }
        if self.splitting {
            push("--splitting".into());
        }
        if self.preserve_symlinks {
            push("--preserve-symlinks".into());
        }
        if self.metafile {
            push("--metafile".into());
        }
        if !self.outfile.is_empty() {
            push(format!("--outfile={}", self.outfile));
        }
        if !self.outdir.is_empty() {
            push(format!("--outdir={}", self.outdir));
        }
        if !self.public_path.is_empty() {
            push(format!("--public-path={}", self.public_path));
        }
        if !self.entry_names.is_empty() {
            push(format!("--entry-names={}", self.entry_names));
        }
        if !self.chunk_names.is_empty() {
            push(format!("--chunk-names={}", self.chunk_names));
        }
        if !self.asset_names.is_empty() {
            push(format!("--asset-names={}", self.asset_names));
        }
        if let Some(c) = &self.conditions {
            push(format!("--conditions={}", c.join(",")));
        }
        for e in &self.external {
            push(format!("--external:{e}"));
        }
        for (k, v) in &self.out_extension {
            push(format!("--out-extension:{k}={v}"));
        }
        for (k, v) in &self.loader {
            push(format!("--loader:{k}={v}"));
        }
        if let Some(s) = &self.stdin {
            if !s.sourcefile.is_empty() {
                push(format!("--sourcefile={}", s.sourcefile));
            }
            if !s.loader.is_empty() {
                push(format!("--loader={}", s.loader));
            }
        }
        f
    }
}

#[derive(Clone, Debug, Default)]
pub struct OutputFile {
    pub path: String,
    pub contents: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct BuildResult {
    pub errors: Vec<Message>,
    pub warnings: Vec<Message>,
    pub output_files: Vec<OutputFile>,
    pub metafile: String,
}

#[derive(Clone, Debug, Default)]
pub struct TransformResult {
    pub code: String,
    pub errors: Vec<Message>,
}

// ---------------------------------------------------------------- service

struct Callback<F> {
    id: u32,
    plugin: String,
    f: F,
}

struct Active {
    resolves: Vec<Callback<ResolveFn>>,
    loads: Vec<Callback<LoadFn>>,
    data: Mutex<Vec<String>>,
}

impl Active {
    fn data_in(&self, v: Option<&V>) -> Option<String> {
        let n = v.and_then(V::int)? as usize;
        self.data.lock().unwrap().get(n).cloned()
    }
    fn data_out(&self, s: Option<String>) -> Option<V> {
        let s = s?;
        let mut d = self.data.lock().unwrap();
        d.push(s);
        Some(V::Int((d.len() - 1) as u32))
    }
}

struct Inner {
    stdin: Mutex<ChildStdin>,
    child: Mutex<Child>,
    pending: Mutex<HashMap<u32, mpsc::Sender<V>>>,
    active: Mutex<HashMap<u32, Arc<Active>>>,
    dead: Mutex<Option<String>>,
    next_id: AtomicU32,
    next_key: AtomicU32,
    builds: AtomicU32,
}

#[derive(Clone)]
pub struct Service {
    inner: Arc<Inner>,
}

static SERVICE: OnceLock<Result<Service, String>> = OnceLock::new();

/// The Go soft memory limit the sidecar is started with, in MB (0: none).
/// The Go tree ran esbuild in-process with `debug.SetMemoryLimit(400 << 20)`
/// during a test run's batch build and called `runtime.GC()` after each chunk
/// (`cmd/aetox-rt/main.go` before the Rust-only port). The sidecar has no
/// limit unless one is set: without it its heap held 2.9 GB of a 4.6 GB tree
/// at 8 workers, against vitest's 4.1 GB.
static MEMLIMIT_MB: AtomicUsize = AtomicUsize::new(0);

/// Set GOMEMLIMIT for the sidecar this process starts. Read when the service
/// starts; an explicit GOMEMLIMIT in the environment wins over it.
pub fn set_memlimit_mb(mb: usize) {
    MEMLIMIT_MB.store(mb, Ordering::SeqCst);
}

/// The process's one sidecar, started on first use.
pub fn service() -> Result<&'static Service, String> {
    SERVICE
        .get_or_init(|| binary().and_then(|p| Service::start(&p)))
        .as_ref()
        .map_err(|e| e.clone())
}

impl Service {
    /// A new sidecar process of its own (not the process-global one).
    pub fn open() -> Result<Service, String> {
        let p = binary()?;
        Service::start(&p)
    }

    pub fn start(bin: &Path) -> Result<Service, String> {
        let mut cmd = Command::new(bin);
        cmd.arg(format!("--service={VERSION}"))
            .arg("--ping")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // Never ours: see `crate::out` for what a program in Go does to a pipe.
            .stderr(Stdio::piped());
        let mb = MEMLIMIT_MB.load(Ordering::SeqCst);
        if mb > 0 && std::env::var_os("GOMEMLIMIT").is_none() {
            cmd.env("GOMEMLIMIT", format!("{mb}MiB"));
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("esbuild sidecar {}: {e}", bin.display()))?;
        if let Some(mut said) = child.stderr.take() {
            let heard = std::thread::Builder::new().name("esbuild-stderr".into());
            let _ = heard.spawn(move || std::io::copy(&mut said, &mut crate::out::stderr()));
        }
        let stdin = child.stdin.take().ok_or("esbuild sidecar: no stdin")?;
        let mut stdout = child.stdout.take().ok_or("esbuild sidecar: no stdout")?;
        let mut len = [0u8; 4];
        stdout
            .read_exact(&mut len)
            .map_err(|e| format!("esbuild sidecar {}: no version: {e}", bin.display()))?;
        let mut ver = vec![0u8; u32::from_le_bytes(len) as usize];
        stdout.read_exact(&mut ver).map_err(|e| format!("esbuild sidecar: version: {e}"))?;
        let ver = String::from_utf8_lossy(&ver).into_owned();
        if ver != VERSION {
            let _ = child.kill();
            return Err(format!("esbuild sidecar {} is {ver}, want {VERSION}", bin.display()));
        }
        let svc = Service {
            inner: Arc::new(Inner {
                stdin: Mutex::new(stdin),
                child: Mutex::new(child),
                pending: Mutex::new(HashMap::new()),
                active: Mutex::new(HashMap::new()),
                dead: Mutex::new(None),
                next_id: AtomicU32::new(0),
                next_key: AtomicU32::new(0),
                builds: AtomicU32::new(0),
            }),
        };
        let reader = svc.clone();
        std::thread::Builder::new()
            .name("esbuild-sidecar".into())
            .spawn(move || reader.read_loop(stdout))
            .map_err(|e| format!("esbuild sidecar: {e}"))?;
        Ok(svc)
    }

    fn write(&self, b: &[u8]) -> Result<(), String> {
        let mut w = self.inner.stdin.lock().unwrap();
        w.write_all(b).and_then(|_| w.flush()).map_err(|e| format!("esbuild sidecar: {e}"))
    }

    fn request(&self, v: V) -> Result<V, String> {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        {
            if let Some(d) = self.inner.dead.lock().unwrap().as_ref() {
                return Err(d.clone());
            }
            self.inner.pending.lock().unwrap().insert(id, tx);
        }
        self.write(&packet(id, true, &v))?;
        rx.recv().map_err(|_| {
            self.inner.dead.lock().unwrap().clone().unwrap_or_else(|| "esbuild sidecar stopped".into())
        })
    }

    fn read_loop(self, mut out: std::process::ChildStdout) {
        let mut buf: Vec<u8> = Vec::with_capacity(1 << 16);
        let mut chunk = vec![0u8; 1 << 16];
        let why = loop {
            let n = match out.read(&mut chunk) {
                Ok(0) => break "esbuild sidecar exited".to_string(),
                Ok(n) => n,
                Err(e) => break format!("esbuild sidecar: {e}"),
            };
            buf.extend_from_slice(&chunk[..n]);
            let mut at = 0;
            while buf.len() - at >= 4 {
                let len = u32::from_le_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]]) as usize;
                if buf.len() - at - 4 < len {
                    break;
                }
                let body = buf[at + 4..at + 4 + len].to_vec();
                at += 4 + len;
                self.incoming(&body);
            }
            buf.drain(..at);
        };
        *self.inner.dead.lock().unwrap() = Some(why);
        self.inner.pending.lock().unwrap().clear();
        let _ = self.inner.child.lock().unwrap().try_wait();
    }

    fn incoming(&self, body: &[u8]) {
        let mut at = 0;
        let Ok(head) = get_u32(body, &mut at) else { return };
        let Ok(v) = decode(body, &mut at) else { return };
        let id = head >> 1;
        let is_request = head & 1 == 0;
        if !is_request {
            if let Some(tx) = self.inner.pending.lock().unwrap().remove(&id) {
                let _ = tx.send(v);
            }
            return;
        }
        match v.gs("command").as_str() {
            "ping" | "on-end" => {
                let _ = self.write(&packet(id, false, &map(vec![])));
            }
            "on-start" => {
                let _ = self.write(&packet(
                    id,
                    false,
                    &map(vec![("errors", V::Arr(vec![])), ("warnings", V::Arr(vec![]))]),
                ));
            }
            "on-resolve" | "on-load" => {
                // A callback may call back into esbuild (resolve, a nested
                // build), so it must not hold the reader.
                let is_resolve = v.gs("command") == "on-resolve";
                cb_submit(CbJob {
                    svc: self.clone(),
                    id,
                    req: v,
                    resolve: is_resolve,
                    t0: std::time::Instant::now(),
                });
            }
            _ => {
                let _ = self.write(&packet(id, false, &map(vec![])));
            }
        }
    }

    fn callback(&self, req: &V) -> V {
        let key = req.get("key").and_then(V::int).unwrap_or(0);
        let Some(build) = self.inner.active.lock().unwrap().get(&key).cloned() else {
            return map(vec![]);
        };
        let ids: Vec<u32> = req.get("ids").map(|a| a.arr().iter().filter_map(V::int).collect()).unwrap_or_default();
        if req.gs("command") == "on-resolve" {
            let args = ResolveArgs {
                path: req.gs("path"),
                importer: req.gs("importer"),
                namespace: req.gs("namespace"),
                resolve_dir: req.gs("resolveDir"),
                kind: req.gs("kind"),
            };
            for id in ids {
                let Some(cb) = build.resolves.iter().find(|c| c.id == id) else { continue };
                let ctx = Ctx { svc: self, key, plugin: cb.plugin.clone() };
                match (cb.f)(&args, &ctx) {
                    Err(e) => return map(vec![("id", id.into()), ("error", e.into())]),
                    Ok(r) if r.path.is_empty() && !r.external => continue,
                    Ok(r) => {
                        let mut m = vec![("id", id.into()), ("path", r.path.into())];
                        if !r.namespace.is_empty() {
                            m.push(("namespace", r.namespace.into()));
                        }
                        if r.external {
                            m.push(("external", true.into()));
                        }
                        if let Some(d) = build.data_out(r.plugin_data) {
                            m.push(("pluginData", d));
                        }
                        return map(m);
                    }
                }
            }
            return map(vec![]);
        }
        let args = LoadArgs {
            path: req.gs("path"),
            namespace: req.gs("namespace"),
            plugin_data: build.data_in(req.get("pluginData")),
        };
        for id in ids {
            let Some(cb) = build.loads.iter().find(|c| c.id == id) else { continue };
            let ctx = Ctx { svc: self, key, plugin: cb.plugin.clone() };
            match (cb.f)(&args, &ctx) {
                Err(e) => return map(vec![("id", id.into()), ("error", e.into())]),
                Ok(LoadResult { contents: None, .. }) => continue,
                Ok(r) => {
                    let mut m = vec![("id", id.into()), ("contents", V::Bytes(r.contents.unwrap_or_default()))];
                    if !r.loader.is_empty() {
                        m.push(("loader", r.loader.into()));
                    }
                    if !r.resolve_dir.is_empty() {
                        m.push(("resolveDir", r.resolve_dir.into()));
                    }
                    if !r.watch_files.is_empty() {
                        m.push(("watchFiles", strs(&r.watch_files)));
                    }
                    return map(m);
                }
            }
        }
        map(vec![])
    }

    /// `api.Build`.
    pub fn build(&self, opt: &BuildOptions) -> BuildResult {
        let t0 = std::time::Instant::now();
        let r = self.build_inner(opt);
        let ns = t0.elapsed().as_nanos() as u64;
        BUILD_N.fetch_add(1, Ordering::Relaxed);
        BUILD_NS.fetch_add(ns, Ordering::Relaxed);
        self.inner.builds.fetch_add(1, Ordering::Relaxed);
        r
    }

    /// How many `build` calls this service has completed.
    pub fn builds(&self) -> u32 {
        self.inner.builds.load(Ordering::Relaxed)
    }

    /// Stop the sidecar child and reap it. Every waiter is released with an
    /// error, and the reader thread sees EOF and ends on its own.
    pub fn shutdown(&self) {
        {
            let mut d = self.inner.dead.lock().unwrap();
            if d.is_none() {
                *d = Some("esbuild sidecar shut down".into());
            }
        }
        self.inner.pending.lock().unwrap().clear();
        let mut child = self.inner.child.lock().unwrap();
        let _ = child.kill();
        let _ = child.wait();
    }

    fn build_inner(&self, opt: &BuildOptions) -> BuildResult {
        let key = self.inner.next_key.fetch_add(1, Ordering::Relaxed);
        let mut next = 0u32;
        let mut active = Active { resolves: Vec::new(), loads: Vec::new(), data: Mutex::new(Vec::new()) };
        let mut plugins = Vec::new();
        for p in &opt.plugins {
            let mut on_resolve = Vec::new();
            for (filter, ns, f) in &p.on_resolve {
                on_resolve.push(map(vec![("id", next.into()), ("filter", filter.as_str().into()), ("namespace", ns.as_str().into())]));
                active.resolves.push(Callback { id: next, plugin: p.name.clone(), f: f.clone() });
                next += 1;
            }
            let mut on_load = Vec::new();
            for (filter, ns, f) in &p.on_load {
                on_load.push(map(vec![("id", next.into()), ("filter", filter.as_str().into()), ("namespace", ns.as_str().into())]));
                active.loads.push(Callback { id: next, plugin: p.name.clone(), f: f.clone() });
                next += 1;
            }
            plugins.push(map(vec![
                ("name", p.name.as_str().into()),
                ("onStart", false.into()),
                ("onEnd", false.into()),
                ("onResolve", V::Arr(on_resolve)),
                ("onLoad", V::Arr(on_load)),
            ]));
        }
        let entries = opt
            .entry_points
            .iter()
            .map(|e| V::Arr(vec!["".into(), e.as_str().into()]))
            .collect();
        let mut req = vec![
            ("command", "build".into()),
            ("key", key.into()),
            ("entries", V::Arr(entries)),
            ("flags", strs(&opt.flags())),
            ("write", opt.write.into()),
            ("stdinContents", V::Null),
            ("stdinResolveDir", V::Null),
            ("absWorkingDir", opt.abs_working_dir.as_str().into()),
            ("nodePaths", strs(&opt.node_paths)),
            ("context", false.into()),
            ("plugins", V::Arr(plugins)),
            ("mangleCache", V::Null),
        ];
        if let Some(s) = &opt.stdin {
            req[5].1 = V::Bytes(s.contents.as_bytes().to_vec());
            if !s.resolve_dir.is_empty() {
                req[6].1 = s.resolve_dir.as_str().into();
            }
        }
        self.inner.active.lock().unwrap().insert(key, Arc::new(active));
        let res = self.request(map(req));
        self.inner.active.lock().unwrap().remove(&key);
        let v = match res {
            Ok(v) => v,
            Err(e) => return BuildResult { errors: vec![Message::text(&e)], ..Default::default() },
        };
        if let Some(e) = v.get("error") {
            return BuildResult { errors: vec![Message::text(e.str())], ..Default::default() };
        }
        BuildResult {
            errors: v.get("errors").map(messages).unwrap_or_default(),
            warnings: v.get("warnings").map(messages).unwrap_or_default(),
            output_files: v
                .get("outputFiles")
                .map(|a| {
                    a.arr()
                        .iter()
                        .map(|f| OutputFile { path: f.gs("path"), contents: f.get("contents").map(V::bytes).unwrap_or_default() })
                        .collect()
                })
                .unwrap_or_default(),
            metafile: v.get("metafile").map(|m| String::from_utf8_lossy(&m.bytes()).into_owned()).unwrap_or_default(),
        }
    }

    /// `api.Transform` with a loader, a target and a raw tsconfig.
    pub fn transform(&self, input: &str, loader: &str, target: &str, tsconfig_raw: &str) -> TransformResult {
        let t0 = std::time::Instant::now();
        let r = self.transform_inner(input, loader, target, tsconfig_raw);
        let ns = t0.elapsed().as_nanos() as u64;
        TRANSFORM_N.fetch_add(1, Ordering::Relaxed);
        TRANSFORM_NS.fetch_add(ns, Ordering::Relaxed);
        r
    }

    fn transform_inner(&self, input: &str, loader: &str, target: &str, tsconfig_raw: &str) -> TransformResult {
        let mut flags = vec!["--log-level=silent".to_string(), "--log-limit=0".to_string()];
        if !target.is_empty() {
            flags.push(format!("--target={target}"));
        }
        if !tsconfig_raw.is_empty() {
            flags.push(format!("--tsconfig-raw={tsconfig_raw}"));
        }
        if !loader.is_empty() {
            flags.push(format!("--loader={loader}"));
        }
        let req = map(vec![
            ("command", "transform".into()),
            ("flags", strs(&flags)),
            ("inputFS", false.into()),
            ("input", V::Bytes(input.as_bytes().to_vec())),
            ("mangleCache", V::Null),
        ]);
        match self.request(req) {
            Err(e) => TransformResult { code: String::new(), errors: vec![Message::text(&e)] },
            Ok(v) => {
                if let Some(e) = v.get("error") {
                    return TransformResult { code: String::new(), errors: vec![Message::text(e.str())] };
                }
                TransformResult { code: v.gs("code"), errors: v.get("errors").map(messages).unwrap_or_default() }
            }
        }
    }
}

/// The `Service` a caller asked for, else the process's one sidecar.
pub fn pick(svc: &Option<Service>) -> Result<Service, String> {
    match svc {
        Some(s) => Ok(s.clone()),
        None => service().cloned().map_err(|e| e.clone()),
    }
}

pub fn build_for(svc: &Option<Service>, opt: &BuildOptions) -> BuildResult {
    match pick(svc) {
        Ok(s) => s.build(opt),
        Err(e) => BuildResult { errors: vec![Message::text(&e)], ..Default::default() },
    }
}

pub fn transform_for(svc: &Option<Service>, input: &str, loader: &str, target: &str, tsconfig_raw: &str) -> TransformResult {
    match pick(svc) {
        Ok(s) => s.transform(input, loader, target, tsconfig_raw),
        Err(e) => TransformResult { code: String::new(), errors: vec![Message::text(&e)] },
    }
}

// ---------------------------------------------------------------- binary

/// `@esbuild/<platform>` for this machine, with the sha512 of its
/// `VERSION` tarball as the registry published it.
fn platform_package() -> Option<(&'static str, &'static str)> {
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    Some(match (os, arch) {
        ("linux", "x86_64") => ("linux-x64", "4xTZr1FUmSoQW4XIWmit3tzQrUTZM+N3P0XV8xROKYF50XfI7xeO90+1bZvNwxIufQ9hDQVRJH5YhgPVF8A/HQ=="),
        ("linux", "aarch64") => ("linux-arm64", "pW4AC0P3it8c7do9MVM4p51FzHzdM/TZrerurgRcHJ2WTa1VQ1CIq18xncfpBJw4ojkiZZrKW2yIBWBP92j6Ug=="),
        ("macos", "x86_64") => ("darwin-x64", "uq6suIWYP37qzGddBKPw5QEQPi6HiLGsO7UmkpfyaYNQ3D+rN6w6WfwH+nuqcGXWvawGwxOEroO4YGnFh95azw=="),
        ("macos", "aarch64") => ("darwin-arm64", "n4KqkOQrraxHJcgjM1RvwbigfQKIKJVpM7xp+KsxiyUSrRdIXnt73VhrPAx0fV44hgfmIVKjxMN9J1t5jySVkw=="),
        ("windows", "x86_64") => ("win32-x64", "5ebpxr3nWMzrL/rnUI755Jkuee0bHL/Gq0WTF9lvcpv73wAp5eu8MfBUgWK9bhWvZjj7yX8etf/8tI8Ney695g=="),
        ("windows", "aarch64") => ("win32-arm64", "PIhhEkE9uPBleRBrQEJpUn7MBnibZzbGzYWPmY3x+YoVg/95zbjB4CxPPOQ8l5tYYM4mMaCthF8/1DIfBQQyWQ=="),
        _ => return None,
    })
}

fn exe_name() -> &'static str {
    if cfg!(windows) {
        "esbuild.exe"
    } else {
        "esbuild"
    }
}

/// Go's `os.UserCacheDir`.
pub fn user_cache_dir() -> Option<PathBuf> {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    if cfg!(windows) {
        env("LocalAppData").or_else(|| env("LOCALAPPDATA")).map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| PathBuf::from(h).join("Library").join("Caches"))
    } else {
        env("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| env("HOME").map(|h| PathBuf::from(h).join(".cache")))
    }
}

/// Where the sidecar binary is: `$AETOX_ESBUILD`, beside this executable,
/// in the user cache, or fetched there from the registry (sha512-checked).
pub fn binary() -> Result<PathBuf, String> {
    if let Ok(p) = std::env::var("AETOX_ESBUILD") {
        if !p.is_empty() {
            return Ok(PathBuf::from(p));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        // Beside the binary as invoked, then beside the file a symlink names
        // (the macOS archive links into its .app).
        let real = std::fs::canonicalize(&exe).unwrap_or_else(|_| exe.clone());
        for e in [&exe, &real] {
            if let Some(dir) = e.parent() {
                let p = dir.join(exe_name());
                if p.is_file() {
                    return Ok(p);
                }
            }
        }
    }
    let cache = user_cache_dir()
        .ok_or("esbuild sidecar: no user cache directory (set AETOX_ESBUILD)")?
        .join("aetox-rt")
        .join(format!("esbuild-{VERSION}"));
    let bin = cache.join(exe_name());
    if bin.is_file() {
        return Ok(bin);
    }
    provision(&cache)?;
    Ok(bin)
}

fn provision(dest: &Path) -> Result<(), String> {
    use base64::Engine;
    use sha2::{Digest, Sha512};
    let (plat, want) = platform_package()
        .ok_or_else(|| format!("esbuild sidecar: no @esbuild package for {}/{} (set AETOX_ESBUILD)", std::env::consts::OS, std::env::consts::ARCH))?;
    let name = format!("@esbuild/{plat}");
    let url = super::super::npmfetch::tarball_url(&super::super::npmfetch::registry_from_env(), &name, VERSION);
    let data = super::super::npmfetch::download(&url).map_err(|e| format!("esbuild sidecar: {e}"))?;
    let got = base64::engine::general_purpose::STANDARD.encode(Sha512::digest(&data));
    if got != want {
        return Err(format!("esbuild sidecar: integrity mismatch for {name}@{VERSION} from {url}: want sha512-{want}, got sha512-{got}"));
    }
    let parent = dest.parent().ok_or("esbuild sidecar: bad cache path")?;
    std::fs::create_dir_all(parent).map_err(|e| format!("esbuild sidecar: {e}"))?;
    let tmp = super::super::mkdir_temp(Some(parent), "esbuild-*")?;
    let pkg = tmp.join("pkg");
    super::super::tar::extract_tgz(&data, &pkg)?;
    let found = [pkg.join("bin").join(exe_name()), pkg.join(exe_name())].into_iter().find(|p| p.is_file());
    let Some(found) = found else {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(format!("esbuild sidecar: {name}@{VERSION} holds no {}", exe_name()));
    };
    let stage = tmp.join("out");
    std::fs::create_dir_all(&stage).map_err(|e| format!("esbuild sidecar: {e}"))?;
    let body = std::fs::read(&found).map_err(|e| format!("esbuild sidecar: {e}"))?;
    super::super::tar::write_mode(&stage.join(exe_name()), &body, 0o755).map_err(|e| format!("esbuild sidecar: {e}"))?;
    if std::fs::rename(&stage, dest).is_err() && !dest.join(exe_name()).is_file() {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(format!("esbuild sidecar: cannot place {}", dest.display()));
    }
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_round_trip() {
        let v = map(vec![
            ("a", V::Arr(vec![V::Null, true.into(), 7u32.into(), "x".into(), V::Bytes(vec![1, 2])])),
            ("b", map(vec![("c", "d".into())])),
        ]);
        let p = packet(5, true, &v);
        assert_eq!(u32::from_le_bytes([p[0], p[1], p[2], p[3]]) as usize, p.len() - 4);
        let mut at = 4;
        assert_eq!(get_u32(&p, &mut at).unwrap(), 10);
        assert_eq!(decode(&p, &mut at).unwrap(), v);
    }

    #[test]
    fn go_message_format() {
        let m = Message {
            text: "boom".into(),
            location: Some(Location { file: "a.ts".into(), namespace: "file".into(), line: 3, column: 4 }),
        };
        assert_eq!(format_message(&m), "file:a.ts:3:4: boom");
    }
}
