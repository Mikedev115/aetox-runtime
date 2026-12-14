//! The four tools: their schemas, result shapes, and run_tests / run_build /
//! run_node (run_js is the session's).

use super::digest::{self, rel_to, DFailure, Spec};
use super::server::Server;
use crate::cli::protocol::{Job, Limits, Loc};
use crate::cli::testsuite::{self as tests, Report, Suite, SuiteOptions};
use crate::cli::{audit, bundle, join};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

#[derive(Serialize, Clone, Default, Debug)]
pub struct Failure {
    pub code: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loc: Option<Loc>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub api: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub alternative: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
}

#[derive(Serialize)]
pub struct JsResult {
    pub ok: bool,
    pub ms: i64,
    pub runtime: String,
    pub stdout: String,
    pub stderr: String,
    pub failure: Option<Failure>,
}

#[derive(Serialize, Default)]
pub struct ToolResult {
    pub ok: bool,
    pub lane: String,
    pub ms: i64,
    pub rss_peak: i64,
    pub digest: String,
    pub failure: Option<Failure>,
}

pub const RUN_JS: &str = "run_js";
pub const RUN_TESTS: &str = "run_tests";
pub const RUN_BUILD: &str = "run_build";
pub const RUN_NODE: &str = "run_node";
pub const LANE_ISOLATE: &str = "isolate";
const LANE_NODE: &str = "node";

const RUN_JS_DESCRIPTION: &str = "Run a JavaScript or TypeScript file on the Aetox runtime and return its output.

The result is one object: {ok, ms, runtime, stdout, stderr, failure}. A program
that exits non-zero is a completed call with ok:false; failure carries the
runtime's own code (unimplemented:<module>, denied: <kind> <target>,
unsupported-syntax:<what>, module:not-found) and, when the host killed the job,
code \"killed\" with a reason (timeout | rss | heap).

Nothing is granted unless allow_fs / allow_net / allow_env name it. The job
cannot read process.env names that allow_env does not list.";

const RUN_TESTS_DESCRIPTION: &str = "Run a directory of test files on the Aetox runtime and return one object: {ok, lane, ms, rss_peak, digest, failure}.

dir is resolved against the session's project root. Every .ts/.mts/.js/.mjs file under it runs on one host (lane \"isolate\"), each in its own isolate: a file that imports 'vitest' reports its tests, and a plain module that runs without throwing counts as one pass. include keeps only the files whose basename matches a glob, e.g. \"*.test.ts\".

digest is what to read: \"<passed> passed, <failed> failed\" on the first line, the first failure in full with five source lines around it, then one line per remaining failure. ok is false when anything failed; a call the session's grants refuse answers ok:false with a failure whose code starts \"denied: fs \" and names the directories allowed.

fs comes from the session's --allow-fs only: allow_fs may narrow that ceiling for this call, and nothing in the call widens it.";

const RUN_BUILD_DESCRIPTION: &str = "Build a web project on the Aetox runtime and return one object: {ok, lane, ms, rss_peak, digest, failure}.

dir is the project root, resolved against the session's: it holds the *.html entry points, and every module those pages name is bundled (TypeScript, .svelte, CSS and asset imports included). out is the output directory, relative to the project (default \"dist\"); minify squeezes the bundles. The build runs in-process — lane \"isolate\".

digest names how many pages were built and where they went, and when the build failed it carries the compiler's own error with five source lines around it. A build that could not run is ok:false with failure.code \"build\" or \"denied: fs ...\".

fs comes from the session's --allow-fs only; nothing in a call widens it.";

const RUN_NODE_DESCRIPTION: &str = "Run a file on the system Node and return one object: {ok, lane, ms, rss_peak, digest, failure}.

entry is resolved against cwd (default: the session's project root) and started as \"node <entry> <args...>\"; lane is \"node\". It is the escape hatch for what the runtime does not implement, so it has no grants of its own — node runs with the machine's own permissions, not the session's.

A run past timeout_ms (default 30000) is killed and answers code \"killed\" with reason \"timeout\"; one past max_rss_mb (default 256) is killed with reason \"rss\". digest holds the exit line, the program's own output and, on failure, the error with five source lines around it.";

fn str_list(desc: &str) -> Value {
    json!({"type": "array", "items": {"type": "string"}, "default": [], "description": desc})
}

fn run_js_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "entry": {"type": "string", "description": "The file to run, relative to the project root."},
            "args": str_list("process.argv.slice(2), exactly as node."),
            "timeout_ms": {"type": "number", "default": 30000, "description": "Per-job wall limit in milliseconds; the host kills the job, not the process."},
            "max_heap_mb": {"type": "number", "default": 64, "description": "Per-isolate V8 heap cap in MB."},
            "allow_fs": str_list("Directories the job may read and write."),
            "allow_net": str_list("host[:port] the job may reach."),
            "allow_env": str_list("Environment names the job may read."),
            "cwd": {"type": "string", "description": "Project root for this call; defaults to the server's own working directory."},
        },
        "required": ["entry"],
        "additionalProperties": false,
    })
}

fn run_tests_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "dir": {"type": "string", "description": "The test directory, resolved against the session's project root."},
            "include": {"type": "string", "description": "Only run files whose basename matches this glob, e.g. '*.test.ts'."},
            "timeout_ms": {"type": "number", "default": 120000, "description": "Wall limit for one test file in milliseconds."},
            "allow_fs": str_list("Directories this call may read, narrowing the session's --allow-fs."),
            "allow_net": str_list("host[:port] this call may reach, narrowing the session's --allow-net."),
            "allow_env": str_list("Environment names this call may read, narrowing the session's --allow-env."),
        },
        "required": ["dir"],
        "additionalProperties": false,
    })
}

fn run_build_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "dir": {"type": "string", "description": "The project root holding the entry *.html files, resolved against the session's."},
            "out": {"type": "string", "default": "dist", "description": "Output directory, relative to the project."},
            "minify": {"type": "boolean", "default": false, "description": "Minify the output."},
        },
        "required": ["dir"],
        "additionalProperties": false,
    })
}

fn run_node_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "entry": {"type": "string", "description": "The file to run, resolved against cwd."},
            "args": str_list("process.argv.slice(2), exactly as node."),
            "timeout_ms": {"type": "number", "default": 30000, "description": "Wall limit in milliseconds; past it the process is killed."},
            "max_rss_mb": {"type": "number", "default": 256, "description": "Resident-set limit in MB; past it the process is killed with reason rss."},
            "cwd": {"type": "string", "description": "Working directory for this call; defaults to the session's project root."},
        },
        "required": ["entry"],
        "additionalProperties": false,
    })
}

pub fn tools_list() -> Vec<Value> {
    [
        (RUN_JS, RUN_JS_DESCRIPTION, run_js_schema()),
        (RUN_TESTS, RUN_TESTS_DESCRIPTION, run_tests_schema()),
        (RUN_BUILD, RUN_BUILD_DESCRIPTION, run_build_schema()),
        (RUN_NODE, RUN_NODE_DESCRIPTION, run_node_schema()),
    ]
    .into_iter()
    .map(|(n, d, s)| json!({"name": n, "description": d, "inputSchema": s}))
    .collect()
}

pub fn known_tool(name: &str) -> bool {
    matches!(name, RUN_JS | RUN_TESTS | RUN_BUILD | RUN_NODE)
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct RunTestsArgs {
    #[serde(default)]
    dir: String,
    #[serde(default)]
    include: String,
    #[serde(default)]
    timeout_ms: i64,
    #[serde(default, deserialize_with = "bundle::null_default")]
    allow_fs: Vec<String>,
    #[serde(default, deserialize_with = "bundle::null_default")]
    #[allow(dead_code)]
    allow_net: Vec<String>,
    #[serde(default, deserialize_with = "bundle::null_default")]
    #[allow(dead_code)]
    allow_env: Vec<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct RunBuildArgs {
    #[serde(default)]
    dir: String,
    #[serde(default)]
    out: String,
    #[serde(default)]
    minify: bool,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct RunNodeArgs {
    #[serde(default)]
    entry: String,
    #[serde(default, deserialize_with = "bundle::null_default")]
    args: Vec<String>,
    #[serde(default)]
    timeout_ms: i64,
    #[serde(default)]
    max_rss_mb: i64,
    #[serde(default)]
    cwd: String,
}

pub fn resolve_path(base: &str, p: &str) -> String {
    if p.is_empty() || bundle::is_abs(p) {
        return crate::cli::clean(p);
    }
    crate::cli::clean(&join(&[base, p]))
}

fn narrow(call: &[String], ceiling: &[String]) -> Vec<String> {
    if call.is_empty() {
        return ceiling.to_vec();
    }
    call.iter().filter(|c| under_dir(c, ceiling)).cloned().collect()
}

fn under_dir(target: &str, dirs: &[String]) -> bool {
    for d in dirs {
        if d == "*" {
            return true;
        }
        if d.is_empty() {
            continue;
        }
        let (mut t, mut dd) = (crate::cli::clean(target), crate::cli::clean(d));
        if cfg!(windows) {
            t = t.to_lowercase();
            dd = dd.to_lowercase();
        }
        if t == dd {
            return true;
        }
        if let Ok(r) = crate::cli::rel(&dd, &t) {
            let sep = if cfg!(windows) { "..\\" } else { "../" };
            if r != "." && r != ".." && !r.starts_with(sep) {
                return true;
            }
        }
    }
    false
}

fn dir_exists(p: &str) -> bool {
    std::fs::metadata(p).map(|m| m.is_dir()).unwrap_or(false)
}

fn file_exists(p: &str) -> bool {
    std::fs::metadata(p).map(|m| !m.is_dir()).unwrap_or(false)
}

impl Server {
    fn project_root(&self) -> String {
        if !self.opts.cwd.is_empty() {
            return self.opts.cwd.clone();
        }
        let wd = crate::cli::getwd();
        if wd.is_empty() {
            ".".into()
        } else {
            wd
        }
    }

    fn grants_fail(&self, target: &str, call: &[String]) -> Option<Failure> {
        let effective = narrow(call, &self.opts.allow_fs);
        if under_dir(target, &effective) {
            return None;
        }
        let mut allowed = effective.join(", ");
        if allowed.is_empty() {
            allowed = "none".into();
        }
        Some(Failure {
            code: format!("denied: fs {target} (allowed: {allowed})"),
            message: format!("the session grants fs to {allowed}, and this call asked for {target}"),
            ..Default::default()
        })
    }

    fn refused(&self, mut res: ToolResult, start: Instant, dir: &str, fail: Failure) -> ToolResult {
        res.ok = false;
        res.ms = start.elapsed().as_millis() as i64;
        res.digest = digest::build(Spec {
            summary: "0 passed, 0 failed".into(),
            failures: vec![DFailure { name: "call".into(), message: fail.message.clone(), loc: fail.loc.clone() }],
            base: dir.to_string(),
            ..Default::default()
        });
        res.failure = Some(fail);
        res
    }

    fn rtd_path(&self) -> String {
        if !self.opts.rtd_path.is_empty() {
            return self.opts.rtd_path.clone();
        }
        crate::cli::rtd::discover().map(|p| crate::cli::path_string(&p)).unwrap_or_default()
    }

    pub fn run_tests(&mut self, mut a: RunTestsArgs) -> ToolResult {
        let start = Instant::now();
        if a.timeout_ms <= 0 {
            a.timeout_ms = 120000;
        }
        let root = self.project_root();
        let dir = resolve_path(&root, &a.dir);
        let res = ToolResult { lane: LANE_ISOLATE.into(), ..Default::default() };
        if let Some(f) = self.grants_fail(&dir, &a.allow_fs) {
            return self.refused(res, start, &dir, f);
        }
        let mut files = match crate::cli::runner::discover(&dir) {
            Ok(f) => f,
            Err(e) => return self.refused(res, start, &dir, Failure { code: "invalid-arguments".into(), message: e, ..Default::default() }),
        };
        if !a.include.is_empty() {
            files.retain(|f| crate::cli::pkg::workspace::go_match(&a.include, &crate::cli::base(f)).unwrap_or(false));
        }
        if files.is_empty() {
            let msg = format!("no .ts/.mts/.js/.mjs files in {}", rel_to(&root, &dir));
            return self.refused(res, start, &dir, Failure { code: "no-tests".into(), message: msg, ..Default::default() });
        }
        let rtd = self.rtd_path();
        let old = std::env::var_os("AETOX_STATEFUL");
        std::env::set_var("AETOX_STATEFUL", "0");
        let restore = || match &old {
            Some(v) => std::env::set_var("AETOX_STATEFUL", v),
            None => std::env::remove_var("AETOX_STATEFUL"),
        };
        let mut suite = match Suite::new(SuiteOptions {
            rtd,
            root: dir.clone(),
            timeout: Duration::from_millis(a.timeout_ms as u64),
            ..Default::default()
        }) {
            Ok(s) => s,
            Err(e) => {
                restore();
                return self.refused(res, start, &dir, Failure { code: "invalid-arguments".into(), message: e, ..Default::default() });
            }
        };
        let outcomes: Vec<(String, Result<Report, String>)> = files.iter().map(|f| (f.clone(), suite.run_file_dom(f, false))).collect();
        suite.close();
        restore();
        let hosts = suite.hosts();
        let mut res = res;
        res.rss_peak = suite.peak_rss_mb();
        let (mut passed, mut failed) = (0i64, 0i64);
        let mut fails: Vec<DFailure> = Vec::new();
        for (file, o) in &outcomes {
            let name = rel_to(&root, file);
            match o {
                Err(e) => {
                    failed += 1;
                    fails.push(DFailure { name, message: e.clone(), loc: digest::loc_in(e, &dir) });
                }
                Ok(r) if !r.load_error.is_empty() => {
                    failed += 1;
                    fails.push(DFailure { name, message: r.load_error.clone(), loc: digest::loc_in(&r.load_error, &dir) });
                }
                Ok(r) if r.failed > 0 => {
                    failed += r.failed;
                    for tf in &r.failures {
                        fails.push(DFailure { name: format!("{name}: {}", tf.name), message: tf.message.clone(), loc: failure_loc(&dir, tf) });
                    }
                }
                Ok(r) if r.passed > 0 => passed += r.passed,
                Ok(_) => passed += 1,
            }
        }
        res.ok = failed == 0;
        res.ms = start.elapsed().as_millis() as i64;
        if !res.ok {
            res.failure = Some(Failure {
                code: "tests-failed".into(),
                message: format!("{failed} failed in {}", rel_to(&root, &dir)),
                loc: fails.iter().find_map(|f| f.loc.clone()),
                ..Default::default()
            });
        }
        let hc = if hosts == 1 { "1 host".to_string() } else { format!("{hosts} hosts") };
        res.digest = digest::build(Spec {
            summary: format!("{passed} passed, {failed} failed ({hc}, {} ms)", res.ms),
            failures: fails,
            base: dir,
            ..Default::default()
        });
        res
    }

    pub fn run_build(&mut self, a: RunBuildArgs) -> ToolResult {
        let start = Instant::now();
        let root = self.project_root();
        let dir = resolve_path(&root, &a.dir);
        let out = if a.out.trim().is_empty() { "dist".to_string() } else { a.out.clone() };
        let mut res = ToolResult { lane: LANE_ISOLATE.into(), ..Default::default() };
        if let Some(f) = self.grants_fail(&dir, &[]) {
            return self.refused(res, start, &dir, f);
        }
        if !dir_exists(&dir) {
            let msg = format!("{} is not a directory", rel_to(&root, &dir));
            return self.refused(res, start, &dir, Failure { code: "invalid-arguments".into(), message: msg, ..Default::default() });
        }
        let mut out_abs = if bundle::is_abs(&out) { out.clone() } else { join(&[&dir, &out]) };
        if !bundle::is_abs(&out_abs) {
            out_abs = crate::cli::abs_string(&out_abs);
        }
        let rtd = self.rtd_path();
        let store = if dir_exists(&join(&[&root, ".aetox-rt", "store", "node_modules"])) { root.clone() } else { String::new() };
        let built = bundle::build(&bundle::Options {
            root: dir.clone(),
            out_dir: out,
            minify: a.minify,
            rtd,
            store,
            ..Default::default()
        });
        res.ms = start.elapsed().as_millis() as i64;
        res.rss_peak = crate::cli::rtd::self_peak_rss_mb();
        let built = match built {
            Err(msg) => {
                res.ok = false;
                res.failure = Some(Failure { code: "build".into(), message: msg.clone(), loc: digest::loc_in(&msg, &dir), ..Default::default() });
                res.digest = digest::build(Spec {
                    summary: "0 pages built, 1 failed".into(),
                    failures: vec![DFailure { name: rel_to(&root, &dir), message: msg.clone(), loc: digest::loc_in(&msg, &dir) }],
                    base: dir,
                    ..Default::default()
                });
                return res;
            }
            Ok(b) => b,
        };
        let pages: Vec<&String> = built.files.iter().filter(|f| crate::cli::ext(f).eq_ignore_ascii_case(".html")).collect();
        let mut lines = vec![format!("out {out_abs} — {} files in {} ms", built.files.len(), built.ms)];
        for (i, p) in pages.iter().enumerate() {
            if i == 20 {
                lines.push("…".into());
                break;
            }
            lines.push((*p).clone());
        }
        res.ok = true;
        res.digest = digest::build(Spec {
            summary: format!("{} pages built, 0 failed", pages.len()),
            output: lines,
            base: dir,
            ..Default::default()
        });
        res
    }

    pub fn run_node(&mut self, mut a: RunNodeArgs) -> ToolResult {
        let start = Instant::now();
        if a.timeout_ms <= 0 {
            a.timeout_ms = 30000;
        }
        if a.max_rss_mb <= 0 {
            a.max_rss_mb = 256;
        }
        let root = self.project_root();
        let cwd = if a.cwd.is_empty() { root.clone() } else { resolve_path(&root, &a.cwd) };
        let entry = resolve_path(&cwd, &a.entry);
        let mut res = ToolResult { lane: LANE_NODE.into(), ..Default::default() };
        if a.entry.is_empty() {
            return self.refused(res, start, &cwd, Failure { code: "invalid-arguments".into(), message: "entry is required".into(), ..Default::default() });
        }
        if !file_exists(&entry) {
            return self.refused(res, start, &cwd, Failure { code: "not-found".into(), message: format!("no file at {entry}"), ..Default::default() });
        }
        let Some(node) = crate::cli::replay::look_path("node") else {
            return self.refused(
                res,
                start,
                &cwd,
                Failure { code: "no-node".into(), message: "node is not on PATH; the runtime's own tools do not need it, this one does".into(), ..Default::default() },
            );
        };
        self.audit_node(&a, &entry, &cwd);
        let mut cmd = Command::new(node);
        cmd.arg(&entry).args(&a.args).current_dir(&cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0000_0200);
        }
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => return self.refused(res, start, &cwd, Failure { code: "spawn".into(), message: crate::cli::os_err(&e), ..Default::default() }),
        };
        let pid = child.id();
        let pipe = |r: Option<Box<dyn Read + Send>>| {
            std::thread::spawn(move || {
                let mut s = Vec::new();
                if let Some(mut r) = r {
                    let _ = r.read_to_end(&mut s);
                }
                String::from_utf8_lossy(&s).into_owned()
            })
        };
        let out_t = pipe(child.stdout.take().map(|r| Box::new(r) as Box<dyn Read + Send>));
        let err_t = pipe(child.stderr.take().map(|r| Box::new(r) as Box<dyn Read + Send>));
        let stop = Arc::new(AtomicBool::new(false));
        let over = Arc::new(AtomicBool::new(false));
        let max_rss = a.max_rss_mb;
        let sampler = {
            let (stop, over) = (stop.clone(), over.clone());
            std::thread::spawn(move || {
                let mut peak = 0i64;
                while !stop.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(15));
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let Some((cur, seen)) = rss_sample_mb(pid) else { continue };
                    peak = peak.max(seen).max(cur);
                    if peak > max_rss {
                        over.store(true, Ordering::SeqCst);
                        crate::cli::rtd::kill_pid(pid);
                        break;
                    }
                }
                peak
            })
        };
        let (wtx, wrx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = wtx.send(child.wait());
        });
        let mut timed_out = false;
        let status = match wrx.recv_timeout(Duration::from_millis(a.timeout_ms as u64)) {
            Ok(s) => s.ok(),
            Err(_) => {
                timed_out = true;
                crate::cli::rtd::kill_pid(pid);
                wrx.recv_timeout(Duration::from_secs(2)).ok().and_then(|s| s.ok())
            }
        };
        stop.store(true, Ordering::SeqCst);
        res.rss_peak = sampler.join().unwrap_or(0);
        let stdout = out_t.join().unwrap_or_default();
        let stderr = err_t.join().unwrap_or_default();
        let exited_ok = status.map(|s| s.success()).unwrap_or(false);
        let code = status.and_then(|s| s.code()).unwrap_or(-1);
        let rss_killed = over.load(Ordering::SeqCst);
        res.ok = exited_ok && !timed_out && !rss_killed;
        res.ms = start.elapsed().as_millis() as i64;
        let mut output = digest::split_lines(&stdout);
        let err_lines = digest::split_lines(&stderr);
        if !err_lines.is_empty() {
            output.push("--- stderr".into());
            output.extend(err_lines);
        }
        let summary = if timed_out {
            res.failure = Some(Failure { code: "killed".into(), message: "killed: timeout".into(), reason: "timeout".into(), ..Default::default() });
            format!("0 passed, 1 failed (killed: timeout after {} ms)", a.timeout_ms)
        } else if rss_killed {
            res.failure = Some(Failure { code: "killed".into(), message: "killed: rss".into(), reason: "rss".into(), ..Default::default() });
            format!("0 passed, 1 failed (killed: rss above {} MB)", a.max_rss_mb)
        } else if !exited_ok {
            res.failure = Some(Failure { code: "exit".into(), message: format!("node exited with code {code}"), ..Default::default() });
            format!("0 passed, 1 failed (node exit {code})")
        } else {
            "1 passed, 0 failed (node exit 0)".to_string()
        };
        let mut fails = Vec::new();
        if let Some(f) = &res.failure {
            let where_ = format!("{stderr}\n{stdout}");
            fails.push(DFailure { name: rel_to(&root, &entry), message: f.message.clone(), loc: digest::loc_in(&where_, &cwd) });
        }
        res.digest = digest::build(Spec { summary, output, failures: fails, base: cwd });
        res
    }

    fn audit_node(&mut self, a: &RunNodeArgs, entry: &str, cwd: &str) {
        if self.sess.audit.is_empty() {
            return;
        }
        self.sess.next_id += 1;
        let spec = Job {
            entry: entry.into(),
            cwd: cwd.into(),
            argv: a.args.clone(),
            limits: Limits { timeout_ms: a.timeout_ms, heap_mb: 0 },
            ..Default::default()
        };
        if let Err(e) = audit::write_job_lane(&self.sess.audit, self.sess.next_id, &spec, audit::LANE_NODE, a.max_rss_mb) {
            self.sess.logf(format!("aetox-rt: audit record {}: {}", self.sess.audit, e));
        }
    }
}

fn failure_loc(dir: &str, f: &tests::Failure) -> Option<Loc> {
    if f.line <= 0 || f.file.is_empty() {
        return None;
    }
    if bundle::is_abs(&f.file) {
        return file_exists(&f.file).then(|| Loc { file: f.file.clone(), line: f.line, col: 0 });
    }
    if file_exists(&join(&[dir, &f.file])) {
        return Some(Loc { file: f.file.clone(), line: f.line, col: 0 });
    }
    if file_exists(&f.file) {
        return Some(Loc { file: crate::cli::abs_string(&f.file), line: f.line, col: 0 });
    }
    None
}

/// (current, peak) resident set of a process in MB.
fn rss_sample_mb(pid: u32) -> Option<(i64, i64)> {
    #[cfg(target_os = "linux")]
    {
        let s = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        let (mut cur, mut peak) = (None, None);
        let kb = |l: &str| l.split_whitespace().nth(1).and_then(|v| v.parse::<i64>().ok()).map(|k| k / 1024);
        for l in s.lines() {
            if l.starts_with("VmHWM:") {
                peak = kb(l);
            } else if l.starts_with("VmRSS:") {
                cur = kb(l);
            }
        }
        if cur.is_none() && peak.is_none() {
            return None;
        }
        Some((cur.unwrap_or(0), peak.unwrap_or(0)))
    }
    #[cfg(windows)]
    {
        let (ws, peak) = crate::cli::rtd::win::working_set(pid)?;
        Some(((ws >> 20) as i64, (peak >> 20) as i64))
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = pid;
        None
    }
}
