//! The v0 JSON-line shapes the front door sends to a host it spawns, in the
//! field order docs/RUN-01.md §4 gives them, and the parse of what comes back.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const V: i64 = 0;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Allow {
    #[serde(default, deserialize_with = "null_vec")]
    pub fs: Vec<String>,
    #[serde(default, deserialize_with = "null_vec")]
    pub net: Vec<String>,
    #[serde(default, deserialize_with = "null_vec")]
    pub env: Vec<String>,
    #[serde(default, deserialize_with = "null_vec")]
    pub run: Vec<String>,
    #[serde(default, deserialize_with = "null_vec")]
    pub native: Vec<String>,
}

fn null_vec<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(Option::<Vec<String>>::deserialize(d)?.unwrap_or_default())
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Limits {
    #[serde(default, deserialize_with = "num_i64")]
    pub heap_mb: i64,
    #[serde(default, deserialize_with = "num_i64")]
    pub timeout_ms: i64,
}

fn num_i64<'de, D: serde::Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(v.and_then(|v| v.as_f64()).map(|f| f as i64).unwrap_or(0))
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Deterministic {
    #[serde(default, deserialize_with = "num_i64")]
    pub clock_ms: i64,
    #[serde(default, deserialize_with = "num_i64")]
    pub seed: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Job {
    #[serde(default)]
    pub entry: String,
    #[serde(default)]
    pub cwd: String,
    #[serde(default, deserialize_with = "null_vec")]
    pub argv: Vec<String>,
    #[serde(default, deserialize_with = "null_map")]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub allow: Allow,
    #[serde(default)]
    pub limits: Limits,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deterministic: Option<Deterministic>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub audit: String,
    #[serde(default)]
    pub raw: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stateful: Option<bool>,
}

fn null_map<'de, D: serde::Deserializer<'de>>(d: D) -> Result<BTreeMap<String, String>, D::Error> {
    Ok(Option::<BTreeMap<String, String>>::deserialize(d)?.unwrap_or_default())
}

#[derive(Serialize)]
pub struct StartOp<'a> {
    pub v: i64,
    pub op: &'static str,
    pub id: i64,
    pub job: &'a Job,
}

pub fn start_op(id: i64, job: &Job) -> String {
    super::json_line(&StartOp {
        v: V,
        op: "job.start",
        id,
        job,
    })
}

pub fn cancel_op(id: i64) -> String {
    format!(r#"{{"v":0,"op":"job.cancel","id":{}}}"#, id)
}

pub fn shutdown_op() -> String {
    r#"{"v":0,"op":"shutdown"}"#.to_string()
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Loc {
    #[serde(default)]
    pub file: String,
    #[serde(default, deserialize_with = "num_i64")]
    pub line: i64,
    #[serde(default, deserialize_with = "num_i64")]
    pub col: i64,
}

/// One line from the host. Numbers may arrive as floats.
#[derive(Clone, Debug, Default)]
pub struct Event {
    pub ev: String,
    pub id: i64,
    pub text: String,
    pub ok: Option<bool>,
    pub ms: Option<i64>,
    pub code: String,
    pub message: String,
    pub loc: Option<Loc>,
    pub reason: String,
    pub api: String,
    pub alternative: String,
    /// Whose failure it is: see `failure_kind`.
    pub kind: String,
    /// What the runtime refused or lacked while the job ran, caught or not.
    pub runtime_limits: Vec<String>,
    /// The job changed something outside itself before it failed.
    pub effects: bool,
}

/// The code of a limit of this runtime that an error names only in its text.
pub const LIMIT_CODE: &str = "unimplemented:api";

/// Whether an error says, in the words this runtime uses, that it is the runtime's.
pub fn says_limit(message: &str) -> bool {
    const WORDS: [&str; 5] = [
        "AetoxUnsupported: ",
        "aetox-rt does not implement ",
        " is not available in aetox-rt",
        " is not implemented by aetox-rt",
        " run with node: node <entry>",
    ];
    WORDS.iter().any(|w| message.contains(w))
}

/// Who has to act on a failed job, so that nobody edits a program for what its
/// runtime lacks:
///
/// - `runtime`: this runtime cannot do it; the program may be right
/// - `grant`: the caller did not allow it
/// - `package`: a package is not installed
/// - `limit`: the job was stopped at its time or its memory
/// - `code`: the program itself
///
/// A job whose program threw an error of its own after this runtime had refused or
/// lacked something is `unsure` (`Job::error_event`): `runtime_limits` names what.
pub fn failure_kind(code: &str, message: &str) -> &'static str {
    if code.starts_with("unimplemented:") || matches!(code, "internal" | "native:load" | "host.exit" | "host.unavailable") {
        return "runtime";
    }
    if code.starts_with("denied") {
        return "grant";
    }
    if code == "killed" {
        return "limit";
    }
    if code == "module:not-found" {
        // A file of the project that is not there is the program's own mistake.
        let name = message.split('\'').nth(1).unwrap_or("");
        let own = name.is_empty() || name.starts_with(['.', '/', '\\', '#']) || name.as_bytes().get(1) == Some(&b':') || name.starts_with("file:");
        return if own { "code" } else { "package" };
    }
    if says_limit(message) { "runtime" } else { "code" }
}

impl Event {
    pub fn parse(line: &str) -> Option<Event> {
        let v: serde_json::Value = serde_json::from_str(line).ok()?;
        let o = v.as_object()?;
        let s = |k: &str| o.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let n = |k: &str| o.get(k).and_then(|x| x.as_f64()).map(|f| f as i64);
        Some(Event {
            ev: s("ev"),
            id: n("id").unwrap_or(0),
            text: s("text"),
            ok: o.get("ok").and_then(|x| x.as_bool()),
            ms: n("ms"),
            code: s("code"),
            message: s("message"),
            loc: o
                .get("loc")
                .filter(|l| l.is_object())
                .and_then(|l| serde_json::from_value(l.clone()).ok()),
            reason: s("reason"),
            api: s("api"),
            alternative: s("alternative"),
            kind: s("kind"),
            runtime_limits: o
                .get("runtime_limits")
                .and_then(|l| l.as_array())
                .map(|l| l.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                .unwrap_or_default(),
            effects: o.get("effects").and_then(|x| x.as_bool()).unwrap_or(false),
        })
    }
}

/// A synthesized job.killed line.
pub fn killed_line(id: i64, reason: &str, ms: i64) -> String {
    #[derive(Serialize)]
    struct L<'a> {
        v: i64,
        ev: &'static str,
        id: i64,
        reason: &'a str,
        ms: i64,
    }
    super::json_line(&L {
        v: V,
        ev: "job.killed",
        id,
        reason,
        ms,
    })
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_says_whose_it_is() {
        for (code, message, kind) in [
            ("unimplemented:node:wasi", "", "runtime"),
            ("unimplemented:export:node:fs#x", "", "runtime"),
            ("internal", "prelude", "runtime"),
            ("error", "Error: AetoxUnsupported: dns.resolveTlsa needs a resolver", "runtime"),
            ("error", "Error: failed to load config: Session.connect() is not available in aetox-rt", "runtime"),
            ("denied: fs /etc (allowed: nothing)", "", "grant"),
            ("denied: native /a/b.node (allowed: nothing)", "", "grant"),
            ("killed", "killed: rss", "limit"),
            ("module:not-found", "Error: Cannot find module 'zod' imported from a.mjs", "package"),
            ("module:not-found", "Error: Cannot find module './zod' imported from a.mjs", "code"),
            ("module:not-found", "Error: Cannot find module 'C:\\a.js' imported from a.mjs", "code"),
            ("error", "TypeError: x.foo is not a function", "code"),
            ("error", "Error: the order is not implemented", "code"),
            ("unsupported-syntax:x", "", "code"),
        ] {
            assert_eq!(failure_kind(code, message), kind, "{code} {message}");
        }
    }

    #[test]
    fn an_event_carries_what_the_host_saw() {
        let e = Event::parse(r#"{"ev":"job.error","id":1,"kind":"code","runtime_limits":["node:wasi"],"effects":true}"#).unwrap();
        assert_eq!((e.kind.as_str(), e.runtime_limits.len(), e.effects), ("code", 1, true));
        assert!(!Event::parse(r#"{"ev":"job.error"}"#).unwrap().effects);
    }
}
