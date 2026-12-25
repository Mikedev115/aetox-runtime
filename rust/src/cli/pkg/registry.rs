//! Packuments from a registry (internal/pkg/registry.go): the abbreviated
//! install document, cached under the store with its ETag, retried when a
//! failure may pass, prefetched ahead of the walk that will need it.

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::collections::{BTreeMap, HashMap};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime};

use crate::cli::{dir, join, npmfetch, report};

pub const DEFAULT_REGISTRY: &str = "https://registry.npmjs.org";
const PACKUMENT_ACCEPT: &str = "application/vnd.npm.install-v1+json";
const USER_AGENT: &str = "aetox-rt/0.4.1";
const MAX_PACKUMENT: usize = 128 << 20;
const RETRY_ATTEMPTS: u32 = 4;
const RETRY_BASE: Duration = Duration::from_millis(250);
const MAX_RETRY_WAIT: Duration = Duration::from_secs(30);
const PREFETCH_WORKERS: usize = 32;

#[derive(Deserialize, Default, Clone)]
pub struct Dist {
    #[serde(default)]
    pub tarball: String,
    #[serde(default)]
    pub integrity: String,
}

#[derive(Deserialize, Serialize, Default, Clone, Debug, PartialEq)]
pub struct PeerMeta {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
}

pub type StrMap = BTreeMap<String, String>;

#[derive(Deserialize, Clone, Default)]
pub struct Version {
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub dependencies: Option<StrMap>,
    #[serde(default, rename = "optionalDependencies")]
    pub optional_dependencies: Option<StrMap>,
    #[serde(default, rename = "peerDependencies")]
    pub peer_dependencies: Option<StrMap>,
    #[serde(default, rename = "peerDependenciesMeta")]
    pub peer_dependencies_meta: Option<BTreeMap<String, PeerMeta>>,
    #[serde(default)]
    pub bin: Option<Box<RawValue>>,
    #[serde(default)]
    pub dist: Option<Box<RawValue>>,
    #[serde(default)]
    pub engines: Option<StrMap>,
    #[serde(default)]
    pub os: Option<Vec<String>>,
    #[serde(default)]
    pub cpu: Option<Vec<String>>,
    #[serde(default)]
    pub libc: Option<Vec<String>>,
}

fn empty() -> &'static StrMap {
    static E: std::sync::OnceLock<StrMap> = std::sync::OnceLock::new();
    E.get_or_init(StrMap::new)
}

impl Version {
    pub fn v(&self) -> &str {
        self.version.as_deref().unwrap_or("")
    }
    pub fn deps(&self) -> &StrMap {
        self.dependencies.as_ref().unwrap_or(empty())
    }
    pub fn optional(&self) -> &StrMap {
        self.optional_dependencies.as_ref().unwrap_or(empty())
    }
    pub fn peers(&self) -> &StrMap {
        self.peer_dependencies.as_ref().unwrap_or(empty())
    }
    pub fn info(&self) -> Result<Dist, String> {
        let raw = match &self.dist {
            Some(r) if r.get() != "null" => r,
            _ => return Err("no dist".into()),
        };
        serde_json::from_str(raw.get()).map_err(|e| e.to_string())
    }
    /// The bin field, when it is something (Go's RawMessage omitempty).
    pub fn bin_raw(&self) -> Option<&RawValue> {
        self.bin.as_deref().filter(|r| r.get() != "null")
    }
}

pub struct Packument {
    pub name: String,
    pub dist_tags: StrMap,
    pub versions: HashMap<String, Version>,
    pub skipped: usize,
}

#[derive(Debug, Clone)]
pub enum RegErr {
    NotFound(String),
    Other(String),
}

impl std::fmt::Display for RegErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RegErr::NotFound(n) => write!(f, "{}: not found in the registry", n),
            RegErr::Other(s) => f.write_str(s),
        }
    }
}

fn registry_error(url: &str, status: u16, detail: &str) -> String {
    if detail.is_empty() {
        format!("GET {}: HTTP {}", url, status)
    } else {
        format!("GET {}: HTTP {}: {}", url, status, detail)
    }
}

type CallResult = Result<Arc<Packument>, RegErr>;

struct Call {
    done: Mutex<Option<CallResult>>,
    cv: Condvar,
}

#[derive(Default)]
struct State {
    packs: HashMap<String, Arc<Packument>>,
    inflight: HashMap<String, Arc<Call>>,
    requests: usize,
    revalidated: usize,
    hits: usize,
    closed: bool,
    pending: usize,
}

pub struct Inner {
    pub url: String,
    pub cache_dir: String,
    pub ttl: Duration,
    pub refresh: bool,
    st: Mutex<State>,
    idle: Condvar,
    pool: Mutex<Option<SyncSender<String>>>,
}

#[derive(Clone)]
pub struct Client(pub Arc<Inner>);

#[derive(Serialize, Deserialize)]
struct CacheEntry {
    url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    etag: String,
    fetched: String,
    packument: Box<RawValue>,
}

impl Client {
    pub fn new(store_root: &str, registry: &str, refresh: bool) -> Client {
        let mut r = registry.to_string();
        if r.is_empty() {
            r = std::env::var("AETOX_NPM_REGISTRY").unwrap_or_default();
        }
        if r.is_empty() {
            r = DEFAULT_REGISTRY.into();
        }
        let r = r.strip_suffix('/').map(str::to_string).unwrap_or(r);
        Client(Arc::new(Inner {
            url: r,
            cache_dir: join(&[store_root, "registry"]),
            ttl: Duration::from_secs(300),
            refresh,
            st: Mutex::new(State::default()),
            idle: Condvar::new(),
            pool: Mutex::new(None),
        }))
    }

    pub fn counters(&self) -> (usize, usize, usize) {
        let s = self.0.st.lock().unwrap();
        (s.requests, s.revalidated, s.hits)
    }

    pub fn packument(&self, name: &str) -> CallResult {
        let call = {
            let mut s = self.0.st.lock().unwrap();
            if let Some(p) = s.packs.get(name) {
                return Ok(p.clone());
            }
            if let Some(c) = s.inflight.get(name) {
                let c = c.clone();
                drop(s);
                let mut g = c.done.lock().unwrap();
                while g.is_none() {
                    g = c.cv.wait(g).unwrap();
                }
                return g.clone().unwrap();
            }
            let c = Arc::new(Call {
                done: Mutex::new(None),
                cv: Condvar::new(),
            });
            s.inflight.insert(name.to_string(), c.clone());
            c
        };
        let r = self.fetch(name).map(Arc::new);
        {
            let mut s = self.0.st.lock().unwrap();
            s.inflight.remove(name);
            if let Ok(p) = &r {
                s.packs.insert(name.to_string(), p.clone());
            }
        }
        *call.done.lock().unwrap() = Some(r.clone());
        call.cv.notify_all();
        r
    }

    pub fn prefetch(&self, names: &[String]) {
        for name in names {
            if !npmfetch::pkg_name_ok(name) {
                continue;
            }
            {
                let mut s = self.0.st.lock().unwrap();
                if s.packs.contains_key(name) || s.inflight.contains_key(name) || s.closed {
                    continue;
                }
                s.pending += 1;
            }
            let tx = self.start_pool();
            if tx.try_send(name.clone()).is_err() {
                self.done_one();
            }
        }
    }

    fn done_one(&self) {
        let mut s = self.0.st.lock().unwrap();
        s.pending -= 1;
        if s.pending == 0 {
            self.0.idle.notify_all();
        }
    }

    fn start_pool(&self) -> SyncSender<String> {
        let mut g = self.0.pool.lock().unwrap();
        if let Some(tx) = &*g {
            return tx.clone();
        }
        let (tx, rx) = sync_channel::<String>(PREFETCH_WORKERS);
        let rx = Arc::new(Mutex::new(rx));
        for _ in 0..PREFETCH_WORKERS {
            let rx = rx.clone();
            let c = self.clone();
            std::thread::spawn(move || loop {
                let name = match rx.lock().unwrap().recv() {
                    Ok(n) => n,
                    Err(_) => return,
                };
                let _ = c.packument(&name);
                c.done_one();
            });
        }
        *g = Some(tx.clone());
        tx
    }

    /// Drain the prefetch pool so the counters are final.
    pub fn wait(&self) {
        let mut s = self.0.st.lock().unwrap();
        while s.pending > 0 {
            s = self.0.idle.wait(s).unwrap();
        }
        s.closed = true;
        drop(s);
        self.0.pool.lock().unwrap().take();
    }

    fn fetch(&self, name: &str) -> Result<Packument, RegErr> {
        if !npmfetch::pkg_name_ok(name) {
            return Err(RegErr::Other(format!("{} is not an npm package name", crate::cli::go_quote(name))));
        }
        let cache_path = join(&[&self.0.cache_dir, &format!("{}.json", crate::cli::http::query_escape(name))]);
        let mut entry = read_cache(&cache_path);
        if let Some(e) = &entry {
            let fresh = crate::cli::gotime::parse_rfc3339(&e.fetched)
                .and_then(|t| SystemTime::now().duration_since(t).ok())
                .is_some_and(|age| age < self.0.ttl);
            if !self.0.refresh && fresh {
                if let Ok(p) = parse_packument(name, e.packument.get().as_bytes()) {
                    self.0.st.lock().unwrap().hits += 1;
                    return Ok(p);
                }
                entry = None;
            }
        }
        let etag = entry.as_ref().map(|e| e.etag.clone()).unwrap_or_default();
        let req_url = format!("{}/{}", self.0.url, name);
        match self.get(&req_url, &etag, name)? {
            None => {
                self.0.st.lock().unwrap().revalidated += 1;
                let mut e = entry.unwrap();
                e.fetched = crate::cli::gotime::rfc3339_nano(SystemTime::now());
                write_cache(&cache_path, &e);
                parse_packument(name, e.packument.get().as_bytes()).map_err(RegErr::Other)
            }
            Some((body, new_etag)) => {
                let p = parse_packument(name, &body).map_err(|e| RegErr::Other(format!("{}: {}", req_url, e)))?;
                if let Ok(raw) = RawValue::from_string(String::from_utf8_lossy(&body).into_owned()) {
                    write_cache(
                        &cache_path,
                        &CacheEntry {
                            url: req_url,
                            etag: new_etag,
                            fetched: crate::cli::gotime::rfc3339_nano(SystemTime::now()),
                            packument: raw,
                        },
                    );
                }
                Ok(p)
            }
        }
    }

    #[allow(clippy::type_complexity)]
    fn get(&self, url: &str, etag: &str, name: &str) -> Result<Option<(Vec<u8>, String)>, RegErr> {
        let mut last = String::new();
        let mut wait = Duration::ZERO;
        for attempt in 0..RETRY_ATTEMPTS {
            if attempt > 0 {
                let d = if wait.is_zero() { retry_wait(attempt) } else { wait };
                wait = Duration::ZERO;
                std::thread::sleep(d);
            }
            let mut h: Vec<(&str, &str)> = vec![("Accept", PACKUMENT_ACCEPT), ("User-Agent", USER_AGENT)];
            if !etag.is_empty() {
                h.push(("If-None-Match", etag));
            }
            self.0.st.lock().unwrap().requests += 1;
            let resp = match crate::cli::http::client().get(url, &h, MAX_PACKUMENT + 1) {
                Ok(r) => r,
                Err(e) => {
                    last = format!("GET {}: {}", url, e);
                    continue;
                }
            };
            match resp.status {
                304 => return Ok(None),
                200 => {
                    if resp.body.len() > MAX_PACKUMENT {
                        return Err(RegErr::Other(format!("GET {}: larger than {} MB", url, MAX_PACKUMENT >> 20)));
                    }
                    report::add_packument(resp.body.len());
                    report::set_protocol(&resp.proto);
                    let et = resp.header("ETag");
                    return Ok(Some((resp.body, et)));
                }
                404 => return Err(RegErr::NotFound(name.to_string())),
                s if s == 429 || s >= 500 => {
                    wait = retry_after(&resp.header("Retry-After"));
                    last = registry_error(url, s, &snippet(&resp.body));
                    continue;
                }
                s => return Err(RegErr::Other(registry_error(url, s, &snippet(&resp.body)))),
            }
        }
        Err(RegErr::Other(last))
    }
}

fn retry_wait(attempt: u32) -> Duration {
    let d = RETRY_BASE * (1u32 << (attempt - 1));
    d.min(Duration::from_secs(8))
}

fn retry_after(v: &str) -> Duration {
    match v.trim().parse::<i64>() {
        Ok(s) if s > 0 => Duration::from_secs(s as u64).min(MAX_RETRY_WAIT),
        _ => Duration::ZERO,
    }
}

fn snippet(body: &[u8]) -> String {
    let b = &body[..body.len().min(512)];
    String::from_utf8_lossy(b).replace('\n', " ").trim().to_string()
}

pub fn parse_packument(name: &str, body: &[u8]) -> Result<Packument, String> {
    #[derive(Deserialize)]
    struct Doc<'a> {
        #[serde(default)]
        name: Option<String>,
        #[serde(default, rename = "dist-tags")]
        dist_tags: Option<StrMap>,
        #[serde(default, borrow)]
        versions: Option<HashMap<String, &'a RawValue>>,
    }
    let doc: Doc = serde_json::from_slice(body)
        .map_err(|e| format!("{}: registry document is not JSON: {}", name, e))?;
    let mut p = Packument {
        name: doc.name.unwrap_or_default(),
        dist_tags: doc.dist_tags.unwrap_or_default(),
        versions: HashMap::new(),
        skipped: 0,
    };
    for (version, raw) in doc.versions.unwrap_or_default() {
        match serde_json::from_str::<Version>(raw.get()) {
            Ok(mut one) => {
                if one.v().is_empty() {
                    one.version = Some(version.clone());
                }
                p.versions.insert(version, one);
            }
            Err(_) => p.skipped += 1,
        }
    }
    if p.versions.is_empty() {
        return Err(format!("{}: registry document lists no readable versions", name));
    }
    if p.name.is_empty() {
        p.name = name.into();
    }
    Ok(p)
}

fn read_cache(p: &str) -> Option<CacheEntry> {
    let b = std::fs::read(p).ok()?;
    let e: CacheEntry = serde_json::from_slice(&b).ok()?;
    if e.packument.get() == "null" {
        return None;
    }
    Some(e)
}

fn write_cache(p: &str, e: &CacheEntry) {
    let b = crate::cli::json_line(e);
    if std::fs::create_dir_all(dir(p)).is_err() {
        return;
    }
    let _ = npmfetch::write_atomic(p, b.as_bytes(), 0o644);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn skips_bad_versions() {
        let doc = br#"{"name":"x","versions":{"1.0.0":{"dependencies":{"a":"^1"}},"0.0.1":{"engines":["node"]}}}"#;
        let p = parse_packument("x", doc).unwrap();
        assert_eq!(p.versions.len(), 1);
        assert_eq!(p.skipped, 1);
        assert_eq!(p.versions["1.0.0"].v(), "1.0.0");
    }
}
