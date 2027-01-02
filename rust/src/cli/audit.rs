//! The replay records that sit in an audit log beside the host's grant
//! decisions: one `{"kind":"job",...}` line per job, written before job.start,
//! and read back by `aetox-rt replay <file>:<job>`. Decision lines are skipped
//! by the reader, so one file holds both.

use super::protocol::{Allow, Deterministic, Job, Limits};
use crate::proto::JobSpec;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Write};

pub const KIND_JOB: &str = "job";
pub const LANE_NODE: &str = "node";
/// Node in the sandbox of the system. Its grants are not in the record.
pub const LANE_BOXED: &str = "node-sandbox";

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

/// The record of a job this process runs itself (`run`), in the shape a job sent
/// to a host is recorded in. `raw` stays false whatever the run printed: a
/// replay reads the event stream.
pub fn job_of(spec: &JobSpec) -> Job {
    let limits = spec.limits.clone().unwrap_or_default();
    Job {
        entry: spec.entry.clone(),
        cwd: spec.cwd.clone().unwrap_or_default(),
        argv: spec.argv.clone(),
        env: spec.env.clone(),
        allow: Allow {
            fs: spec.allow.fs.clone(),
            net: spec.allow.net.clone(),
            env: spec.allow.env.clone(),
            run: spec.allow.run.clone(),
            native: spec.allow.native.clone(),
        },
        limits: Limits {
            heap_mb: limits.heap_mb as i64,
            timeout_ms: limits.timeout_ms as i64,
        },
        deterministic: spec.deterministic.map(|d| Deterministic {
            clock_ms: d.clock_ms as i64,
            seed: d.seed as i64,
        }),
        audit: spec.audit.clone().unwrap_or_default(),
        raw: false,
        stateful: None,
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto;

    /// What `run --audit` writes is what `replay` reads back, and the record of
    /// a later run into the same file is the one that counts.
    #[test]
    fn a_run_job_is_found_again_as_it_ran() {
        let dir = std::env::temp_dir().join(format!("aetox-audit-{}", std::process::id()));
        let file = dir.join("sub").join("a.jsonl");
        let path = file.to_str().unwrap();
        let list = |s: &str| vec![s.to_string()];
        let mut spec = JobSpec {
            entry: "./a.mjs".into(),
            cwd: Some("/w".into()),
            argv: vec!["x".into(), "y z".into()],
            env: [("K".to_string(), "v".to_string())].into(),
            allow: proto::Allow {
                fs: list("/f"),
                net: list("h:1"),
                env: list("K"),
                run: list("git"),
                native: list("/n"),
            },
            limits: Some(proto::Limits { heap_mb: 65, timeout_ms: 1500 }),
            deterministic: Some(proto::Deterministic { clock_ms: 1_700_000_000_000.0, seed: 42 }),
            audit: Some(path.to_string()),
            raw: true,
            stateful: Some(false),
        };
        write_job(path, 1, &job_of(&JobSpec { entry: "./old.mjs".into(), ..spec.clone() })).unwrap();
        append(path, r#"{"kind":"fs","job":1,"decision":"allow"}"#).unwrap();
        write_job(path, 1, &job_of(&spec)).unwrap();
        let rec = find(path, 1);
        let _ = std::fs::remove_dir_all(&dir);
        let rec = rec.unwrap();

        assert_eq!((rec.kind.as_str(), rec.lane.as_str()), (KIND_JOB, ""));
        assert_eq!((rec.clock_ms, rec.seed), (1_700_000_000_000, 42));
        // Read back the way the replaying host reads it.
        let sent = serde_json::to_string(&rec.spec).unwrap();
        let back: JobSpec = serde_json::from_str(&sent).unwrap();
        spec.raw = false;
        spec.stateful = None;
        assert_eq!(format!("{:?}", back), format!("{:?}", spec));
    }

    #[test]
    fn a_job_that_is_not_deterministic_records_no_clock() {
        let job = job_of(&JobSpec { entry: "./a.mjs".into(), ..Default::default() });
        assert!(job.deterministic.is_none());
        assert!(job.limits.timeout_ms > 0 && job.limits.heap_mb > 0);
    }
}
