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

