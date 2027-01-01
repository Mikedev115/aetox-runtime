//! `aetox-rt test`: plain test files through the runner, vitest suites
//! through bundles (batched where they can be), DOM files in the host or a
//! browser; one `test` line per file and one `report` line.

use super::browser;
use super::bundle::{self, SvelteCache};
use super::flag::FlagSet;
use super::protocol::Loc;
use super::run::Common;
use super::runner::{Runner, TestResult};
use super::testsuite::{self as tests, DomLookup, Report, Suite, SuiteOptions};
use super::{base, failf, join, json_line, println_line, runtime_tag, PROTOCOL_V};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

#[derive(serde::Serialize)]
struct TestLine<'a> {
    v: i64,
    ev: &'a str,
    file: &'a str,
    ok: bool,
    ms: i64,
    #[serde(skip_serializing_if = "is_zero")]
    skipped: i64,
    #[serde(skip_serializing_if = "str::is_empty")]
    code: &'a str,
    /// Who has to act: see `protocol::failure_kind`.
    #[serde(skip_serializing_if = "str::is_empty")]
    kind: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    reason: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    message: &'a str,
    /// Every test that failed, by name; `message` is about the first of them.
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    failed: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    loc: &'a Option<Loc>,
    #[serde(skip_serializing_if = "str::is_empty")]
    via: &'a str,
    runtime: String,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

pub fn test_line(res: &TestResult) -> String {
    json_line(&TestLine {
        v: PROTOCOL_V,
        ev: "test",
        file: &res.file,
        ok: res.ok,
        ms: res.ms,
        skipped: res.skipped,
        code: &res.code,
        kind: if res.ok { "" } else { kind_of(res) },
        reason: &res.reason,
        message: &res.internal,
        failed: &res.failed,
        loc: &res.loc,
        via: &res.via,
        runtime: runtime_tag(),
    })
}

/// Whose failure a test file's is. Of several failing tests the first one that is
/// the code's decides, so a limit of the runtime never hides a broken test.
fn kind_of(res: &TestResult) -> &str {
    if !res.kind.is_empty() {
        return &res.kind;
    }
    if !res.reason.is_empty() {
        return "limit";
    }
    message_kind(&res.code, &res.internal)
}

pub fn message_kind(code: &str, message: &str) -> &'static str {
    match super::protocol::failure_kind(code, message) {
        "code" if message.contains("denied: native ") || message.contains("denied: fs ") => "grant",
        k => k,
    }
}

pub fn report_result(file: &str, rep: &Result<Report, String>) -> TestResult {
    let mut res = TestResult { file: file.to_string(), ..Default::default() };
    match rep {
        Err(e) => {
            res.code = "internal".into();
            res.internal = e.clone();
        }
        Ok(r) => {
            res.skipped = r.skipped;
            let note = refused_note(&r.refused);
            if !r.load_error.is_empty() {
                res.code = "load".into();
                res.internal = r.load_error.clone() + &note;
            } else if r.failed > 0 {
                res.code = "tests".into();
                res.failed = r.failures.iter().map(|f| f.name.clone()).collect();
                let kinds: Vec<&str> = r.failures.iter().map(|f| message_kind("", &f.message)).collect();
                res.kind = kinds.iter().find(|k| **k == "code").or(kinds.first()).unwrap_or(&"code").to_string();
                if res.kind == "code" && !note.is_empty() {
                    res.kind = "unsure".into();
                }
                if let Some(f) = r.failures.first() {
                    res.internal = format!("{}: {}{}", f.name, f.message, note);
                }
            } else {
                res.ok = true;
            }
        }
    }
    res
}

/// Under vitest a test reads the whole disk; here it is the project and what
/// `--allow-fs` adds. A failure after a refusal says so, with the way out.
fn refused_note(paths: &[String]) -> String {
    let probe = |p: &&String| !matches!(base(p).as_str(), "package.json" | "tsconfig.json" | "jsconfig.json");
    let real: Vec<&str> = paths.iter().filter(probe).map(String::as_str).collect();
    if real.is_empty() {
        return String::new();
    }
    let more = if real.len() > 3 { format!(" and {} more", real.len() - 3) } else { String::new() };
    format!(
        "\n\nNot allowed to read outside the project: {}{more}. `aetox-rt test --allow-fs=<folder>` allows a folder.",
        real[..real.len().min(3)].join(", ")
    )
}

fn same_name(f: &str) -> String {
    super::to_slash(&super::abs_string(f)).to_lowercase()
}

/// Which of `files` the project's own vitest passes. It runs on node, with all
/// that the account may do, and so only when it is asked for (`--confirm`).
fn ask_vitest(cwd: &str, files: &[&str]) -> Result<std::collections::HashSet<String>, String> {
    let vitest = join(&[cwd, "node_modules", "vitest", "vitest.mjs"]);
    if !std::path::Path::new(&vitest).is_file() {
        return Err("the project has no vitest installed".into());
    }
    let node = super::replay::look_path("node").ok_or("there is no node")?;
    let dir = join(&[cwd, ".aetox-rt", "tmp"]);
    std::fs::create_dir_all(&dir).map_err(|e| super::io_err_op("mkdir", std::path::Path::new(&dir), &e))?;
    #[derive(serde::Deserialize)]
    struct Said {
        #[serde(rename = "testResults")]
        files: Vec<File>,
    }
    #[derive(serde::Deserialize)]
    struct File {
        name: String,
        status: String,
    }
    let mut passed = std::collections::HashSet::new();
    // A command line has an end.
    for (n, some) in files.chunks(100).enumerate() {
        let out = join(&[&dir, &format!("confirm-{}-{n}.json", std::process::id())]);
        let mut args = vec![vitest.clone(), "run".into(), "--reporter=json".into(), format!("--outputFile={out}")];
        args.extend(some.iter().map(|f| super::to_slash(f)));
        // Without it vitest writes the snapshots it has not seen before.
        if std::env::var_os("CI").is_none() {
            std::env::set_var("CI", "1");
        }
        let ran = super::check::outside(&node, &args, cwd, Duration::from_secs(1800));
        let text = std::fs::read(&out);
        let _ = std::fs::remove_file(&out);
        ran?;
        let said: Said = serde_json::from_slice(&text.map_err(|_| "vitest gave no result")?).map_err(|e| format!("vitest: {e}"))?;
        passed.extend(said.files.iter().filter(|f| f.status == "passed").map(|f| same_name(&f.name)));
    }
    Ok(passed)
}

fn dom_tag(l: &DomLookup) -> String {
    if l.name.is_empty() {
        String::new()
    } else if l.version.is_empty() {
        l.name.clone()
    } else {
        format!("{}@{}", l.name, l.version)
    }
}

fn dom_run_tag(files: &[String], host_lib: &HashMap<String, DomLookup>) -> String {
    let mut tags: Vec<String> = Vec::new();
    for f in files {
        let Some(l) = host_lib.get(f) else { continue };
        let t = dom_tag(l);
        if t.is_empty() || tags.contains(&t) {
            continue;
        }
        tags.push(t);
    }
    tags.join(",")
}

fn env_num(name: &str, def: usize) -> usize {
    std::env::var(name).ok().and_then(|v| v.parse::<usize>().ok()).filter(|n| *n > 0).unwrap_or(def)
}

/// Like `env_num`, but an explicit `0` is a value rather than "unset".
fn env_num0(name: &str, def: usize) -> usize {
    std::env::var(name).ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(def)
}

const DEFAULT_BUILDERS_CAP: usize = 1;
const DEFAULT_MEMLIMIT_MB: usize = 0;
const DEFAULT_SIDECAR_RECYCLE: usize = 1;

fn set_env(name: &str) -> bool {
    std::env::var(name).map(|v| !v.is_empty()).unwrap_or(false)
}

struct Job {
    index: usize,
    bundled: String,
}

/// Scratch `aetox-rt test` writes under .aetox-rt/tmp. A finished run removes
/// its own tests-batch dir and test_entry sweeps old wrappers; whatever is
/// still older than this came from a run killed before its cleanup.
const STALE_TMP: Duration = Duration::from_secs(12 * 3600);

fn stale(md: &std::fs::Metadata, now: SystemTime) -> bool {
    md.modified()
        .ok()
        .and_then(|m| now.duration_since(m).ok())
        .map(|age| age > STALE_TMP)
        .unwrap_or(false)
}

fn sweep_stale_tmp(root: &str) {
    if std::env::var("AETOX_KEEP_TMP")
        .map(|v| !v.is_empty() && v != "0")
        .unwrap_or(false)
    {
        return;
    }
    let tmp = join(&[root, ".aetox-rt", "tmp"]);
    let now = SystemTime::now();
    for sub in ["tests-batch", "tests", "browser"] {
        let Ok(rd) = std::fs::read_dir(join(&[&tmp, sub])) else { continue };
        for e in rd.flatten() {
            let Ok(md) = e.metadata() else { continue };
            if !stale(&md, now) {
                continue;
            }
            if md.is_dir() {
                let _ = std::fs::remove_dir_all(e.path());
            } else {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let Ok(rd) = std::fs::read_dir(&tmp) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let digits = name
            .strip_prefix("bundle-")
            .or_else(|| name.strip_prefix("esbuild-"))
            .unwrap_or("");
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(md) = e.metadata() else { continue };
        if !md.is_dir() || !stale(&md, now) {
            continue;
        }
        let _ = std::fs::remove_dir_all(e.path());
    }
}

pub fn cmd_test(args: &[String]) -> i32 {
    let mut fs = FlagSet::new();
    Common::bind(&mut fs);
    fs.bool("verbose", false);
    fs.string("include", "");
    fs.string("dom", "auto");
    fs.bool("confirm", false);
    fs.coverage("coverage");
    if let Err(e) = fs.parse(args) {
        failf(format!("test: {e}"));
        return 2;
    }
    let mut c = match Common::finish(&fs) {
        Ok(c) => c,
        Err(e) => {
            failf(format!("test: {e}"));
            return 2;
        }
    };
    if !fs.visited("timeout") {
        c.timeout = tests::DEFAULT_TIMEOUT;
    }
    // Defaults from the 16 Dec 8-worker snapshot sweep (.aetox-rt/tmp/s5-configs.tsv):
    // builders=1, limit=0, recycle=1 ran 384.3 s at 5,553 MB tree peak; builders=1
    // unlimited with recycle off 369.0 s at 5,631 MB; 4 builders unlimited 395.6 s
    // at 9,934 MB; 4 builders with GOMEMLIMIT 400-512 and recycle 0/1/8 ran
    // 553-701 s at 5,058-6,554 MB (Go GC thrashing). The floor above the 3,900 MB
    // budget is the 16 test hosts plus the process-global sidecar that single-file
    // DOM builds (Suite::run_file_dom, service None) keep unchecked.
    // Explicit 0 in AETOX_MEMLIMIT_MB / AETOX_SIDECAR_RECYCLE turns that control off.
    bundle::sidecar::set_memlimit_mb(env_num0("AETOX_MEMLIMIT_MB", DEFAULT_MEMLIMIT_MB));
    let recycle = env_num0("AETOX_SIDECAR_RECYCLE", DEFAULT_SIDECAR_RECYCLE) as u32;
    let verbose = fs.get_bool("verbose");
    let confirm = fs.get_bool("confirm");
    let cov = fs.get_cov("coverage");
    let rest = fs.args().to_vec();
    let include = fs.get_str("include");
    let named = |f: &String| include.is_empty() || super::pkg::workspace::go_match(&include, &base(f)).unwrap_or(false);
    let mut files: Vec<String> = Vec::new();
    if rest.is_empty() {
        files = bundle::viteconf::tests_of(&super::getwd());
        if files.is_empty() {
            failf("test: no *.test.* or *.spec.* file below this folder; name a <dir> or files");
            return 2;
        }
        files.retain(named);
    }
    for a in &rest {
        let st = match std::fs::metadata(a) {
            Ok(s) => s,
            Err(e) => {
                failf(format!("test: {}", super::io_err_op("stat", std::path::Path::new(a), &e)));
                return 2;
            }
        };
        if !st.is_dir() {
            files.extend(Some(a.clone()).filter(named));
            continue;
        }
        match tests::Vitest::near(a).files_in(a, &super::getwd(), &include) {
            Ok(f) => files.extend(f),
            Err(e) => {
                failf(format!("test: {e}"));
                return 2;
            }
        }
    }
    // `test . src` names a file twice, and it has one result.
    let mut seen = std::collections::HashSet::new();
    files.retain(|f| seen.insert(super::abs_string(f)));
    if files.is_empty() {
        failf(format!("test: no file matches --include={include}"));
        return 2;
    }
    let cwd = super::getwd();
    sweep_stale_tmp(&cwd);
    if c.allow_all {
        for l in [&mut c.allow_fs, &mut c.allow_net, &mut c.allow_env, &mut c.allow_run, &mut c.allow_native] {
            *l = vec!["*".into()];
        }
    }
    let grants = SuiteOptions {
        allow_fs: c.allow_fs.iter().map(|p| if p == "*" { p.clone() } else { super::abs_string(p) }).collect(),
        allow_net: c.allow_net.clone(),
        allow_run: c.allow_run.clone(),
        allow_native: c.allow_native.clone(),
        ..Default::default()
    };
    let project_env = tests::project_environment(&cwd);
    let vitest = tests::Vitest::of(&cwd);
    let mode = fs.get_str("dom");
    let in_host_mode = mode == "host" || mode == "hybrid";
    let mut dom_libs: HashMap<String, DomLookup> = HashMap::new();
    let mut dom_lib_for = |env: &str| -> Result<DomLookup, String> {
        if let Some(l) = dom_libs.get(env) {
            return Ok(l.clone());
        }
        let l = tests::dom_library(&cwd, env)?;
        dom_libs.insert(env.to_string(), l.clone());
        if l.fallback {
            eprintln!("test: {} is not installed for the host; using {}", l.wanted, dom_tag(&l));
        }
        Ok(l)
    };
    if in_host_mode {
        if let Err(e) = dom_lib_for("happy-dom") {
            failf(format!("test: --dom={mode}: {e}"));
            return 2;
        }
    }
    let rtd = match super::rtd::discover() {
        Ok(p) => p,
        Err(e) => {
            failf(e);
            return 2;
        }
    };
    let rtd_s = super::path_string(&rtd);
    if cov.set && c.workers > 1 {
        failf("test: --coverage cannot be combined with --workers>1");
        return 2;
    }
    if let Err(e) = cov.prepare() {
        failf(format!("test: --coverage: {e}"));
        return 2;
    }
    let stream = !c.deterministic;
    let write_err: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let out_mu: Arc<Mutex<()>> = Arc::new(Mutex::new(()));
    let emit = {
        let out_mu = out_mu.clone();
        move |res: &TestResult| {
            let _g = out_mu.lock().unwrap();
            println_line(&test_line(res));
        }
    };
    let mut opts = c.options(rtd.clone(), cwd.clone());
    if verbose {
        opts.on_event = Some(Arc::new(|raw: &str| println_line(raw)));
    }
    if stream {
        let e = emit.clone();
        opts.on_result = Some(Arc::new(move |r: &TestResult| e(r)));
    }
    let mut rn = Runner::new(opts);
    let mut plain = Vec::new();
    let mut is_suite: HashMap<String, bool> = HashMap::new();
    let mut is_dom: HashMap<String, bool> = HashMap::new();
    let mut file_index: HashMap<String, usize> = HashMap::new();
    let mut host_lib: HashMap<String, DomLookup> = HashMap::new();
    for (i, f) in files.iter().enumerate() {
        file_index.insert(f.clone(), i);
        let raw = std::fs::read(f).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
        if let Some(raw) = raw.filter(|r| vitest.runs(f, r)) {
            is_suite.insert(f.clone(), true);
            let d = match mode.as_str() {
                "always" => true,
                "never" => false,
                _ => tests::needs_dom_for(&raw, &project_env).0,
            };
            is_dom.insert(f.clone(), d);
            if !d {
                continue;
            }
            let env = if in_host_mode { "happy-dom".to_string() } else { tests::dom_environment(&raw, &project_env) };
            if !tests::dom_route(&mode, &env) {
                continue;
            }
            match dom_lib_for(&env) {
                Ok(l) => {
                    host_lib.insert(f.clone(), l);
                }
                Err(e) => {
                    failf(format!("test: --dom={mode}: {e}"));
                    return 2;
                }
            }
            continue;
        }
        plain.push(f.clone());
    }
    let suite = |f: &str| is_suite.get(f).copied().unwrap_or(false);
    let dom = |f: &str| is_dom.get(f).copied().unwrap_or(false);

    let cache = Arc::new(SvelteCache::new_test(&cwd, &cwd, &rtd_s));
    bundle::mocks::ONE_RUN.store(true, Ordering::Relaxed);
    let start = Instant::now();
    let (plain_results, test_err) = rn.test(&plain);
    rn.close();

    let workers = (c.workers.max(1) as usize).min(files.len());
    let (jobs_tx, jobs_rx) = mpsc::channel::<Job>();
    let batch_ms = Arc::new(Mutex::new(0i64));
    let mut builders_used = 0usize;
    let mut builder_handles: Vec<std::thread::JoinHandle<()>> = Vec::new();
    let mut build_t0: Option<Instant> = None;
    let mut batchable: Vec<String> = Vec::new();
    let mut batch_cleanup: Option<String> = None;
    for f in &files {
        if !is_suite.get(f).copied().unwrap_or(false) {
            continue;
        }
        match std::fs::read(f) {
            Ok(raw) if !bundle::entry::has_mocks(&String::from_utf8_lossy(&raw)) => batchable.push(f.clone()),
            _ => {
                let _ = jobs_tx.send(Job { index: file_index[f], bundled: String::new() });
            }
        }
    }
    if set_env("AETOX_NO_BATCH") || batchable.is_empty() {
        for f in &batchable {
            let _ = jobs_tx.send(Job { index: file_index[f], bundled: String::new() });
        }
    } else {
        match tests::entry_files(&cwd, &batchable) {
            Err(_) => {
                for f in &batchable {
                    let _ = jobs_tx.send(Job { index: file_index[f], bundled: String::new() });
                }
            }
            Ok(entries) => {
                let batch_dir = join(&[&cwd, ".aetox-rt", "tmp", "tests-batch", &std::process::id().to_string()]);
                batch_cleanup = Some(batch_dir.clone());
                let chunk = env_num("AETOX_BATCH_CHUNK", 8);
                let nchunks = entries.len().div_ceil(chunk);
                let builders = env_num("AETOX_BUILDERS", workers.min(DEFAULT_BUILDERS_CAP)).min(nchunks);
                builders_used = builders;
                let entries = Arc::new(entries);
                let batchable = Arc::new(batchable);
                let file_index = Arc::new(file_index.clone());
                let next = Arc::new(AtomicUsize::new(0));
                let t0 = Instant::now();
                build_t0 = Some(t0);
                for bi in 0..builders {
                    let jobs_tx = jobs_tx.clone();
                    let cache = cache.clone();
                    let cwd = cwd.clone();
                    let rtd_s = rtd_s.clone();
                    let batch_dir = batch_dir.clone();
                    let entries = entries.clone();
                    let batchable = batchable.clone();
                    let file_index = file_index.clone();
                    let next = next.clone();
                    let handle = std::thread::Builder::new()
                        .name(format!("test-build-{bi}"))
                        .spawn(move || {
                            let mut svc = match bundle::sidecar::Service::open() {
                                Ok(s) => Some(s),
                                Err(e) => {
                                    if verbose {
                                        eprintln!("builder {bi}: esbuild sidecar: {e}");
                                    }
                                    None
                                }
                            };
                            let bdir = join(&[&batch_dir, &bi.to_string()]);
                            loop {
                                let ci = next.fetch_add(1, Ordering::Relaxed);
                                if ci >= nchunks {
                                    break;
                                }
                                let first = ci * chunk;
                                let last = (first + chunk).min(entries.len());
                                let built = bundle::entry::build_entries(
                                    &bundle::Options {
                                        root: cwd.clone(),
                                        store: cwd.clone(),
                                        rtd: rtd_s.clone(),
                                        cache: Some(cache.clone()),
                                        service: svc.clone(),
                                        ..Default::default()
                                    },
                                    &entries[first..last],
                                    &bdir,
                                );
                                match built {
                                    Err(e) => {
                                        if verbose {
                                            eprintln!("batch build: {e}");
                                        }
                                        for i in first..last {
                                            let _ = jobs_tx.send(Job { index: file_index[&batchable[i]], bundled: String::new() });
                                        }
                                    }
                                    Ok(b) => {
                                        for i in first..last {
                                            let _ = jobs_tx.send(Job {
                                                index: file_index[&batchable[i]],
                                                bundled: b.get(&entries[i]).cloned().unwrap_or_default(),
                                            });
                                        }
                                    }
                                }
                                if recycle > 0 {
                                    if let Some(s) = svc.as_ref() {
                                        if s.builds() >= recycle {
                                            s.shutdown();
                                            svc = match bundle::sidecar::Service::open() {
                                                Ok(s) => Some(s),
                                                Err(e) => {
                                                    if verbose {
                                                        eprintln!("builder {bi}: esbuild sidecar: {e}");
                                                    }
                                                    None
                                                }
                                            };
                                        }
                                    }
                                }
                                cache.trim();
                            }
                        })
                        .expect("spawn builder");
                    builder_handles.push(handle);
                }
            }
        }
    }
    drop(jobs_tx);

    let needs_browser = files.iter().any(|f| dom(f) && !host_lib.contains_key(f));
    let mut shared: Option<Arc<browser::Browser>> = None;
    if needs_browser && files.iter().any(|f| dom(f)) {
        match browser::start() {
            Ok(b) => shared = Some(b),
            Err(e) => eprintln!("test: {e}"),
        }
    }
    let results_by_index: Arc<Mutex<Vec<TestResult>>> = Arc::new(Mutex::new(vec![TestResult::default(); files.len()]));
    {
        let mut r = results_by_index.lock().unwrap();
        let mut next = 0;
        for (i, f) in files.iter().enumerate() {
            if !suite(f) {
                r[i] = plain_results.get(next).cloned().unwrap_or_default();
                next += 1;
            }
        }
    }
    let loop_from = Instant::now();
    let suite_heap = if fs.visited("max-heap") { c.heap_mb } else { 0 };
    let jobs_rx = Arc::new(Mutex::new(jobs_rx));
    let suite_hosts = Arc::new(Mutex::new(0usize));
    let suite_peak = Arc::new(Mutex::new(0i64));
    let browser_path = Arc::new(Mutex::new(String::new()));
    let files_a = Arc::new(files.clone());
    let host_lib_a = Arc::new(host_lib.clone());
    let is_dom_a = Arc::new(is_dom.clone());
    let mut handles = Vec::new();
    for _ in 0..workers {
        let jobs_rx = jobs_rx.clone();
        let results = results_by_index.clone();
        let files = files_a.clone();
        let host_lib = host_lib_a.clone();
        let is_dom = is_dom_a.clone();
        let (rtd_s, cwd, mode) = (rtd_s.clone(), cwd.clone(), mode.clone());
        let shared = shared.clone();
        let browser_path = browser_path.clone();
        let suite_hosts = suite_hosts.clone();
        let suite_peak = suite_peak.clone();
        let emit = emit.clone();
        let cache = cache.clone();
        let timeout = c.timeout;
        let grants = grants.clone();
        let vitest = vitest.clone();
        handles.push(std::thread::spawn(move || {
            let mut suites: BTreeMap<String, Suite> = BTreeMap::new();
            let mut page: Option<browser::Runner> = None;
            let run_host = |suites: &mut BTreeMap<String, Suite>, f: &str, need: bool, lib: &DomLookup, bundled: &str| -> Result<Report, String> {
                if !suites.contains_key(&lib.spec) {
                    let s = Suite::new(SuiteOptions {
                        rtd: rtd_s.clone(),
                        root: cwd.clone(),
                        timeout,
                        dom: lib.spec.clone(),
                        dom_root: lib.root.clone(),
                        heap_mb: suite_heap,
                        cache: Some(cache.clone()),
                        ..grants.clone()
                    })?;
                    suites.insert(lib.spec.clone(), s);
                }
                let s = suites.get_mut(&lib.spec).unwrap();
                if !bundled.is_empty() {
                    s.run_bundled_dom(f, bundled, need)
                } else {
                    s.run_file_dom(f, need)
                }
            };
            let run_browser = |page: &mut Option<browser::Runner>, f: &str, bundled: &str| -> Result<Report, String> {
                if page.is_none() {
                    let p = browser::Runner::new(browser::Options {
                        root: cwd.clone(),
                        rtd: rtd_s.clone(),
                        shared: shared.clone(),
                        ..Default::default()
                    })?;
                    let mut bp = browser_path.lock().unwrap();
                    if bp.is_empty() {
                        *bp = p.browser();
                    }
                    *page = Some(p);
                }
                let p = page.as_mut().unwrap();
                let raw = if !bundled.is_empty() { p.run_bundled(f, bundled)? } else { p.run_file(f)? };
                serde_json::from_value::<Report>(raw).map_err(|e| e.to_string())
            };
            loop {
                let job = match jobs_rx.lock().unwrap().recv() {
                    Ok(j) => j,
                    Err(_) => break,
                };
                let f = files[job.index].clone();
                let d = is_dom.get(&f).copied().unwrap_or(false);
                let lib = host_lib.get(&f);
                let mut via = "";
                let rep = match (d, lib) {
                    (true, Some(l)) => {
                        let mut r = run_host(&mut suites, &f, true, l, &job.bundled);
                        via = "host";
                        if mode == "hybrid" && !report_result(&f, &r).ok {
                            r = run_browser(&mut page, &f, &job.bundled);
                            via = "browser";
                        }
                        r
                    }
                    (true, None) => {
                        via = "browser";
                        run_browser(&mut page, &f, &job.bundled)
                    }
                    _ => run_host(&mut suites, &f, false, &DomLookup::default(), &job.bundled),
                };
                let rep = rep.map(|r| vitest.judge(&f, r));
                let mut res = report_result(&f, &rep);
                res.via = via.to_string();
                results.lock().unwrap()[job.index] = res.clone();
                // One that failed is said when vitest has said it too.
                if stream && (res.ok || !confirm) {
                    emit(&res);
                }
            }
            let mut h = suite_hosts.lock().unwrap();
            for s in suites.values_mut() {
                s.close();
                *h += s.hosts();
                let mut p = suite_peak.lock().unwrap();
                *p = (*p).max(s.peak_rss_mb());
            }
            if let Some(p) = page.as_mut() {
                p.close();
            }
        }));
    }
    for h in handles {
        let _ = h.join();
    }
    for h in builder_handles {
        let _ = h.join();
    }
    if let Some(t0) = build_t0 {
        *batch_ms.lock().unwrap() = t0.elapsed().as_millis() as i64;
    }
    if let Some(d) = batch_cleanup.as_deref() {
        let _ = std::fs::remove_dir_all(d);
    }
    if let Some(b) = &shared {
        b.kill();
    }
    let mut results = results_by_index.lock().unwrap().clone();
    if confirm {
        let red: Vec<usize> = (0..files.len()).filter(|i| suite(&files[*i]) && !results[*i].ok).collect();
        if !red.is_empty() {
            let names: Vec<&str> = red.iter().map(|i| files[*i].as_str()).collect();
            match ask_vitest(&cwd, &names) {
                Ok(passed) => {
                    let mut only_here = Vec::new();
                    for i in &red {
                        if passed.contains(&same_name(&files[*i])) {
                            only_here.push(files[*i].as_str());
                            results[*i] = TestResult { file: files[*i].clone(), ok: true, via: "vitest".into(), ..Default::default() };
                        }
                    }
                    if !only_here.is_empty() {
                        eprintln!("test: vitest passes these, and this runtime does not: {}", only_here.join(", "));
                    }
                }
                Err(e) => eprintln!("test: --confirm: {e}; the failures stand as they are"),
            }
        }
        if stream {
            red.iter().for_each(|i| emit(&results[*i]));
        }
    }
    let wall = start.elapsed().as_millis() as i64;
    if set_env("AETOX_TIMING") {
        eprintln!(
            "timing test-batch builders={} build={} ms loop={} ms wall={} ms",
            builders_used,
            *batch_ms.lock().unwrap(),
            loop_from.elapsed().as_millis(),
            wall
        );
        eprintln!("{}", bundle::sidecar::stats_line());
        eprintln!("{}", bundle::entry::stats_line());
    }
    let hosts = rn.hosts() + *suite_hosts.lock().unwrap();
    let peak_host = rn.peak_rss_mb().max(*suite_peak.lock().unwrap());
    let (mut passed, mut failed, mut timeouts, mut killed, mut internal) = (0, 0, 0, 0, 0);
    for res in &results {
        if !stream {
            println_line(&test_line(res));
        }
        if res.ok {
            passed += 1;
        } else if res.reason == "timeout" {
            timeouts += 1;
        } else if !res.reason.is_empty() {
            killed += 1;
        } else if res.code == "internal" {
            internal += 1;
        } else {
            failed += 1;
        }
    }
    if let Some(e) = write_err.lock().unwrap().as_ref() {
        failf(format!("test: {e}"));
        return 2;
    }
    #[derive(serde::Serialize)]
    struct Rep<'a> {
        v: i64,
        ev: &'a str,
        total: usize,
        passed: usize,
        failed: usize,
        timeouts: usize,
        killed: usize,
        hosts: usize,
        peak_rss_mb: i64,
        mechanism: &'a str,
        wall_ms: i64,
        workers: i64,
        internal: usize,
        kills: usize,
        max_rss_mb: i64,
        runner_peak_rss_mb: i64,
        execution: &'a str,
        #[serde(skip_serializing_if = "str::is_empty")]
        browser: &'a str,
        #[serde(skip_serializing_if = "str::is_empty")]
        dom: &'a str,
        runtime: String,
    }
    let bp = browser_path.lock().unwrap().clone();
    let dtag = dom_run_tag(&files, &host_lib);
    println_line(&json_line(&Rep {
        v: PROTOCOL_V,
        ev: "report",
        total: results.len(),
        passed,
        failed,
        timeouts,
        killed,
        hosts,
        peak_rss_mb: peak_host,
        mechanism: if c.max_rss_mb > 0 { "watchdog" } else { "none" },
        wall_ms: wall,
        workers: c.workers,
        internal,
        kills: rn.kills(),
        max_rss_mb: c.max_rss_mb,
        runner_peak_rss_mb: rn.self_peak_rss_mb(),
        execution: if c.workers > 1 { "parallel" } else { "sequential" },
        browser: &bp,
        dom: &dtag,
        runtime: runtime_tag(),
    }));
    if let Err(e) = cov.verify() {
        failf(format!("test: {e}"));
        return 2;
    }
    if let Some(e) = test_err {
        failf(format!("test: {e}"));
        return 2;
    }
    if passed != results.len() {
        return 1;
    }
    let _ = PathBuf::new();
    0
}

#[cfg(test)]
mod line_tests {
    use super::*;

    #[test]
    fn a_red_file_names_every_test_that_failed() {
        let rep = |json: &str| Ok(serde_json::from_str::<Report>(json).unwrap());
        let line = |r: Result<Report, String>| serde_json::from_str::<serde_json::Value>(&test_line(&report_result("a.test.ts", &r))).unwrap();

        let red = line(rep(r#"{"passed":1,"failed":2,"failures":[{"name":"s > one","message":"no"},{"name":"s > \"two\"","message":"nor"}]}"#));
        assert_eq!(red["failed"], serde_json::json!(["s > one", "s > \"two\""]));
        assert_eq!(red["message"], "s > one: no");

        // No test failed by name: a green file, one that did not load, one that did not run.
        for r in [rep(r#"{"passed":2,"failures":null}"#), rep(r#"{"loadError":"gone"}"#), Err("x".into())] {
            assert!(line(r).get("failed").is_none());
        }
    }
}
