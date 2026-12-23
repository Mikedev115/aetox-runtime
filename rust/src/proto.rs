use serde::Deserialize;
use std::collections::BTreeMap;

/// A grant list that may arrive as `null`: a Go nil slice marshals to null, and
/// a spec refused over one empty list would surface as a job that never starts
/// rather than as a message, which is what happened the first time a grant was
/// added without this.
fn list_or_empty<'de, D>(d: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<Vec<String>>::deserialize(d)?.unwrap_or_default())
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct Allow {
    #[serde(default, deserialize_with = "list_or_empty")]
    pub fs: Vec<String>,
    #[serde(default, deserialize_with = "list_or_empty")]
    pub net: Vec<String>,
    #[serde(default, deserialize_with = "list_or_empty")]
    pub env: Vec<String>,
    /// Programs `child_process` may start: a base name (`node`, `git`) or
    /// `*`. A grant is checked once per spawn, before the process exists.
    #[serde(default, deserialize_with = "list_or_empty")]
    pub run: Vec<String>,
    /// Native addons a job may load: a path (a file or a folder), or `*`. A
    /// `.node` file runs its own machine code inside this process, so loading
    /// one is a permission of its own — the fs grant that lets the loader read
    /// the bytes is not the grant that lets them run.
    #[serde(default, deserialize_with = "list_or_empty")]
    pub native: Vec<String>,
}

fn d_heap() -> u64 {
    512
}
fn d_timeout() -> u64 {
    30_000
}

#[derive(Debug, Deserialize, Clone)]
pub struct Limits {
    #[serde(default = "d_heap")]
    pub heap_mb: u64,
    #[serde(default = "d_timeout")]
    pub timeout_ms: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            heap_mb: d_heap(),
            timeout_ms: d_timeout(),
        }
    }
}

#[derive(Debug, Deserialize, Clone, Copy)]
pub struct Deterministic {
    #[serde(default)]
    pub clock_ms: f64,
    #[serde(default)]
    pub seed: u64,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct JobSpec {
    pub entry: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub argv: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub allow: Allow,
    #[serde(default)]
    pub limits: Option<Limits>,
    #[serde(default)]
    pub deterministic: Option<Deterministic>,
    /// Where the host writes its grant audit: JSONL, one line per decision
    /// (`--audit=<path>`). Opened once per process and held; a job cannot write
    /// the file even when its fs grant covers the path.
    #[serde(default)]
    pub audit: Option<String>,
    /// The program's own bytes on fd 1/2 instead of one JSON event per line
    /// (D1 of docs/specs/2026-12-10-overnight-brief.md). Default false, so a
    /// job the Go tools start over `--host` keeps the event stream it reads;
    /// the in-process `run`/`-e`/`-p`/compiled-program paths set it true.
    #[serde(default)]
    pub raw: bool,
    /// Keep this job's isolate, context and module table for the next job with
    /// the same `(cwd, allow, heap_max)` — the realm a session runs in.
    /// `None` (the field not sent) means "the host line decides", which is what
    /// keeps a caller that knows nothing about realms on today's behaviour: the
    /// host's default is off unless `--stateful` or `AETOX_STATEFUL` turns it
    /// on. `Some(false)` is a caller saying "a fresh isolate for this one".
    #[serde(default)]
    pub stateful: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "op")]
pub enum InMsg {
    #[serde(rename = "job.start")]
    JobStart {
        #[serde(default)]
        #[allow(dead_code)]
        v: u32,
        id: u64,
        job: Box<JobSpec>,
    },
    #[serde(rename = "job.cancel")]
    JobCancel {
        #[serde(default)]
        #[allow(dead_code)]
        v: u32,
        id: u64,
    },
    /// Make `n` isolates ready before the first job asks for one. The reply is
    /// `{"v":0,"ev":"prewarmed","n":<k>}` with the count the pool holds, which
    /// is `n` capped by `--max-pool` and by whatever V8 agreed to build.
    #[serde(rename = "prewarm")]
    Prewarm {
        #[serde(default)]
        #[allow(dead_code)]
        v: u32,
        #[serde(default)]
        n: usize,
        /// What the coming jobs look like: their heap ceiling, which an isolate
        /// is built for, and, when it is `stateful`, the realm they will run in.
        /// Its entry is not read.
        #[serde(default)]
        job: Option<Box<JobSpec>>,
    },
    #[serde(rename = "shutdown")]
    Shutdown {
        #[serde(default)]
        #[allow(dead_code)]
        v: u32,
    },
}
