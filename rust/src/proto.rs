use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Debug, Deserialize, Clone, Default)]
pub struct Allow {
    #[serde(default)]
    pub fs: Vec<String>,
    #[serde(default)]
    pub net: Vec<String>,
    #[serde(default)]
    pub env: Vec<String>,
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
    #[serde(rename = "shutdown")]
    Shutdown {
        #[serde(default)]
        #[allow(dead_code)]
        v: u32,
    },
}
