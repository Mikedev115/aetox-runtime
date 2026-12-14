//! The replay records that sit in an audit log beside the host's grant
//! decisions: one `{"kind":"job",...}` line per job, written before job.start,
//! and read back by `aetox-rt replay <file>:<job>`. Decision lines are skipped
//! by the reader, so one file holds both.

use super::protocol::Job;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Write};

pub const KIND_JOB: &str = "job";
pub const LANE_NODE: &str = "node";

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Record {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub job: i64,
    #[serde(default)]
    pub ts_ms: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub lane: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub clock_ms: i64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub seed: i64,
    #[serde(default)]
    pub spec: Job,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub max_rss_mb: i64,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// One record line for a job about to start.
pub fn write_job(path: &str, job: i64, spec: &Job) -> Result<(), String> {
    write_job_lane(path, job, spec, "", 0)
}

pub fn write_job_lane(path: &str, job: i64, spec: &Job, lane: &str, max_rss_mb: i64) -> Result<(), String> {
    if path.is_empty() {
        return Ok(());
    }
    let mut rec = Record {
        kind: KIND_JOB.into(),
        job,
        ts_ms: now_ms(),
        lane: lane.into(),
        spec: spec.clone(),
        max_rss_mb,
        ..Default::default()
    };
    if let Some(d) = &spec.deterministic {
        rec.clock_ms = d.clock_ms;
        rec.seed = d.seed;
    }
    append(path, &super::json_line(&rec))
}

/// Appends one line to path, creating the file and its directory.
pub fn append(path: &str, line: &str) -> Result<(), String> {
    if path.is_empty() {
        return Ok(());
    }
    let p = std::path::Path::new(path);
    if let Some(dir) = p.parent() {
        if !dir.as_os_str().is_empty() && dir != std::path::Path::new(".") {
            std::fs::create_dir_all(dir).map_err(|e| super::io_err(dir, e))?;
        }
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(p)
        .map_err(|e| super::io_err(p, e))?;
    let mut b = line.as_bytes().to_vec();
    b.push(b'\n');
    f.write_all(&b).map_err(|e| super::io_err(p, e))
}

/// The last record for `job` in path.
pub fn find(path: &str, job: i64) -> Result<Record, String> {
    let f = std::fs::File::open(path).map_err(|e| super::io_err(std::path::Path::new(path), e))?;
    let mut found = None;
    for (n, line) in std::io::BufReader::new(f).split(b'\n').enumerate() {
        let line = line.map_err(|e| e.to_string())?;
        let Ok(probe) = serde_json::from_slice::<serde_json::Value>(&line) else {
            continue;
        };
        if probe.get("kind").and_then(|k| k.as_str()) != Some(KIND_JOB)
            || probe.get("job").and_then(|j| j.as_f64()).map(|f| f as i64) != Some(job)
        {
            continue;
        }
        let rec: Record =
            serde_json::from_value(probe).map_err(|e| format!("{}:{}: {}", path, n + 1, e))?;
        found = Some(rec);
    }
    found.ok_or_else(|| format!("no job record for job {} in {}", job, path))
}
