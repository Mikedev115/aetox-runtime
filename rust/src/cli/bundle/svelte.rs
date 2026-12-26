//! Svelte: components and rune modules compiled in batches inside the host
//! (`transform.mjs`), cached in memory and on disk by path, mtime, size and
//! compiler version, and served to esbuild by the `svelte` plugin.

use super::sidecar::{self, LoadResult, Plugin, ResolveResult};
use super::{base, dir, from_slash, is_abs, is_file, join, strip_ts, to_slash, TS_RAW};
use crate::cli::go_quote;
use crate::cli::runner::{self, Runner};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

const TRANSFORM_DRIVER: &str = include_str!("transform.mjs");
// The entry's shape: v2 adds `compiler`. A disk entry is a compiled component
// from one svelte compiler version, and an upgrade renames helpers in the
// generated code (only_child stayed in a 5.56.5 bundle that only exports
// child, which esbuild turned into `(void 0)(…)`). The compiler's version is
// therefore part of what makes an entry valid.
const SVELTE_CACHE_FORMAT: i64 = 2;
const BATCH_SIZE: usize = 250;
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Default)]
pub struct SvelteSource {
    pub file: String,
    pub source: String,
    pub kind: String,
    pub dev: bool,
}

#[derive(Clone, Debug, Default)]
pub struct SvelteOut {
    pub file: String,
    pub code: String,
    pub css: String,
    pub warnings: Vec<String>,
    /// `VERSION` of the svelte compiler that produced `code`.
    pub compiler: String,
    pub err: String,
}

/// One batch through the host; results in batch order.
pub fn transform(rtd: &str, work_dir: &str, store_root: &str, batch: &[SvelteSource]) -> Result<Vec<SvelteOut>, String> {
    if batch.is_empty() {
        return Ok(Vec::new());
    }
    let base_dir = join(&[work_dir, ".aetox-rt", "tmp"]);
    std::fs::create_dir_all(&base_dir).map_err(|e| crate::cli::io_err_op("mkdir", Path::new(&base_dir), &e))?;
    let tmp = crate::cli::mkdir_temp(Some(Path::new(&base_dir)), "bundle-*")?;
    struct Gone(PathBuf);
    impl Drop for Gone {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _gone = Gone(tmp.clone());
    let tmp = crate::cli::path_string(&tmp);
    let driver = join(&[&tmp, "transform.mjs"]);
    std::fs::write(&driver, TRANSFORM_DRIVER).map_err(|e| crate::cli::io_err_op("open", Path::new(&driver), &e))?;
    #[derive(serde::Serialize)]
    struct Item<'a> {
        file: &'a str,
        source: &'a str,
        #[serde(skip_serializing_if = "str::is_empty")]
        kind: &'a str,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        dev: bool,
    }
    let items: Vec<Item> =
        batch.iter().map(|b| Item { file: &b.file, source: &b.source, kind: &b.kind, dev: b.dev }).collect();
    let raw = serde_json::to_vec(&items).map_err(|e| e.to_string())?;
    let batch_path = join(&[&tmp, "batch.json"]);
    std::fs::write(&batch_path, raw).map_err(|e| crate::cli::io_err_op("open", Path::new(&batch_path), &e))?;
    let mut grant = vec![work_dir.to_string()];
    if store_root != work_dir {
        grant.push(store_root.to_string());
    }
    grant.extend(super::linked_modules(work_dir));
    if super::debug() {
        eprintln!(
            "transform: cwd={} store={} grant=[{}] files={}",
            go_quote(work_dir),
            go_quote(store_root),
            grant.join(" "),
            batch.len()
        );
    }
    let said: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = said.clone();
    let mut rn = Runner::new(runner::Options {
        rtd_path: PathBuf::from(rtd),
        cwd: store_root.to_string(),
        timeout: Duration::from_secs(300),
        heap_mb: 512,
        allow_fs: grant,
        on_event: Some(Arc::new(move |line: &str| {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
                if v.get("ev").and_then(|e| e.as_str()) == Some("out") {
                    let t = v.get("text").and_then(|t| t.as_str()).unwrap_or("").to_string();
                    sink.lock().unwrap().push(t);
                }
            }
        })),
        ..Default::default()
    });
    let term = rn.job(&driver, &[batch_path]);
    rn.close();
    match term.ev.as_str() {
        "job.result" => {}
        "job.error" => return Err(format!("svelte transform: {}", term.message)),
        "job.killed" => return Err(format!("svelte transform: killed ({})", term.reason)),
        _ => return Err(format!("svelte transform: {}", term.internal)),
    }
    let said = said.lock().unwrap();
    let Some(last) = said.last() else {
        return Err("svelte transform: the host printed no result".into());
    };
    #[derive(serde::Deserialize)]
    struct Out {
        #[serde(default)]
        file: String,
        #[serde(default)]
        code: String,
        #[serde(default)]
        css: String,
        #[serde(default, deserialize_with = "super::null_default")]
        warnings: Vec<String>,
        #[serde(default)]
        compiler: String,
        #[serde(default)]
        error: String,
    }
    let out: Vec<Out> = serde_json::from_str(last).map_err(|e| format!("svelte transform: {e}"))?;
    Ok(out
        .into_iter()
        .map(|o| SvelteOut {
            file: o.file,
            code: o.code,
            css: o.css,
            warnings: o.warnings,
            compiler: o.compiler,
            err: o.error,
        })
        .collect())
}

/// The compiler version the transform job resolves, asked in the same job
/// shape `transform` uses — so the answer names the compiler the cached
/// output came from rather than a path guessed in node_modules.
pub fn compiler_version(rtd: &str, work_dir: &str, store_root: &str) -> Result<String, String> {
    let base_dir = join(&[work_dir, ".aetox-rt", "tmp"]);
    std::fs::create_dir_all(&base_dir)
        .map_err(|e| crate::cli::io_err_op("mkdir", Path::new(&base_dir), &e))?;
    let tmp = crate::cli::mkdir_temp(Some(Path::new(&base_dir)), "bundle-*")?;
    struct Gone(PathBuf);
    impl Drop for Gone {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _gone = Gone(tmp.clone());
    let tmp = crate::cli::path_string(&tmp);
    let driver = join(&[&tmp, "transform.mjs"]);
    std::fs::write(&driver, TRANSFORM_DRIVER)
        .map_err(|e| crate::cli::io_err_op("open", Path::new(&driver), &e))?;
    let mut grant = vec![work_dir.to_string()];
    if store_root != work_dir {
        grant.push(store_root.to_string());
    }
    grant.extend(super::linked_modules(work_dir));
    let said: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = said.clone();
    let mut rn = Runner::new(runner::Options {
        rtd_path: PathBuf::from(rtd),
        cwd: store_root.to_string(),
        timeout: Duration::from_secs(60),
        heap_mb: 512,
        allow_fs: grant,
        on_event: Some(Arc::new(move |line: &str| {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
                if v.get("ev").and_then(|e| e.as_str()) == Some("out") {
                    let t = v.get("text").and_then(|t| t.as_str()).unwrap_or("").to_string();
                    sink.lock().unwrap().push(t);
                }
            }
        })),
        ..Default::default()
    });
    let term = rn.job(&driver, &["--version".to_string()]);
    rn.close();
    match term.ev.as_str() {
        "job.result" => {}
        "job.error" => return Err(format!("svelte compiler version: {}", term.message)),
        "job.killed" => return Err(format!("svelte compiler version: killed ({})", term.reason)),
        _ => return Err(format!("svelte compiler version: {}", term.internal)),
    }
    let said = said.lock().unwrap();
    Ok(said.last().map(|s| s.trim().to_string()).unwrap_or_default())
}

#[derive(serde::Serialize, serde::Deserialize)]
struct DiskEntry {
    format: i64,
    path: String,
    #[serde(rename = "modUnixN")]
    mod_unix_n: i64,
    size: i64,
    /// `VERSION` of the svelte compiler that produced `code`.
    #[serde(default)]
    compiler: String,
    code: String,
    css: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "super::null_default")]
    warnings: Vec<String>,
}

fn unix_nanos(t: SystemTime) -> i64 {
    match t.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(d) => d.as_nanos() as i64,
        Err(e) => -(e.duration().as_nanos() as i64),
    }
}

#[derive(Default)]
struct State {
    comps: HashMap<String, SvelteOut>,
    seen: HashMap<String, SystemTime>,
    live: HashMap<String, Vec<String>>,
}

pub struct SvelteCache {
    root: String,
    store: String,
    rtd: String,
    disk: String,
    dev: bool,
    svc: Option<sidecar::Service>,
    st: Mutex<State>,
    compile: Mutex<()>,
    has_live: AtomicBool,
    /// The svelte compiler version this cache's disk entries must carry,
    /// asked of the transform job once per process.
    compiler: Mutex<Option<String>>,
}

pub fn is_rune_module(name: &str) -> bool {
    let l = name.to_lowercase();
    l.ends_with(".svelte.ts") || l.ends_with(".svelte.js")
}

impl SvelteCache {
    pub fn new(root: &str, store: &str, rtd: &str) -> SvelteCache {
        let root = crate::cli::abs_string(root);
        let store = if store.is_empty() { root.clone() } else { crate::cli::abs_string(store) };
        let disk = if std::env::var("AETOX_NO_SVELTE_CACHE").map(|v| v.is_empty()).unwrap_or(true) {
            join(&[&root, ".aetox-rt", "svelte-cache"])
        } else {
            String::new()
        };
        SvelteCache {
            root,
            store,
            rtd: rtd.to_string(),
            disk,
            dev: false,
            svc: None,
            st: Mutex::new(State::default()),
            compile: Mutex::new(()),
            has_live: AtomicBool::new(false),
            compiler: Mutex::new(None),
        }
    }

    pub fn with_service(mut self, svc: &Option<sidecar::Service>) -> Self {
        self.svc = svc.clone();
        self
    }

    fn compiler(&self) -> Result<String, String> {
        let mut g = self.compiler.lock().unwrap();
        if let Some(v) = g.as_ref() {
            return Ok(v.clone());
        }
        let v = compiler_version(&self.rtd, &self.root, &self.store)?;
        if v.is_empty() {
            return Err("svelte compiler version: the transform printed nothing".into());
        }
        *g = Some(v.clone());
        Ok(v)
    }

    /// The test build's cache: svelte's dev mode, in a cache of its own,
    /// unless `AETOX_SVELTE_DEV=0`.
    pub fn new_test(root: &str, store: &str, rtd: &str) -> SvelteCache {
        let mut c = SvelteCache::new(root, store, rtd);
        if std::env::var("AETOX_SVELTE_DEV").as_deref() == Ok("0") {
            return c;
        }
        c.dev = true;
        if !c.disk.is_empty() {
            c.disk = join(&[&c.root, ".aetox-rt", "svelte-cache-dev"]);
        }
        c
    }

    pub fn dev(&self) -> bool {
        self.dev
    }

    pub fn trim(&self) {
        self.st.lock().unwrap().comps.clear();
    }

    fn get(&self, path: &str) -> Option<SvelteOut> {
        let key = to_slash(path);
        if let Some(o) = self.st.lock().unwrap().comps.get(&key) {
            return Some(o.clone());
        }
        let o = self.read_disk(path)?;
        self.st.lock().unwrap().comps.insert(key, o.clone());
        Some(o)
    }

    fn disk_file(&self, path: &str) -> String {
        let sum = Sha256::digest(to_slash(path).as_bytes());
        join(&[&self.disk, &format!("{}.json", crate::cli::npmfetch::hex(&sum[..16]))])
    }

    fn read_disk_at(&self, path: &str, info: &std::fs::Metadata) -> Option<SvelteOut> {
        if self.disk.is_empty() {
            return None;
        }
        let b = std::fs::read(self.disk_file(path)).ok()?;
        let e: DiskEntry = serde_json::from_slice(&b).ok()?;
        if e.format != SVELTE_CACHE_FORMAT || e.path != to_slash(path) {
            return None;
        }
        if e.compiler.is_empty() || self.compiler().ok().as_deref() != Some(e.compiler.as_str()) {
            return None;
        }
        if e.mod_unix_n != unix_nanos(info.modified().ok()?) || e.size != info.len() as i64 {
            return None;
        }
        Some(SvelteOut {
            file: path.to_string(),
            code: e.code,
            css: e.css,
            warnings: e.warnings,
            compiler: e.compiler,
            err: String::new(),
        })
    }

    fn read_disk(&self, path: &str) -> Option<SvelteOut> {
        let info = std::fs::metadata(path).ok()?;
        self.read_disk_at(path, &info)
    }

    fn write_disk(&self, o: &SvelteOut) {
        if self.disk.is_empty() || !o.err.is_empty() {
            return;
        }
        let Ok(info) = std::fs::metadata(&o.file) else { return };
        let Ok(m) = info.modified() else { return };
        let e = DiskEntry {
            format: SVELTE_CACHE_FORMAT,
            path: to_slash(&o.file),
            mod_unix_n: unix_nanos(m),
            size: info.len() as i64,
            compiler: if o.compiler.is_empty() {
                self.compiler().unwrap_or_default()
            } else {
                o.compiler.clone()
            },
            code: o.code.clone(),
            css: o.css.clone(),
            warnings: o.warnings.clone(),
        };
        let Ok(b) = serde_json::to_vec(&e) else { return };
        if std::fs::create_dir_all(&self.disk).is_err() {
            return;
        }
        let fin = self.disk_file(&o.file);
        let tmp = format!("{}.{}.{}.tmp", fin, std::process::id(), TMP_SEQ.fetch_add(1, Ordering::Relaxed));
        if std::fs::write(&tmp, b).is_err() {
            return;
        }
        if std::fs::rename(&tmp, &fin).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    fn source_of(&self, path: &str) -> Result<SvelteSource, String> {
        let raw = super::read_string(path)?;
        if is_rune_module(&base(path)) {
            let res = sidecar::transform_for(&self.svc, &raw, "ts", "es2022", TS_RAW);
            if !res.errors.is_empty() {
                return Err(format!("{}: {}", path, sidecar::format_messages(&res.errors)));
            }
            return Ok(SvelteSource { file: path.to_string(), source: res.code, kind: "module".into(), dev: self.dev });
        }
        let js = strip_ts(&self.svc, &raw, path)?;
        Ok(SvelteSource { file: path.to_string(), source: js, kind: String::new(), dev: self.dev })
    }

    fn compile_one(&self, path: &str) -> Result<SvelteOut, String> {
        if let Some(o) = self.get(path) {
            return Ok(o);
        }
        let _g = self.compile.lock().unwrap();
        if let Some(o) = self.get(path) {
            return Ok(o);
        }
        let src = self.source_of(path)?;
        let module = src.kind == "module";
        let out = transform(&self.rtd, &self.root, &self.store, &[src])?;
        let Some(o) = out.into_iter().next() else { return Ok(SvelteOut::default()) };
        if !module && !o.err.is_empty() {
            return Err(format!("{}: {}", path, o.err));
        }
        self.put(&o);
        Ok(o)
    }

    pub fn set_live(&self, targets: &std::collections::BTreeMap<String, Vec<String>>) {
        if targets.is_empty() {
            return;
        }
        let mut st = self.st.lock().unwrap();
        for (path, names) in targets {
            let key = to_slash(path).to_lowercase();
            let list = st.live.entry(key).or_default();
            for n in names {
                if !list.contains(n) {
                    list.push(n.clone());
                }
            }
        }
        self.has_live.store(true, Ordering::Relaxed);
    }

    fn live_names(&self, path: &str) -> Vec<String> {
        self.st.lock().unwrap().live.get(&to_slash(path).to_lowercase()).cloned().unwrap_or_default()
    }

    fn put(&self, o: &SvelteOut) {
        {
            let mut st = self.st.lock().unwrap();
            st.comps.insert(to_slash(&o.file), o.clone());
            if let Ok(m) = std::fs::metadata(&o.file).and_then(|i| i.modified()) {
                st.seen.insert(to_slash(&o.file), m);
            }
        }
        self.write_disk(o);
    }

    fn walk(&self, d: &str, out: &mut Vec<(String, std::fs::Metadata)>) -> Result<(), String> {
        let mut ents: Vec<_> = std::fs::read_dir(d)
            .map_err(|e| crate::cli::io_err_op("open", Path::new(d), &e))?
            .filter_map(|e| e.ok())
            .collect();
        ents.sort_by_key(|e| e.file_name());
        for e in ents {
            let name = e.file_name().to_string_lossy().into_owned();
            let p = join(&[d, &name]);
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if name == "dist" || name == "node_modules" || name == "public" || name.starts_with('.') {
                    continue;
                }
                self.walk(&p, out)?;
                continue;
            }
            if !crate::cli::ext(&name).eq_ignore_ascii_case(".svelte") && !is_rune_module(&name) {
                continue;
            }
            if let Ok(info) = e.metadata() {
                out.push((p, info));
            }
        }
        Ok(())
    }

    /// Every component under the root, in batches; the memory and disk
    /// caches skip what has not changed.
    pub fn compile_all(&self) -> Result<(), String> {
        let mut st = self.st.lock().unwrap();
        let mut found = Vec::new();
        self.walk(&self.root, &mut found)?;
        let mut files = Vec::new();
        let mut stamps: HashMap<String, SystemTime> = HashMap::new();
        for (p, info) in found {
            let key = to_slash(&p);
            if let Ok(m) = info.modified() {
                stamps.insert(key.clone(), m);
                if st.comps.contains_key(&key) && st.seen.get(&key) == Some(&m) {
                    continue;
                }
                if let Some(o) = self.read_disk_at(&p, &info) {
                    st.comps.insert(key.clone(), o);
                    st.seen.insert(key, m);
                    continue;
                }
            }
            files.push(p);
        }
        files.sort();
        if !files.is_empty() && self.rtd.is_empty() {
            return Err(format!(
                "{} .svelte files need the aetox-rtd host, and none was found (set AETOX_RTD)",
                files.len()
            ));
        }
        for chunk in files.chunks(BATCH_SIZE) {
            let mut batch = Vec::with_capacity(chunk.len());
            for f in chunk {
                batch.push(self.source_of(f)?);
            }
            for o in transform(&self.rtd, &self.root, &self.store, &batch)? {
                if !o.err.is_empty() {
                    return Err(format!("{}: {}", o.file, o.err));
                }
                let key = to_slash(&o.file);
                if let Some(t) = stamps.get(&key) {
                    st.seen.insert(key.clone(), *t);
                }
                st.comps.insert(key, o.clone());
                self.write_disk(&o);
            }
        }
        Ok(())
    }
}

fn component(c: &SvelteCache, path: &str) -> Result<SvelteOut, String> {
    match c.get(path) {
        Some(o) => Ok(o),
        None => c.compile_one(path),
    }
}

/// `placed`: `import.meta.url` is the component's own, as a test has it.
pub fn svelte_plugin(c: Arc<SvelteCache>, placed: bool) -> Plugin {
    let (c1, c2) = (c.clone(), c);
    Plugin::new("svelte")
        .resolve(r"\.svelte(\.(ts|js))?$", "", |args, _| {
            let mut p = args.path.clone();
            if !is_abs(&p) {
                p = join(&[&args.resolve_dir, &from_slash(&p)]);
            }
            if p.ends_with(".svelte") {
                for cand in [format!("{p}.ts"), format!("{p}.js")] {
                    if is_file(&cand) {
                        p = cand;
                        break;
                    }
                }
            }
            Ok(ResolveResult { path: p, namespace: "svelte".into(), ..Default::default() })
        })
        .load(".*", "svelte", move |args, _| {
            let comp = component(&c1, &args.path)?;
            let mut js = comp.code.clone();
            if c1.has_live.load(Ordering::Relaxed) {
                let names = c1.live_names(&args.path);
                if !names.is_empty() {
                    if let Some(w) = super::mocks::wrap_live_exports(&js, &names) {
                        js = w;
                    }
                }
            }
            if placed {
                js = super::mocks::rewrite_meta_url(&js, &args.path).unwrap_or(js);
            }
            if !comp.css.trim().is_empty() {
                let r = format!("{}?svelte-css", to_slash(&args.path));
                js.push_str(&format!("\nimport {};\n", go_quote(&r)));
            }
            Ok(LoadResult::text(js, "js").dir(&dir(&args.path)).watch(&args.path))
        })
        .resolve(r"\?svelte-css$", "", |args, _| {
            Ok(ResolveResult {
                path: args.path.strip_suffix("?svelte-css").unwrap_or(&args.path).to_string(),
                namespace: "svelte-css".into(),
                ..Default::default()
            })
        })
        .load(".*", "svelte-css", move |args, _| {
            let comp = component(&c2, &args.path)?;
            Ok(LoadResult::text(comp.css, "css").watch(&args.path))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[test]
    fn concurrent_write_disk_same_path() {
        let root = std::env::temp_dir().join(format!("aetox-svelte-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let src = root.join("Comp.svelte");
        std::fs::write(&src, "<script>let n = 1;</script><p>{n}</p>").unwrap();
        let root_s = crate::cli::path_string(&root);
        let src_s = crate::cli::path_string(&src);
        let mut cache = SvelteCache::new_test(&root_s, "", "");
        cache.disk = join(&[&root_s, ".aetox-rt", "svelte-cache-dev"]);
        let cache = Arc::new(cache);
        let out = SvelteOut {
            file: src_s.clone(),
            code: "const marker = 123;".into(),
            compiler: "test".into(),
            ..Default::default()
        };
        let barrier = Arc::new(Barrier::new(8));
        let mut threads = Vec::new();
        for _ in 0..8 {
            let c = cache.clone();
            let o = out.clone();
            let b = barrier.clone();
            threads.push(std::thread::spawn(move || {
                b.wait();
                c.write_disk(&o);
            }));
        }
        for t in threads {
            t.join().unwrap();
        }
        let raw = std::fs::read(cache.disk_file(&src_s)).unwrap();
        let e: DiskEntry = serde_json::from_slice(&raw).unwrap();
        assert_eq!(e.format, SVELTE_CACHE_FORMAT);
        assert_eq!(e.path, to_slash(&src_s));
        assert_eq!(e.compiler, "test");
        assert_eq!(e.code, "const marker = 123;");
        let mut tmps = Vec::new();
        for ent in std::fs::read_dir(&cache.disk).unwrap() {
            let name = ent.unwrap().file_name().to_string_lossy().into_owned();
            if name.ends_with(".tmp") {
                tmps.push(name);
            }
        }
        assert!(tmps.is_empty(), "leftover tmp files: {:?}", tmps);
        let _ = std::fs::remove_dir_all(&root);
    }
}
