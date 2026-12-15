//! `aetox-rt test`: plain test files through the runner, vitest suites
//! through bundles (batched where they can be), DOM files in the host or a
//! browser; one `test` line per file and one `report` line.

use super::browser;
use super::bundle::{self, SvelteCache};
use super::flag::FlagSet;
use super::protocol::Loc;
use super::run::Common;
use super::runner::{self, Runner, TestResult};
use super::testsuite::{self as tests, DomLookup, Report, Suite, SuiteOptions};
use super::{base, failf, join, json_line, println_line, runtime_tag, PROTOCOL_V};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Instant;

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
    #[serde(skip_serializing_if = "str::is_empty")]
    reason: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    message: &'a str,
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
        reason: &res.reason,
        message: &res.internal,
        loc: &res.loc,
        via: &res.via,
        runtime: runtime_tag(),
    })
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
            if !r.load_error.is_empty() {
                res.code = "load".into();
                res.internal = r.load_error.clone();
            } else if r.failed > 0 {
                res.code = "tests".into();
                if let Some(f) = r.failures.first() {
                    res.internal = format!("{}: {}", f.name, f.message);
                }
            } else {
                res.ok = true;
            }
        }
    }
    res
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

fn set_env(name: &str) -> bool {
    std::env::var(name).map(|v| !v.is_empty()).unwrap_or(false)
}

struct Job {
    index: usize,
    bundled: String,
}

pub fn cmd_test(args: &[String]) -> i32 {
    let mut fs = FlagSet::new();
    Common::bind(&mut fs);
    fs.bool("verbose", false);
    fs.string("include", "");
    fs.string("dom", "auto");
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
    // The Go CLI bounded its in-process esbuild heap at 400 MB during a test
    // build; the sidecar port has no limit by default. AETOX_MEMLIMIT_MB opts
    // back in: 400 cut the 8-worker tree peak 4.6 -> 2.9 GB but wall 0.92x ->
    // 1.60x, 1024 gave 4.0 GB and 1.21x (docs/reports/2026-12-16-parity-rebaseline.md).
    bundle::sidecar::set_memlimit_mb(env_num("AETOX_MEMLIMIT_MB", 0));
    let verbose = fs.get_bool("verbose");
    let cov = fs.get_cov("coverage");
    let rest = fs.args().to_vec();
    if rest.is_empty() {
        failf("test: want a <dir> or one or more files");
        return 2;
    }
    let mut files: Vec<String> = Vec::new();
    for a in &rest {
        let st = match std::fs::metadata(a) {
            Ok(s) => s,
            Err(e) => {
                failf(format!("test: {}", super::io_err_op("stat", std::path::Path::new(a), &e)));
                return 2;
            }
        };
        if !st.is_dir() {
            files.push(a.clone());
            continue;
        }
        match runner::discover(a) {
            Ok(f) => files.extend(f),
            Err(e) => {
                failf(format!("test: {e}"));
                return 2;
            }
        }
    }
    let include = fs.get_str("include");
    if !include.is_empty() {
        files.retain(|f| super::pkg::workspace::go_match(&include, &base(f)).unwrap_or(false));
    }
    if files.is_empty() {
        failf(format!("test: no .ts/.mts/.js/.mjs files in {}", rest.join(" ")));
        return 2;
    }
    let cwd = super::getwd();
    let project_env = tests::project_environment(&cwd);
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
        if let Some(raw) = raw.filter(|r| tests::has_vitest_import(r)) {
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

    let start = Instant::now();
    let (plain_results, test_err) = rn.test(&plain);
    rn.close();

    let (jobs_tx, jobs_rx) = mpsc::channel::<Job>();
    let batch_ms = Arc::new(Mutex::new(0i64));
    let producer = {
        let files = files.clone();
        let file_index = file_index.clone();
        let is_suite = is_suite.clone();
        let cwd = cwd.clone();
        let rtd_s = rtd_s.clone();
        let batch_ms = batch_ms.clone();
        std::thread::spawn(move || {
            let send = |i: usize, b: String| {
                let _ = jobs_tx.send(Job { index: i, bundled: b });
            };
            let mut batchable = Vec::new();
            for f in &files {
                if !is_suite.get(f).copied().unwrap_or(false) {
                    continue;
                }
                match std::fs::read(f) {
                    Ok(raw) if !bundle::entry::has_mocks(&String::from_utf8_lossy(&raw)) => batchable.push(f.clone()),
                    _ => send(file_index[f], String::new()),
                }
            }
            if set_env("AETOX_NO_BATCH") || batchable.is_empty() {
                for f in &batchable {
                    send(file_index[f], String::new());
                }
                return;
            }
            let entries = match tests::entry_files(&cwd, &batchable) {
                Ok(e) => e,
                Err(_) => {
                    for f in &batchable {
                        send(file_index[f], String::new());
                    }
                    return;
                }
            };
            let cache = Arc::new(SvelteCache::new_test(&cwd, &cwd, &rtd_s));
            let batch_dir = join(&[&cwd, ".aetox-rt", "tmp", "tests-batch", &std::process::id().to_string()]);
            let chunk = env_num("AETOX_BATCH_CHUNK", 8);
            let t0 = Instant::now();
            let mut first = 0;
            while first < entries.len() {
                let last = (first + chunk).min(entries.len());
                let built = bundle::entry::build_entries(
                    &bundle::Options {
                        root: cwd.clone(),
                        store: cwd.clone(),
                        rtd: rtd_s.clone(),
                        cache: Some(cache.clone()),
                        ..Default::default()
                    },
                    &entries[first..last],
                    &batch_dir,
                );
                match built {
                    Err(e) => {
                        if verbose {
                            eprintln!("batch build: {e}");
                        }
                        for f in &batchable[first..] {
                            send(file_index[f], String::new());
                        }
                        break;
                    }
                    Ok(b) => {
                        for i in first..last {
                            send(file_index[&batchable[i]], b.get(&entries[i]).cloned().unwrap_or_default());
                        }
                    }
                }
                cache.trim();
                first = last;
            }
            *batch_ms.lock().unwrap() = t0.elapsed().as_millis() as i64;
        })
    };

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
    let workers = (c.workers.max(1) as usize).min(files.len());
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
        let timeout = c.timeout;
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
                    })?;
                    suites.insert(lib.spec.clone(), s);
                }
                let s = suites.get_mut(&lib.spec).unwrap();
                if !bundled.is_empty() {
                    s.run_bundled_dom(bundled, need)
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
                let mut res = report_result(&f, &rep);
                res.via = via.to_string();
                results.lock().unwrap()[job.index] = res.clone();
                if stream {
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
    let _ = producer.join();
    if let Some(b) = &shared {
        b.kill();
    }
    let results = results_by_index.lock().unwrap().clone();
    let wall = start.elapsed().as_millis() as i64;
    if set_env("AETOX_TIMING") {
        eprintln!(
            "timing test-batch build={} ms loop={} ms wall={} ms",
            *batch_ms.lock().unwrap(),
            loop_from.elapsed().as_millis(),
            wall
        );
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
