//! vitest-style test files in the host: one bundle per file (or a batch),
//! run by `runner.mjs` against the host's vitest shim, with an in-host DOM
//! (jsdom or happy-dom) when the file or project asks for one.

use super::bundle::{self, is_file, SvelteCache};
use super::runner::{self, Runner};
use super::{base, dir, go_quote, join};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use regex::Regex;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, SystemTime};

const DRIVER: &str = include_str!("runner.mjs");
const DOM_INSTALLER: &str = include_str!("dom.mjs");
const JSDOM_WINDOW: &str = include_str!("jsdom-window.mjs");

pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(300);
pub const TEST_GRANT_ENV: &str = "AETOX_TEST_GRANT";

#[derive(serde::Deserialize, Clone, Debug, Default)]
pub struct Failure {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub file: String,
    #[serde(default, deserialize_with = "super::bundle::null_default")]
    pub line: i64,
}

#[derive(serde::Deserialize, Clone, Debug, Default)]
pub struct Report {
    #[serde(default)]
    pub passed: i64,
    #[serde(default)]
    pub failed: i64,
    #[serde(default)]
    pub skipped: i64,
    #[serde(default, deserialize_with = "bundle::null_default")]
    pub failures: Vec<Failure>,
    #[serde(rename = "loadError", default, deserialize_with = "bundle::null_default")]
    pub load_error: String,
    /// Paths outside the grant that the file asked for and that exist.
    #[serde(default)]
    pub refused: Vec<String>,
    /// Each describe with no test in it, or one without a name for the whole
    /// file (vitest.js). `Vitest::judge` makes failures of them.
    #[serde(default)]
    pub testless: Vec<Failure>,
}

impl Report {
    pub fn load(e: impl Into<String>) -> Report {
        Report { load_error: e.into(), ..Default::default() }
    }
}

static SUITE_SEQ: AtomicU64 = AtomicU64::new(0);

fn suite_dir(root: &str) -> String {
    let b = join(&[root, ".aetox-rt", "tmp", "tests"]);
    let d = join(&[&b, &format!("s{}-{}", std::process::id(), SUITE_SEQ.fetch_add(1, Ordering::Relaxed) + 1)]);
    if std::fs::create_dir_all(&d).is_err() {
        return d;
    }
    let cutoff = SystemTime::now() - Duration::from_secs(3600);
    if let Ok(ents) = std::fs::read_dir(&b) {
        for e in ents.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) || !name.starts_with('s') {
                continue;
            }
            if e.metadata().and_then(|m| m.modified()).map(|m| m < cutoff).unwrap_or(false) {
                let _ = std::fs::remove_dir_all(join(&[&b, &name]));
            }
        }
    }
    d
}

pub fn parse_test_grant(value: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for part in value.split([';', ',']) {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        if p.contains('*') {
            return Err(format!("{TEST_GRANT_ENV}: \"{p}\" contains a wildcard; grant a directory, not a pattern"));
        }
        if !bundle::is_abs(p) {
            return Err(format!("{TEST_GRANT_ENV}: \"{p}\" is not an absolute path"));
        }
        out.push(super::clean(p));
    }
    Ok(out)
}

fn suite_grant(root: &str, dom_root: &str, extra: &[String]) -> Vec<String> {
    let same = |a: &str, b: &str| {
        if cfg!(windows) {
            super::clean(a).eq_ignore_ascii_case(&super::clean(b))
        } else {
            super::clean(a) == super::clean(b)
        }
    };
    let mut grant = vec![root.to_string()];
    let mut add = |p: &str| {
        if p.is_empty() || grant.iter().any(|g| same(g, p)) {
            return;
        }
        grant.push(p.to_string());
    };
    if !dom_root.is_empty() && !dom_root.starts_with(root) {
        add(dom_root);
    }
    if let Some(p) = bundle::linked_modules(root) {
        add(&p);
    }
    for p in extra {
        add(p);
    }
    grant
}

#[derive(Clone, Default)]
pub struct SuiteOptions {
    pub rtd: String,
    pub root: String,
    pub timeout: Duration,
    pub dom: String,
    pub dom_root: String,
    pub heap_mb: i64,
    /// Beside what a config at `root` says.
    pub globals: bool,
    pub cache: Option<Arc<SvelteCache>>,
    pub allow_net: Vec<String>,
    /// Folders the tests may read beside the project's own.
    pub allow_fs: Vec<String>,
    pub allow_run: Vec<String>,
    pub allow_native: Vec<String>,
    /// `None` hands the tests this process's whole environment, as vitest does.
    pub env_names: Option<Vec<String>>,
    pub cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
}

pub struct Suite {
    rn: Runner,
    root: String,
    rtd: String,
    dir: String,
    cache: Arc<SvelteCache>,
    out: Arc<Mutex<Vec<String>>>,
    globals: bool,
    setup: Vec<String>,
    options: String,
    seq: i64,
    dom: String,
}

impl Suite {
    pub fn new(o: SuiteOptions) -> Result<Suite, String> {
        let mut extra = parse_test_grant(&std::env::var(TEST_GRANT_ENV).unwrap_or_default())?;
        extra.extend(o.allow_fs);
        let timeout = if o.timeout.is_zero() { DEFAULT_TIMEOUT } else { o.timeout };
        let cfg = bundle::read_config(&o.root).unwrap_or_default();
        let heap = if o.heap_mb <= 0 { 1024 } else { o.heap_mb };
        let out: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = out.clone();
        let rn = Runner::new(runner::Options {
            rtd_path: PathBuf::from(&o.rtd),
            cwd: o.root.clone(),
            timeout,
            heap_mb: heap,
            allow_fs: suite_grant(&o.root, &o.dom_root, &extra),
            allow_net: o.allow_net,
            allow_run: o.allow_run,
            allow_native: o.allow_native,
            allow_env: vec!["*".into()],
            env_names: o.env_names,
            cancel: o.cancel,
            on_event: Some(Arc::new(move |line: &str| {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
                    if v.get("ev").and_then(|e| e.as_str()) == Some("out") {
                        sink.lock().unwrap().push(v.get("text").and_then(|t| t.as_str()).unwrap_or("").to_string());
                    }
                }
            })),
            ..Default::default()
        });
        Ok(Suite {
            rn,
            dir: suite_dir(&o.root),
            cache: o.cache.unwrap_or_else(|| Arc::new(SvelteCache::new_test(&o.root, "", &o.rtd))),
            root: o.root,
            rtd: o.rtd,
            out,
            globals: o.globals || cfg.test.globals,
            setup: cfg.test.setup_files,
            options: serde_json::Value::Object(cfg.test.options).to_string(),
            seq: 0,
            dom: o.dom,
        })
    }

    pub fn hosts(&self) -> usize {
        self.rn.hosts()
    }

    pub fn peak_rss_mb(&self) -> i64 {
        self.rn.peak_rss_mb()
    }

    pub fn close(&mut self) {
        self.rn.close();
    }

    pub fn run_file_dom(&mut self, file: &str, need_dom: bool) -> Result<Report, String> {
        let abs = super::abs_string(file);
        let tmp = join(&[&self.root, ".aetox-rt", "tmp", "tests"]);
        std::fs::create_dir_all(&tmp).map_err(|e| super::io_err_op("mkdir", Path::new(&tmp), &e))?;
        let drv = write_driver(&self.dir)?;
        self.seq += 1;
        let entry = match bundle::entry::test_entry(&self.root, &tmp, &abs, &self.setup, self.seq) {
            Ok(e) => e,
            Err(e) => return Ok(Report::load(e)),
        };
        let bundled = match bundle::entry::build_entry(
            &bundle::Options {
                root: self.root.clone(),
                store: self.root.clone(),
                rtd: self.rtd.clone(),
                cache: Some(self.cache.clone()),
                ..Default::default()
            },
            &entry,
            &join(&[&tmp, "bundle.mjs"]),
        ) {
            Ok(b) => b,
            Err(e) => return Ok(Report::load(e)),
        };
        self.run(&drv, &abs, &bundled, need_dom)
    }

    pub fn run_bundled_dom(&mut self, file: &str, bundled: &str, need_dom: bool) -> Result<Report, String> {
        let drv = write_driver(&self.dir)?;
        self.run(&drv, &super::abs_string(file), bundled, need_dom)
    }

    fn run(&mut self, drv: &str, file: &str, bundled: &str, need_dom: bool) -> Result<Report, String> {
        self.out.lock().unwrap().clear();
        let mut argv = Vec::new();
        if self.globals {
            argv.push("--globals".to_string());
        }
        if need_dom && !self.dom.is_empty() {
            argv.push(format!("--dom={}", self.dom));
        }
        argv.push(format!("--test={file}"));
        argv.push(format!("--config={}", self.options));
        argv.push(bundled.to_string());
        let term = self.rn.job(drv, &argv);
        let out = self.out.lock().unwrap().clone();
        match term.ev.as_str() {
            "job.result" => {}
            "job.error" => return Ok(Report::load(term.message)),
            "job.killed" => return Ok(Report::load(format!("killed ({})", term.reason))),
            _ => return Ok(Report::load(term.internal)),
        }
        // What the file prints as it ends, as node:test does, may follow the report.
        let ours = |l: &&String| l.starts_with("{\"passed\":") || l.starts_with("{\"loadError\":");
        let Some(last) = out.iter().rev().find(ours) else { return Ok(Report::load("the test file printed no result")) };
        let rep: Report = serde_json::from_str(last).map_err(|e| format!("test result: {e}"))?;
        if rep.load_error.is_empty() && rep.passed == 0 && rep.failed == 0 && rep.skipped == 0 {
            for line in &out {
                if let Ok(p) = serde_json::from_str::<Report>(line) {
                    if !p.load_error.is_empty() {
                        return Ok(p);
                    }
                }
            }
        }
        Ok(rep)
    }
}

fn write_driver(d: &str) -> Result<String, String> {
    std::fs::create_dir_all(d).map_err(|e| super::io_err_op("mkdir", Path::new(d), &e))?;
    let dom = join(&[d, "dom.mjs"]);
    std::fs::write(&dom, DOM_INSTALLER).map_err(|e| super::io_err_op("open", Path::new(&dom), &e))?;
    let drv = join(&[d, "runner.mjs"]);
    std::fs::write(&drv, DRIVER).map_err(|e| super::io_err_op("open", Path::new(&drv), &e))?;
    Ok(drv)
}

pub fn needs_dom(src: &str) -> bool {
    src.contains("@testing-library/svelte")
}

/// The first one anywhere in the file: vitest looks for it with this very pattern.
fn docblock_environment(src: &str) -> String {
    static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"@(?:vitest|jest)-environment\s+([\w-]+)\b").unwrap());
    MARK.captures(src).map(|c| c[1].to_string()).unwrap_or_default()
}

pub fn needs_dom_for(src: &str, project_env: &str) -> (bool, String) {
    let env = docblock_environment(src);
    if !env.is_empty() {
        if env.eq_ignore_ascii_case("node") {
            return (false, "docblock @vitest-environment node".into());
        }
        return (true, format!("docblock @vitest-environment {env}"));
    }
    let env = project_env.trim();
    if !env.is_empty() {
        if env.eq_ignore_ascii_case("node") {
            return (false, "project environment node".into());
        }
        return (true, format!("project environment {env}"));
    }
    if needs_dom(src) {
        return (true, "import @testing-library/svelte".into());
    }
    (false, "no DOM signal".into())
}

pub fn dom_environment(src: &str, project_env: &str) -> String {
    let env = docblock_environment(src);
    if !env.trim().is_empty() {
        return env.trim().to_string();
    }
    project_env.trim().to_string()
}

pub fn in_host_dom(env: &str) -> bool {
    matches!(env.trim().to_lowercase().as_str(), "jsdom" | "happy-dom")
}

pub fn dom_route(mode: &str, env: &str) -> bool {
    match mode {
        "host" | "hybrid" => true,
        "auto" => in_host_dom(env),
        _ => false,
    }
}

pub fn project_environment(root: &str) -> String {
    if let Ok(cfg) = bundle::read_config(root) {
        let env = cfg.test.environment.trim();
        if !env.is_empty() {
            return env.to_string();
        }
    }
    for name in ["vite.config.ts", "vite.config.js", "vite.config.mjs"] {
        let Ok(b) = std::fs::read(join(&[root, name])) else { continue };
        let env = environment_from_vite_config(&String::from_utf8_lossy(&b));
        if !env.is_empty() {
            return env;
        }
    }
    String::new()
}

fn ident_byte(b: u8) -> bool {
    b == b'_' || b == b'$' || b.is_ascii_alphanumeric()
}

fn space_byte(b: u8) -> bool {
    b == b' ' || b == b'\t' || b == b'\n' || b == b'\r'
}

fn environment_from_vite_config(s: &str) -> String {
    match vite_test_block(s) {
        Some((a, b)) => environment_in(&s[a..b]),
        None => String::new(),
    }
}

fn vite_test_block(s: &str) -> Option<(usize, usize)> {
    let b = s.as_bytes();
    let mut from = 0;
    loop {
        let i = from + s[from..].find("test")?;
        from = i + 4;
        if (i > 0 && ident_byte(b[i - 1])) || (from < b.len() && ident_byte(b[from])) {
            continue;
        }
        let mut k = from;
        while k < b.len() && space_byte(b[k]) {
            k += 1;
        }
        if k >= b.len() || b[k] != b':' {
            continue;
        }
        k += 1;
        while k < b.len() && space_byte(b[k]) {
            k += 1;
        }
        if k >= b.len() || b[k] != b'{' {
            continue;
        }
        let close = match_brace(b, k)?;
        return Some((k + 1, close));
    }
}

fn match_brace(s: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0;
    let mut i = open;
    while i < s.len() {
        match s[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            q @ (b'\'' | b'"' | b'`') => {
                i += 1;
                while i < s.len() {
                    if s[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if s[i] == q {
                        break;
                    }
                    i += 1;
                }
            }
            b'/' => {
                if i + 1 < s.len() && s[i + 1] == b'/' {
                    while i < s.len() && s[i] != b'\n' {
                        i += 1;
                    }
                } else if i + 1 < s.len() && s[i + 1] == b'*' {
                    i += 2;
                    while i + 1 < s.len() && !(s[i] == b'*' && s[i + 1] == b'/') {
                        i += 1;
                    }
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn environment_in(block: &str) -> String {
    const KEY: &str = "environment";
    let b = block.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let Some(j) = block[i..].find(KEY) else { return String::new() };
        let j = i + j;
        i = j + KEY.len();
        if (j > 0 && ident_byte(b[j - 1])) || (i < b.len() && ident_byte(b[i])) {
            continue;
        }
        let mut k = i;
        while k < b.len() && space_byte(b[k]) {
            k += 1;
        }
        if k >= b.len() || b[k] != b':' {
            continue;
        }
        k += 1;
        while k < b.len() && space_byte(b[k]) {
            k += 1;
        }
        if k >= b.len() {
            return String::new();
        }
        let q = b[k];
        if q != b'\'' && q != b'"' && q != b'`' {
            continue;
        }
        k += 1;
        let start = k;
        while k < b.len() && b[k] != q {
            k += 1;
        }
        return block[start..k].trim().to_string();
    }
    String::new()
}

#[derive(Clone, Debug, Default)]
pub struct DomLookup {
    pub spec: String,
    pub root: String,
    pub name: String,
    pub version: String,
    pub wanted: String,
    pub fallback: bool,
}

pub fn dom_library(root: &str, env: &str) -> Result<DomLookup, String> {
    let explicit = std::env::var("AETOX_DOM_MODULE").unwrap_or_default();
    let explicit = explicit.trim();
    if !explicit.is_empty() {
        let l = lookup_package(explicit).map_err(|e| format!("AETOX_DOM_MODULE: {e}"))?;
        return with_window(root, l);
    }
    let want = env.trim().to_lowercase();
    match want.as_str() {
        "" | "node" => return Ok(DomLookup::default()),
        "jsdom" | "happy-dom" => {}
        _ => return Err(format!("environment {} cannot run in the host: only jsdom and happy-dom can", go_quote(env))),
    }
    if let Some(l) = find_dom_library(root, &want) {
        return with_window(root, l);
    }
    if want == "jsdom" {
        if let Some(mut l) = find_dom_library(root, "happy-dom") {
            l.wanted = "jsdom".into();
            l.fallback = true;
            return Ok(l);
        }
    }
    Err(format!(
        "no {want} for the host: install it (aetox-rt fetch, or npm i -D {want}), or point AETOX_DOM_MODULE at one"
    ))
}

fn find_dom_library(root: &str, name: &str) -> Option<DomLookup> {
    let mut cands = vec![join(&[root, "node_modules", name]), join(&[root, ".aetox-rt", "store", "node_modules", name])];
    // The packages of a workspace lie above the package that is tested.
    let mut up = dir(root);
    while !up.is_empty() && up != dir(&up) {
        cands.push(join(&[&up, "node_modules", name]));
        up = dir(&up);
    }
    if let Some(c) = bundle::sidecar::user_cache_dir() {
        cands.push(join(&[&super::path_string(&c), "aetox-rt", "dom", "node_modules", name]));
    }
    for d in cands {
        if !bundle::is_dir(&d) {
            continue;
        }
        match lookup_package(&d) {
            Ok(l) if l.name == name => return Some(l),
            _ => continue,
        }
    }
    None
}

fn with_window(root: &str, mut l: DomLookup) -> Result<DomLookup, String> {
    if l.name != "jsdom" {
        return Ok(l);
    }
    let d = join(&[root, ".aetox-rt", "tmp", "tests"]);
    std::fs::create_dir_all(&d).map_err(|e| super::io_err_op("mkdir", Path::new(&d), &e))?;
    let src = JSDOM_WINDOW.replace("\"__AETOX_JSDOM_ENTRY__\"", &go_quote(&l.spec));
    let p = join(&[&d, "jsdom-window.mjs"]);
    std::fs::write(&p, src).map_err(|e| super::io_err_op("open", Path::new(&p), &e))?;
    l.spec = file_url(&p);
    Ok(l)
}

fn lookup_package(d: &str) -> Result<DomLookup, String> {
    let st = std::fs::metadata(d).map_err(|e| super::io_err_op("stat", Path::new(d), &e))?;
    if !st.is_dir() {
        return finish_lookup(d, &dir(&dir(d)));
    }
    #[derive(serde::Deserialize, Default)]
    struct Pj {
        #[serde(default, deserialize_with = "bundle::null_default")]
        main: String,
        #[serde(default, deserialize_with = "bundle::null_default")]
        module: String,
    }
    // Where a package really is, its own packages are found: pnpm has them beside
    // it there, and nothing under the name it is linked by.
    let real = std::fs::canonicalize(d).map(|p| super::path_string(&p)).unwrap_or_default();
    let d = real.strip_prefix(r"\\?\").filter(|p| !p.starts_with("UNC")).unwrap_or(if real.is_empty() { d } else { &real });
    let p = join(&[d, "package.json"]);
    let raw = std::fs::read(&p).map_err(|e| super::io_err_op("open", Path::new(&p), &e))?;
    let pj: Pj = serde_json::from_slice(&raw).map_err(|e| format!("{d}/package.json: {e}"))?;
    let mut entry = if pj.module.is_empty() { pj.main } else { pj.module };
    if entry.is_empty() {
        entry = "index.js".into();
    }
    if !entry.starts_with("./") {
        entry = format!("./{entry}");
    }
    finish_lookup(&join(&[d, &bundle::from_slash(&entry)]), d)
}

fn finish_lookup(entry: &str, d: &str) -> Result<DomLookup, String> {
    let abs = super::abs_string(entry);
    std::fs::metadata(&abs).map_err(|e| super::io_err_op("stat", Path::new(&abs), &e))?;
    let mut l = DomLookup { spec: file_url(&abs), root: dir(&dir(d)), ..Default::default() };
    if let Ok(raw) = std::fs::read(join(&[d, "package.json"])) {
        #[derive(serde::Deserialize, Default)]
        struct Pj {
            #[serde(default, deserialize_with = "bundle::null_default")]
            name: String,
            #[serde(default, deserialize_with = "bundle::null_default")]
            version: String,
        }
        if let Ok(pj) = serde_json::from_slice::<Pj>(&raw) {
            l.name = pj.name;
            l.version = pj.version;
        }
    }
    if l.name.is_empty() {
        l.name = base(d);
    }
    Ok(l)
}

fn file_url(p: &str) -> String {
    let s = p.replace('\\', "/");
    if s.starts_with('/') {
        format!("file://{s}")
    } else {
        format!("file:///{s}")
    }
}

pub fn has_vitest_import(s: &str) -> bool {
    ["\"vitest\"", "'vitest'"].iter().any(|q| s.contains(&format!("from {q}")) || s.contains(&format!("import({q}")))
}

/// What vitest makes of the files of one project: which it runs, and which of
/// those it fails because there is no test in them.
#[derive(Clone, Default)]
pub struct Vitest {
    root: String,
    cfg: bundle::TestConfig,
    project: bool,
}

impl Vitest {
    /// The project at `root`: vitest's where a config or package.json says so.
    pub fn of(root: &str) -> Vitest {
        let cfg = bundle::read_config(root).unwrap_or_default().test;
        let project = cfg.vitest || cfg.globals || depends_on_vitest(root);
        Vitest { root: super::abs_string(root), cfg, project }
    }

    /// The project `at` is in: the nearest folder that says it is one, up to `top`
    /// and among those `may` allows; `at` itself where there is none.
    pub fn around(at: &str, top: &str, may: impl Fn(&str) -> bool) -> Vitest {
        let mut d = super::abs_string(at);
        loop {
            if says_vitest(&d) && may(&d) {
                return Vitest::of(&d);
            }
            if below(top, &d).is_none() {
                return Vitest::of(at);
            }
            d = dir(&d);
        }
    }

    /// The project `at` is in, looked for up to the top of its repository.
    pub fn near(at: &str) -> Vitest {
        let mut d = super::abs_string(at);
        loop {
            if says_vitest(&d) {
                return Vitest::of(&d);
            }
            let up = dir(&d);
            if up.len() >= d.len() || Path::new(&d).join(".git").exists() {
                return Vitest::of(at);
            }
            d = up;
        }
    }

    pub fn globals(&self) -> bool {
        self.cfg.globals
    }

    /// The files to run of `folder`, a folder somebody named; `here` is where
    /// they stand. In a vitest project they are what its config takes, elsewhere
    /// what is named *.test.* or *.spec.*. Only a plain folder with none of those
    /// is run whole: the other scripts of a project build, publish and write files.
    pub fn files_in(&self, folder: &str, here: &str, include: &str) -> Result<Vec<String>, String> {
        let hit = |f: &String| include.is_empty() || super::pkg::workspace::go_match(include, &base(f)).unwrap_or(false);
        let abs = super::abs_string(folder);
        let found = bundle::viteconf::tests_in(&self.cfg, &self.root, &abs);
        let found: Vec<String> = found
            .iter()
            .filter_map(|p| Path::new(p).strip_prefix(&abs).ok())
            .map(|rel| join(&[folder, &super::path_string(rel)]))
            .filter(hit)
            .collect();
        if !found.is_empty() {
            return Ok(found);
        }
        let matching = if include.is_empty() { String::new() } else { format!(" that matches {include}") };
        if self.project {
            return Err(format!("no file in {folder}{matching} is a test by the project's vitest config; name the files to run"));
        }
        let has = |f: &str| Path::new(&abs).join(f).exists();
        let project = same(&abs, here) || below(&abs, here).is_some() || has("package.json") || has(".git") || says_vitest(&abs);
        if project && include.is_empty() {
            return Err(format!("no *.test.* or *.spec.* file in {folder}; name the files to run"));
        }
        let all: Vec<String> = runner::discover(folder)?.into_iter().filter(hit).collect();
        if all.is_empty() {
            return Err(format!("no .ts/.mts/.js/.mjs files in {folder}{matching}"));
        }
        Ok(all)
    }

    /// Whether `file` is vitest's to run. One of a vitest project need not name
    /// it: with `globals` nothing is imported, and a helper may bring the rest.
    pub fn runs(&self, file: &str, src: &str) -> bool {
        has_vitest_import(src) || (self.project && self.takes(file))
    }

    /// The report of a file vitest runs, failed where vitest fails it for having
    /// no test. A module that is no test file, such as a helper, is not.
    pub fn judge(&self, file: &str, mut rep: Report) -> Report {
        let testless = std::mem::take(&mut rep.testless);
        if testless.is_empty() || self.cfg.pass_with_no_tests || !rep.load_error.is_empty() {
            return rep;
        }
        if !self.takes(file) && !bundle::viteconf::takes(&bundle::TestConfig::default(), &base(file)) {
            return rep;
        }
        if testless[0].name.is_empty() {
            rep.load_error = format!("No test suite found in file {file}");
        } else {
            rep.failed += testless.len() as i64;
            rep.failures.extend(testless);
        }
        rep
    }

    fn takes(&self, file: &str) -> bool {
        below(&self.root, file).is_some_and(|rel| bundle::viteconf::takes(&self.cfg, &rel))
    }
}

/// Whether the folder itself says how its tests are run.
fn says_vitest(d: &str) -> bool {
    is_file(&join(&[d, "aetox.config.json"])) || bundle::viteconf::find(d).is_some() || depends_on_vitest(d)
}

fn same(a: &str, b: &str) -> bool {
    let [a, b] = [a, b].map(|p| super::to_slash(&super::abs_string(p)).trim_end_matches('/').to_string());
    if cfg!(windows) { a.eq_ignore_ascii_case(&b) } else { a == b }
}

/// `p` as seen from `root`, with slashes; `None` where it is not in there.
fn below(root: &str, p: &str) -> Option<String> {
    let root = super::to_slash(&super::abs_string(root)).trim_end_matches('/').to_string() + "/";
    let p = super::to_slash(&super::abs_string(p));
    let head = p.get(..root.len())?;
    let same = if cfg!(windows) { head.eq_ignore_ascii_case(&root) } else { head == root };
    same.then(|| p[root.len()..].to_string())
}

fn depends_on_vitest(root: &str) -> bool {
    let Ok(b) = std::fs::read(join(&[root, "package.json"])) else { return false };
    let Ok(p) = serde_json::from_slice::<serde_json::Value>(&b) else { return false };
    ["dependencies", "devDependencies"].iter().any(|k| p[k].get("vitest").is_some())
}

pub fn entry_files(root: &str, files: &[String]) -> Result<Vec<String>, String> {
    let cfg = bundle::read_config(root)?;
    if cfg.test.setup_files.is_empty() {
        return Ok(files.to_vec());
    }
    let tmp = join(&[root, ".aetox-rt", "tmp", "tests"]);
    std::fs::create_dir_all(&tmp).map_err(|e| super::io_err_op("mkdir", Path::new(&tmp), &e))?;
    let mut out = Vec::with_capacity(files.len());
    for (i, f) in files.iter().enumerate() {
        let abs = super::abs_string(f);
        out.push(bundle::entry::test_entry(root, &tmp, &abs, &cfg.test.setup_files, 1_000_000 + i as i64)?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docblock_and_vite() {
        assert_eq!(docblock_environment("/**\n * @vitest-environment jsdom\n */\nimport x"), "jsdom");
        // vitest 4.1.10 reads the whole file (`detectCodeBlock`).
        assert_eq!(docblock_environment("import x\n// @vitest-environment jsdom"), "jsdom");
        assert_eq!(docblock_environment("import x"), "");
        assert_eq!(environment_from_vite_config("export default { test: { environment: 'happy-dom' } }"), "happy-dom");
        assert!(dom_route("auto", "jsdom"));
        assert!(!dom_route("auto", ""));
    }

    #[test]
    fn which_files_are_vitests_and_which_fail_for_having_no_test() {
        let top = std::env::temp_dir().join(format!("aetox-testless-{}", std::process::id()));
        let app = top.join("app");
        std::fs::create_dir_all(app.join("src")).unwrap();
        std::fs::write(app.join("package.json"), r#"{"devDependencies":{"vitest":"4.1.12"}}"#).unwrap();
        let s = |p: &Path| crate::cli::path_string(p);
        let (test, helper, script) = (s(&app.join("src/a.test.ts")), s(&app.join("src/helper.ts")), s(&app.join("src/run.mjs")));
        let import = "import { vi } from 'vitest'";

        let v = Vitest::of(&s(&app));
        assert!(v.runs(&test, "") && v.runs(&helper, import) && !v.runs(&helper, "") && !v.runs(&script, ""));
        let none = |v: &Vitest, f: &str, names: &[&str]| {
            let testless = names.iter().map(|n| Failure { name: n.to_string(), ..Default::default() }).collect();
            v.judge(f, Report { testless, ..Default::default() })
        };
        assert!(none(&v, &test, &[""]).load_error.starts_with("No test suite found in file "));
        assert!(none(&v, &helper, &[""]).load_error.is_empty());
        let r = none(&v, &test, &["a", "b > c"]);
        assert_eq!((r.failed, r.failures[1].name.as_str()), (2, "b > c"));
        assert_eq!(none(&v, &test, &[]).failed, 0);
        let lenient = Vitest { cfg: bundle::TestConfig { pass_with_no_tests: true, ..Default::default() }, ..v.clone() };
        assert!(none(&lenient, &test, &[""]).load_error.is_empty());

        // Outside a vitest project only what names vitest is its to run.
        let out = Vitest::of(&s(&top));
        assert!(!out.runs(&test, "") && out.runs(&test, import));

        let src = s(&app.join("src"));
        assert!(Vitest::around(&src, &s(&top), |_| true).runs(&test, ""));
        assert!(!Vitest::around(&src, &s(&top), |_| false).runs(&test, ""));
        assert!(!Vitest::around(&src, &src, |_| true).runs(&test, ""), "no higher than the session's root");
        std::fs::remove_dir_all(&top).unwrap();
    }

    #[test]
    fn grant() {
        assert!(parse_test_grant("a/b").is_err());
        assert!(parse_test_grant("/a/*").is_err());
    }

    #[test]
    fn a_borrowed_node_modules_is_granted_and_an_own_one_is_not() {
        let t = super::super::mkdir_temp(None, "linked-*").unwrap();
        let (own, other) = (t.join("own"), t.join("main").join("node_modules").join("pkg"));
        std::fs::create_dir_all(own.join("node_modules").join("a")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let s = |p: &Path| super::super::path_string(p);
        assert_eq!(bundle::linked_modules(&s(&own)), None);
        let link = |to: &Path, at: &Path| {
            #[cfg(windows)]
            let ok = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(at).arg(to).output().unwrap().status.success();
            #[cfg(not(windows))]
            let ok = std::os::unix::fs::symlink(to, at).is_ok();
            assert!(ok);
        };
        let want = Some(std::fs::canonicalize(t.join("main").join("node_modules")).unwrap());
        let got = |r: &Path| bundle::linked_modules(&s(r)).map(|p| std::fs::canonicalize(p).unwrap());
        link(&other, &own.join("node_modules").join("b"));
        assert_eq!(got(&own), want, "a package that is a link");
        let tree = t.join("tree");
        std::fs::create_dir_all(&tree).unwrap();
        link(&t.join("main").join("node_modules"), &tree.join("node_modules"));
        assert_eq!(got(&tree), want, "the folder is a link");
        let _ = std::fs::remove_dir(own.join("node_modules").join("b")).or_else(|_| std::fs::remove_file(own.join("node_modules").join("b")));
        let _ = std::fs::remove_dir(tree.join("node_modules")).or_else(|_| std::fs::remove_file(tree.join("node_modules")));
        let _ = std::fs::remove_dir_all(&t);
    }
}
