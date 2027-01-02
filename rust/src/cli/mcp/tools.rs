//! The four tools: their schemas, result shapes, and run_tests / run_build /
//! run_node (run_js is the session's).

use super::digest::{self, rel_to, DFailure, Spec};
use super::grants;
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
    /// Who has to act on it: see `protocol::failure_kind`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kind: String,
    /// What the runtime refused or lacked while the program ran.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub runtime_limits: Vec<String>,
}

impl Failure {
    pub fn judged(mut self) -> Failure {
        if self.kind.is_empty() {
            self.kind = match self.code.as_str() {
                // The call itself, or the machine, and not a program.
                "invalid-arguments" | "not-found" | "no-tests" | "no-node" | "spawn" | "start" => "call",
                code => crate::cli::protocol::failure_kind(code, &self.message),
            }
            .into();
        }
        self
    }
}

#[derive(Serialize)]
pub struct JsResult {
    pub ok: bool,
    pub ms: i64,
    pub runtime: String,
    pub stdout: String,
    pub stderr: String,
    pub failure: Option<Failure>,
    /// `node` when the answer is that of the system's Node, and then why.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub lane: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<Failure>,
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
pub const RUN_PYTHON: &str = "run_python";
pub const LANE_ISOLATE: &str = "isolate";
const LANE_NODE: &str = "node";
/// Environment names a test run always has a value for: what a test reads to
/// know where it is, none of them a secret.
const TEST_ENV: &[&str] = &["NODE_ENV", "CI", "TZ", "LANG", "TMPDIR", "TEMP", "TMP"];

const RUN_JS_DESCRIPTION: &str = "Run a JavaScript or TypeScript file on the Aetox runtime and return its output.

The result is one object: {ok, ms, runtime, stdout, stderr, failure}. A program
that exits non-zero is a completed call with ok:false; failure carries the
runtime's own code (unimplemented:<module>, denied: <kind> <target>,
unsupported-syntax:<what>, module:not-found) and, when the host killed the job,
code \"killed\" with a reason (timeout | rss | heap).

failure.kind says who has to act: \"code\" the program is wrong; \"runtime\" this
runtime cannot do it and the program may be right, so do not edit it for that;
\"unsure\" the program failed after the runtime refused it something, named in
runtime_limits; \"grant\" a permission is missing; \"package\" one is not installed;
\"limit\" it was stopped at its time or memory.

What this runtime cannot do runs again on the system's Node by itself, in an OS
sandbox with the same grants: the answer then has lane \"node\", and fallback holds
the first failure. A program that had changed something before is not run twice.

Every call runs the file again from what is on disk now. Packages stay loaded
between calls until one of their files changes.

The job runs with what the session was started with (--allow-fs, --allow-net,
--allow-env). allow_fs / allow_net / allow_env narrow that for this call; a call
that asks for more is refused with code \"denied: ...\". Reading a process.env
name that is not granted throws.

A stream longer than max_output_bytes keeps its start and its end, with one line
between them saying how much was left out.";

const RUN_TESTS_DESCRIPTION: &str = "Run a directory of test files on the Aetox runtime and return one object: {ok, lane, ms, rss_peak, digest, failure}.

dir is resolved against the session's project root. Every .ts/.mts/.js/.mjs file under it runs on one host (lane \"isolate\"), each in its own isolate: a file that imports 'vitest', or is a test of a vitest project, reports its tests and fails when it has none; a plain module that runs without throwing counts as one pass. include keeps only the files whose basename matches a glob, e.g. \"*.test.ts\".

digest is what to read: \"<passed> passed, <failed> failed\" on the first line, the first failure in full with five source lines around it, then one line per remaining failure. ok is false when anything failed; a call the session's grants refuse answers ok:false with a failure whose code starts \"denied: fs \" and names the directories allowed.

fs comes from the session's --allow-fs only: allow_fs may narrow that ceiling for this call, and nothing in the call widens it.";

const RUN_BUILD_DESCRIPTION: &str = "Build a web project on the Aetox runtime and return one object: {ok, lane, ms, rss_peak, digest, failure}.

dir is the project root, resolved against the session's: it holds the *.html entry points, and every module those pages name is bundled (TypeScript, .svelte, CSS and asset imports included). out is the output directory, relative to the project (default \"dist\"); minify squeezes the bundles. The build runs in-process — lane \"isolate\".

digest names how many pages were built and where they went, and when the build failed it carries the compiler's own error with five source lines around it. A build that could not run is ok:false with failure.code \"build\" or \"denied: fs ...\".

fs comes from the session's --allow-fs only; nothing in a call widens it.";

const RUN_NODE_DESCRIPTION: &str = "Run a file on the system Node and return one object: {ok, lane, ms, rss_peak, digest, failure}.

entry is resolved against cwd (default: the session's project root) and started as \"node <entry> <args...>\"; lane is \"node\". It is the escape hatch for what the runtime does not implement, so it has no grants of its own — node runs with the machine's own permissions, not the session's.

A run past timeout_ms (default 30000) is killed and answers code \"killed\" with reason \"timeout\"; one past max_rss_mb (default 256) is killed with reason \"rss\". digest holds the exit line, the program's own output and, on failure, the error with five source lines around it.";

const RUN_NODE_SANDBOXED: &str = "Run a file on the system Node in a sandbox of the operating system and return one object: {ok, lane, ms, rss_peak, digest, failure}.

entry is resolved against cwd (default: the session's project root) and started as \"node <entry> <args...>\"; lane is \"node\". It reads and writes the folders of the session's --allow-fs and nothing else, has no network unless the session has --allow-net=*, and sees the environment names of --allow-env. On Windows child_process works with stdio 'inherit', 'ignore' or a file, not with pipes.

A run past timeout_ms (default 30000) is killed and answers code \"killed\" with reason \"timeout\"; one past max_rss_mb (default 256) is killed with reason \"rss\". digest holds the exit line, the program's own output and, on failure, the error with five source lines around it.";

const RUN_PYTHON_DESCRIPTION: &str = "Run Python code in a sandbox and return its output.

Give code, or file (relative to the project root). The result is one object:
{ok, ms, runtime, stdout, stderr, failure}. failure has the exception as Python
words it and the line it came from; a job past its limit is code \"killed\" with
reason \"timeout\".

Every call is a fresh CPython process: no variable, file or module of an earlier
call is there. Packages installed in the machine's own Python can be imported
without asking, and what one call imported is ready before the next.

There is no network and no file access, except in the folders of allow_fs, which
have to be within the session's --allow-fs. On Windows the first call with a
large folder takes seconds, because access is written on every file below it;
name the smallest folder that will do. Memory past max_memory_mb is a MemoryError.";

fn run_python_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "code": {"type": "string", "description": "The program."},
            "file": {"type": "string", "description": "Instead of code: a .py file, relative to the project root."},
            "args": str_list("sys.argv[1:]."),
            "packages": str_list("Installed packages the code needs but does not import by name, e.g. a plugin."),
            "timeout_ms": {"type": "number", "default": 30000, "description": "Wall limit in milliseconds; past it the job is killed."},
            "max_memory_mb": {"type": "number", "default": 1024, "description": "Memory the job may commit. numpy alone commits about 150."},
            "allow_fs": str_list("Folders this call may read and write, within the session's --allow-fs. The first is the working directory."),
        },
        "additionalProperties": false,
    })
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct RunPythonArgs {
    #[serde(default)]
    code: String,
    #[serde(default)]
    file: String,
    #[serde(default, deserialize_with = "bundle::null_default")]
    args: Vec<String>,
    #[serde(default, deserialize_with = "bundle::null_default")]
    packages: Vec<String>,
    #[serde(default)]
    timeout_ms: i64,
    #[serde(default)]
    max_memory_mb: i64,
    #[serde(default, deserialize_with = "bundle::null_default")]
    allow_fs: Vec<String>,
}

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
            "max_rss_mb": {"type": "number", "default": 256, "description": "Memory limit for the whole job in MB, Buffers included; past it the job is killed with reason rss. Rises with max_heap_mb when only that is given."},
            "max_output_bytes": {"type": "number", "default": 32768, "description": "Bytes of stdout, and of stderr, to return."},
            "allow_fs": str_list("Directories this call may read and write, narrowing the session's --allow-fs."),
            "allow_net": str_list("host[:port] this call may reach, narrowing the session's --allow-net."),
            "allow_env": str_list("Environment names this call may read, narrowing the session's --allow-env."),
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
            "dir": {"type": "string", "description": "The test directory, resolved against the session's project root. Runs what the project's vitest config takes, or *.test.* and *.spec.* files; a folder with neither, which is no project, is run whole."},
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

pub fn tools_list(sandbox: bool) -> Vec<Value> {
    let run_node = if sandbox { RUN_NODE_SANDBOXED } else { RUN_NODE_DESCRIPTION };
    [
        (RUN_JS, RUN_JS_DESCRIPTION, run_js_schema()),
        (RUN_TESTS, RUN_TESTS_DESCRIPTION, run_tests_schema()),
        (RUN_BUILD, RUN_BUILD_DESCRIPTION, run_build_schema()),
        (RUN_NODE, run_node, run_node_schema()),
        (RUN_PYTHON, RUN_PYTHON_DESCRIPTION, run_python_schema()),
    ]
    .into_iter()
    .map(|(n, d, s)| json!({"name": n, "description": d, "inputSchema": s}))
    .collect()
}

pub fn known_tool(name: &str) -> bool {
    matches!(name, RUN_JS | RUN_TESTS | RUN_BUILD | RUN_NODE | RUN_PYTHON)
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
    allow_net: Vec<String>,
    #[serde(default, deserialize_with = "bundle::null_default")]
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
        let root = self.project_root();
        let effective = match grants::narrow_fs(call, &self.opts.allow_fs, &root) {
            Ok(g) => g,
            Err(f) => return Some(*f),
        };
        if grants::covers_fs(&grants::real(&root, target), &effective) {
            return None;
        }
        Some(*grants::refusal("fs", target, &effective))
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
        let names = grants::narrow_net(&a.allow_net, &self.opts.allow_net)
            .and_then(|net| Ok((net, grants::narrow_env(&a.allow_env, &self.opts.allow_env)?)));
        let (allow_net, mut env_names) = match names {
            Ok(n) => n,
            Err(f) => return self.refused(res, start, &dir, *f),
        };
        // Under vitest a name that is not set reads as undefined, and a test is
        // written against that. So every name may be asked for, and only these
        // have a value.
        env_names.extend(TEST_ENV.iter().map(|s| s.to_string()));
        let vitest = tests::Vitest::around(&dir, &root, |d| self.grants_fail(d, &a.allow_fs).is_none());
        let files = if !bundle::is_dir(&dir) {
            let hit = |f: &String| a.include.is_empty() || crate::cli::pkg::workspace::go_match(&a.include, &crate::cli::base(f)).unwrap_or(false);
            match crate::cli::runner::discover(&dir) {
                Ok(f) if !f.iter().all(hit) => Err(("no-tests", format!("{} does not match {}", rel_to(&root, &dir), a.include))),
                r => r.map_err(|e| ("invalid-arguments", e)),
            }
        } else {
            vitest.files_in(&dir, &root, &a.include).map_err(|e| ("no-tests", e.replace(&dir, &rel_to(&root, &dir))))
        };
        let files = match files {
            Ok(f) => f,
            Err((code, message)) => return self.refused(res, start, &dir, Failure { code: code.into(), message, ..Default::default() }),
        };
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
            globals: vitest.globals(),
            allow_net,
            env_names: Some(env_names),
            cancel: Some(self.control.flag()),
            ..Default::default()
        }) {
            Ok(s) => s,
            Err(e) => {
                restore();
                return self.refused(res, start, &dir, Failure { code: "invalid-arguments".into(), message: e, ..Default::default() });
            }
        };
        let outcomes: Vec<(String, Result<Report, String>)> = files
            .iter()
            .take_while(|_| !self.control.is_cancelled())
            .map(|f| {
                let src = std::fs::read(f).unwrap_or_default();
                let ours = vitest.runs(f, &String::from_utf8_lossy(&src));
                let rep = suite.run_file_dom(f, false);
                let rep = rep.map(|r| if ours { vitest.judge(f, r) } else { r });
                (f.clone(), rep)
            })
            .collect();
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
                    passed += r.passed;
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
        let mut output = Vec::new();
        if !res.ok {
            // One test that the code broke is enough for the code to be looked at.
            let kinds: Vec<&str> = fails.iter().map(|f| crate::cli::test::message_kind("", &f.message)).collect();
            let limits = kinds.iter().filter(|k| **k == "runtime").count();
            if limits > 0 {
                output.push(format!(
                    "{limits} of these are limits of this runtime and not mistakes in the code: `aetox-rt test --confirm` asks the project's own vitest about the files"
                ));
            }
            res.failure = Some(Failure {
                kind: kinds.iter().find(|k| **k == "code").or(kinds.first()).unwrap_or(&"code").to_string(),
                code: "tests-failed".into(),
                message: format!("{failed} failed in {}", rel_to(&root, &dir)),
                loc: fails.iter().find_map(|f| f.loc.clone()),
                ..Default::default()
            });
        }
        let hc = if hosts == 1 { "1 host".to_string() } else { format!("{hosts} hosts") };
        res.digest = digest::build(Spec {
            summary: format!("{passed} passed, {failed} failed ({hc}, {} ms)", res.ms),
            output,
            failures: fails,
            base: dir,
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
        if let Some(f) = self.grants_fail(&out_abs, &[]) {
            return self.refused(res, start, &dir, f);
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
        if self.opts.sandbox {
            return self.run_node_sandboxed(&entry, &a.args, &cwd, a.timeout_ms, a.max_rss_mb);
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
        let until = Instant::now() + Duration::from_millis(a.timeout_ms as u64);
        let status = loop {
            let left = until.saturating_duration_since(Instant::now());
            match wrx.recv_timeout(left.min(Duration::from_millis(25))) {
                Ok(s) => break s.ok(),
                Err(_) if Instant::now() < until && !self.control.is_cancelled() => {}
                Err(_) => {
                    timed_out = true;
                    crate::cli::rtd::kill_pid(pid);
                    break wrx.recv_timeout(Duration::from_secs(2)).ok().and_then(|s| s.ok());
                }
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

    #[cfg(not(python_lane))]
    pub fn run_python(&mut self, _: RunPythonArgs) -> JsResult {
        let message = "the Python lane exists on Windows and Linux only; it refuses to run code without a boundary".to_string();
        python_result(Err(Failure { code: "unimplemented: py".into(), message, ..Default::default() }))
    }

    #[cfg(python_lane)]
    pub fn run_python(&mut self, a: RunPythonArgs) -> JsResult {
        use crate::cli::py::lane::{Lane, Options};
        let fail = |code: &str, message: String| python_result(Err(Failure { code: code.into(), message, ..Default::default() }));
        let root = self.project_root();
        let code = match (a.code.is_empty(), a.file.is_empty()) {
            (false, true) => a.code.clone(),
            (true, false) => {
                let f = resolve_path(&root, &a.file);
                match std::fs::read_to_string(&f) {
                    Ok(s) => s,
                    Err(e) => return fail("not-found", format!("{f}: {e}")),
                }
            }
            _ => return fail("invalid-arguments", "give code or file, one of them".into()),
        };
        let mut fs = Vec::new();
        for f in &a.allow_fs {
            let real = grants::real(&root, f);
            if !grants::covers_fs(&real, &self.opts.allow_fs) {
                let f = grants::refusal("fs", f, &self.opts.allow_fs);
                return python_result(Err(*f));
            }
            fs.push(real);
        }
        let o = Options {
            python: crate::cli::py::PYTHON.into(),
            with: a.packages.clone(),
            cwd: fs.first().cloned().unwrap_or_default(),
            fs,
            env: self.opts.allow_env.iter().filter(|e| *e != "*").cloned().collect(),
            memory: (if a.max_memory_mb > 0 { a.max_memory_mb as u64 } else { 1024 }) << 20,
            processes: 1,
            pool: 1,
            ..Default::default()
        };
        // The lane stays as long as the calls want the same of it. The old one
        // goes first: two would write on the same folders.
        if self.python.as_ref().is_none_or(|(had, _)| *had != o) {
            self.python = None;
            match Lane::open(&o) {
                Ok(l) => self.python = Some((o, l)),
                Err(e) => {
                    let code = if e.starts_with("denied:") { "denied" } else { "start" };
                    return fail(code, e);
                }
            }
        }
        let timeout = Duration::from_millis(if a.timeout_ms > 0 { a.timeout_ms as u64 } else { 30_000 });
        let Some((_, lane)) = self.python.as_mut() else { return fail("start", "no lane".into()) };
        match lane.run(&code, &a.args, timeout, &self.control.flag()) {
            Err(e) => {
                self.python = None;
                fail("start", e)
            }
            Ok(o) => {
                let mut r = python_result(Ok(()));
                r.ok = o.exit == 0 && o.killed.is_empty();
                r.ms = o.ms as i64;
                if !o.killed.is_empty() {
                    r.failure = Some(Failure { code: "killed".into(), reason: o.killed.into(), ..Default::default() });
                } else if o.exit != 0 {
                    r.failure = Some(python_failure(&o.stderr, o.exit, &a.file));
                }
                r.stdout = super::clip::clip(o.stdout, 32768);
                r.stderr = super::clip::clip(o.stderr, 32768);
                r
            }
        }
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

fn python_result(r: Result<(), Failure>) -> JsResult {
    JsResult {
        ok: r.is_ok(),
        ms: 0,
        runtime: crate::cli::runtime_tag(),
        stdout: String::new(),
        stderr: String::new(),
        failure: r.err().map(Failure::judged),
        lane: String::new(),
        fallback: None,
    }
}

/// The exception and the last line of the job in its traceback.
#[cfg_attr(not(python_lane), allow(dead_code))]
fn python_failure(stderr: &str, exit: i32, file: &str) -> Failure {
    let line = stderr.lines().rev().find_map(|l| l.trim_start().strip_prefix("File \"<job>\", line ")?.split(',').next()?.trim().parse().ok());
    let message = stderr.trim_end().lines().last().unwrap_or_default().to_string();
    match line {
        Some(line) if stderr.contains("Traceback") || message.contains("Error") => Failure {
            code: "error".into(),
            message,
            loc: Some(Loc { file: if file.is_empty() { "<job>".into() } else { file.into() }, line, col: 0 }),
            ..Default::default()
        },
        _ => Failure { code: format!("exit:{exit}"), message, ..Default::default() },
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
