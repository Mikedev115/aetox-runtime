//! What happens to a `run_js` that failed for a reason of this runtime and not of
//! the program: it runs again on the system's Node, in the sandbox of the system and
//! with the grants it had. So an agent gets the answer of its program, and is not sent
//! to look for a mistake that the program does not have.
//!
//! A job that changed something before it failed is not run twice.

use super::digest;
use super::server::Server;
use super::tools::{Failure, JsResult, ToolResult};
use crate::cli::confine::node::{self, Done};
use crate::cli::{audit, protocol};
use std::path::Path;
use std::time::Duration;

/// What one call ran with, for running it again.
pub struct Ran {
    pub entry: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub fs: Vec<String>,
    pub net: Vec<String>,
    pub env: Vec<(String, String)>,
    pub timeout_ms: i64,
    pub max_rss_mb: i64,
    pub max_output: usize,
    pub effects: bool,
}

impl Server {
    pub fn or_on_node(&mut self, mut r: JsResult, ran: &Ran) -> JsResult {
        let Some(f) = r.failure.as_mut().filter(|f| self.opts.fallback && node::may_differ(&f.kind, &f.code, &f.message)) else { return r };
        // A plain mistake in the program stays one unless Node says otherwise.
        let sure = f.kind != "code";
        let by_hand = "`run_node` runs the file on Node from its start";
        let done = match node::why_not(ran.effects, &ran.net) {
            Some(w) => Err(w.to_string()),
            None => {
                self.audit_sandboxed(&ran.entry, &ran.args, &ran.cwd, ran.timeout_ms, ran.max_rss_mb);
                self.on_node(ran)
            }
        };
        let done = match done {
            Ok(d) if !d.wanted_pipes() => d,
            other => {
                if sure {
                    let why = other.err().unwrap_or_else(|| node::NO_PIPES.into());
                    f.alternative = format!("{by_hand}. It was not done here: {why}.");
                }
                return r;
            }
        };
        let good = done.code == 0 && done.killed.is_empty();
        if !sure && !good {
            f.alternative = "Node fails on this file too, so the program has to change.".into();
            return r;
        }
        let first = r.failure.take();
        let failure = (!good).then(|| node_failure(&done, &ran.cwd, ran.max_rss_mb));
        JsResult {
            ok: good,
            ms: done.ms,
            stdout: super::clip::clip(done.stdout, ran.max_output),
            stderr: super::clip::clip(done.stderr, ran.max_output),
            failure,
            lane: "node".into(),
            fallback: first,
            ..r
        }
    }

    fn on_node(&self, c: &Ran) -> Result<Done, String> {
        let entry = super::tools::resolve_path(&c.cwd, &c.entry);
        node::run(&node::Job {
            entry: Path::new(&entry),
            args: &c.args,
            cwd: Path::new(&c.cwd),
            folders: &node::folders(&c.fs, &self.opts.cwd),
            env: c.env.clone(),
            net: c.net.iter().any(|n| n == "*"),
            timeout: Duration::from_millis(c.timeout_ms.max(1) as u64),
            max_mb: c.max_rss_mb,
            cancel: &self.control.flag(),
        })
    }

    /// `run_node` of a session with `--sandbox`.
    pub fn run_node_sandboxed(&mut self, entry: &str, args: &[String], cwd: &str, timeout_ms: i64, max_rss_mb: i64) -> ToolResult {
        self.audit_sandboxed(entry, args, cwd, timeout_ms, max_rss_mb);
        let ran = Ran {
            entry: entry.into(),
            args: args.to_vec(),
            cwd: cwd.into(),
            fs: self.opts.allow_fs.clone(),
            net: self.opts.allow_net.clone(),
            env: super::session::env_for(&self.opts.allow_env).into_iter().collect(),
            timeout_ms,
            max_rss_mb,
            max_output: 0,
            effects: false,
        };
        let mut res = ToolResult { lane: "node".into(), ..Default::default() };
        let done = match self.on_node(&ran) {
            Ok(d) => d,
            Err(e) => {
                let why = format!("denied: sandbox: {e}");
                res.digest = digest::build(digest::Spec { summary: format!("0 passed, 0 failed\n{why}"), ..Default::default() });
                res.failure = Some(Failure { code: "denied: sandbox".into(), message: e, ..Default::default() });
                return res;
            }
        };
        res.ok = done.code == 0 && done.killed.is_empty();
        (res.ms, res.rss_peak) = (done.ms, done.peak_mb);
        let mut output = digest::split_lines(&done.stdout);
        let errors = digest::split_lines(&done.stderr);
        if !errors.is_empty() {
            output.push("--- stderr".into());
            output.extend(errors);
        }
        let mut failures = Vec::new();
        let summary = if res.ok {
            "1 passed, 0 failed (node exit 0, sandboxed)".into()
        } else {
            let f = node_failure(&done, cwd, max_rss_mb);
            failures.push(digest::DFailure { name: digest::rel_to(&self.opts.cwd, entry), message: f.message.clone(), loc: f.loc.clone() });
            let how = if done.killed.is_empty() { format!("node exit {}", done.code) } else { f.message.clone() };
            res.failure = Some(f);
            format!("0 passed, 1 failed ({how}, sandboxed)")
        };
        res.digest = digest::build(digest::Spec { summary, output, failures, base: cwd.into() });
        res
    }

    fn audit_sandboxed(&mut self, entry: &str, args: &[String], cwd: &str, timeout_ms: i64, max_rss_mb: i64) {
        if self.sess.audit.is_empty() {
            return;
        }
        self.sess.next_id += 1;
        let spec = protocol::Job {
            entry: entry.into(),
            cwd: cwd.into(),
            argv: args.to_vec(),
            limits: protocol::Limits { timeout_ms, heap_mb: 0 },
            ..Default::default()
        };
        if let Err(e) = audit::write_job_lane(&self.sess.audit, self.sess.next_id, &spec, audit::LANE_BOXED, max_rss_mb) {
            self.sess.logf(format!("aetox-rt: audit record {}: {}", self.sess.audit, e));
        }
    }
}

fn node_failure(d: &Done, cwd: &str, max_rss_mb: i64) -> Failure {
    if !d.killed.is_empty() {
        let message = if d.killed == "rss" { format!("killed: rss above {max_rss_mb} MB (max_rss_mb)") } else { "killed: timeout".into() };
        return Failure { code: "killed".into(), message, reason: d.killed.into(), kind: "limit".into(), ..Default::default() };
    }
    Failure {
        code: "error".into(),
        message: d.error(),
        loc: digest::loc_in(&d.stderr, cwd),
        kind: "code".into(),
        ..Default::default()
    }
}
