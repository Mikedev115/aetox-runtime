//! Module resolution: relative/absolute paths, builtins, node_modules, the store.

use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};

pub const BUILTINS: [&str; 36] = [
    "fs",
    "fs/promises",
    "path",
    "url",
    "process",
    "buffer",
    "crypto",
    "events",
    "stream",
    "util",
    "os",
    "tty",
    "readline",
    "perf_hooks",
    "async_hooks",
    "module",
    "assert",
    "querystring",
    "string_decoder",
    "net",
    "http",
    "https",
    "tls",
    "dns",
    "child_process",
    "zlib",
    "diagnostics_channel",
    "worker_threads",
    "stream/promises",
    "v8",
    "console",
    "timers",
    "timers/promises",
    "util/types",
    "vm",
    "vitest",
];

/// The sentence a `node:` specifier this runtime does not ship gets. It sits
/// next to BUILTINS so the list and the message cannot drift apart, and it
/// names Node because for a script that needs the module that is the one next
/// step that works: fetching a package cannot replace worker_threads.
pub fn unimplemented(spec: &str) -> Option<String> {
    let bare = spec.strip_prefix("node:")?;
    if BUILTINS.contains(&bare) {
        return None;
    }
    Some(format!(
        "aetox-rt does not implement '{}' — run with node: node <entry>",
        spec
    ))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolved {
    Builtin(&'static str),
    File(PathBuf),
}

/// How a file has to be loaded. This slice loads ES modules only; a CommonJS
/// file on the path is a named failure (`module:cjs`), never a silent no-op.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Esm,
    Cjs,
}

/// `C:/x` and `C:\\x` name a path on Windows, not a package. Treating one
/// as a bare specifier rejoins its pieces and loses the separator after the
/// drive (`C:Users\\...`), so the parse has to happen before the package
/// lookup, not after it fails.
#[cfg(windows)]
fn is_drive_abs(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3
        && (b[0] as char).is_ascii_alphabetic()
        && b[1] == b':'
        && (b[2] == b'/' || b[2] == b'\\')
}
#[cfg(not(windows))]
fn is_drive_abs(_s: &str) -> bool {
    false
}

fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Try a path as a file, with TS extension rules.
pub fn probe_file(p: &Path) -> Option<PathBuf> {
    if is_file_c(p) {
        return Some(normalize(p));
    }
    let ext = p.extension().map(|e| e.to_string_lossy().to_string());
    if let Some(ext) = ext {
        if ext == "js" || ext == "mjs" || ext == "cjs" {
            let mut t = p.to_path_buf();
            t.set_extension("ts");
            if is_file_c(&t) {
                return Some(normalize(&t));
            }
            if ext == "js" {
                let mut m = p.to_path_buf();
                m.set_extension("mts");
                if is_file_c(&m) {
                    return Some(normalize(&m));
                }
            }
        }
        // A dot is not always an extension: `./polyfills/array.from` and
        // `index.esm` are file names, and Node appends `.js` to them. Reading
        // `.from` as an extension left @testing-library/dom unable to load
        // its own polyfill folder.
        let known = matches!(
            ext.as_str(),
            "json" | "node" | "css" | "wasm" | "mts" | "cts" | "tsx" | "jsx" | "svg" | "html" | "png"
        );
        if !known {
            for e in ["js", "ts", "mjs", "json"] {
                let cand = PathBuf::from(format!("{}.{}", p.display(), e));
                if is_file_c(&cand) {
                    return Some(normalize(&cand));
                }
            }
        }
        return None;
    }
    for e in ["ts", "js", "mjs"] {
        let mut q = p.to_path_buf();
        q.set_extension(e);
        if is_file_c(&q) {
            return Some(normalize(&q));
        }
    }
    if is_dir_c(p) {
        for i in ["index.ts", "index.js", "index.mjs"] {
            let q = p.join(i);
            if is_file_c(&q) {
                return Some(normalize(&q));
            }
        }
    }
    None
}

// ---- metadata probes -----------------------------------------------------
//
// A bare specifier walks node_modules upwards and stats every candidate. The
// svelte graph asks for ~260 modules and pays a few thousand stats; on Windows
// one stat through a long path costs tens of microseconds, which added up to
// 250 ms of a 400 ms run. The answer cannot change inside one job, so it is
// memoised and cleared when the job starts.

thread_local! {
    static STATS: std::cell::RefCell<HashMap<(PathBuf, bool), bool>> =
        std::cell::RefCell::new(HashMap::new());
}

/// Drop the memoised metadata; one job must not trust the job before it.
pub fn clear_probes() {
    STATS.with(|c| c.borrow_mut().clear());
    RESOLVE_HITS.store(0, std::sync::atomic::Ordering::Relaxed);
    RESOLVE_MISSES.store(0, std::sync::atomic::Ordering::Relaxed);
}

/// How the resolve cache did on the job that just ran. Printed under
/// AETOX_TIMING next to the resolve cost: a cache that never hits is the same
/// number as no cache, and the only way to tell them apart is to count.
pub static RESOLVE_HITS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static RESOLVE_MISSES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn stat_cached(p: &Path, dir: bool) -> bool {
    STATS.with(|c| {
        let mut c = c.borrow_mut();
        if let Some(v) = c.get(&(p.to_path_buf(), dir)) {
            return *v;
        }
        let v = if dir { p.is_dir() } else { p.is_file() };
        c.insert((p.to_path_buf(), dir), v);
        v
    })
}

pub fn is_file_c<P: AsRef<Path>>(p: P) -> bool {
    stat_cached(p.as_ref(), false)
}

pub fn is_dir_c<P: AsRef<Path>>(p: P) -> bool {
    stat_cached(p.as_ref(), true)
}

// ---- package.json --------------------------------------------------------

/// Parsed package.json for a directory, cached for the life of the process.
fn pkg_json(dir: &Path) -> Option<Value> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Option<Value>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let path = dir.join("package.json");
    if let Ok(g) = cache.lock() {
        if let Some(v) = g.get(&path) {
            return v.clone();
        }
    }
    let val = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok());
    if let Ok(mut g) = cache.lock() {
        g.insert(path, val.clone());
    }
    val
}

/// Files the resolver reached through an `import`-side field (`exports`
/// conditions, or `"module"`). A package that keeps `"type": "commonjs"`
/// (or none) and still ships its ESM build through `module` — fflate,
/// html-encoding-sniffer, @testing-library/dom, @dimforge/rapier3d-compat —
/// would otherwise be wrapped in the CommonJS wrapper and die on its first
/// `export` with `Unexpected token 'export'`. The file's own syntax is the
/// truth; the package.json type only decides the default entry.
pub fn mark_esm(p: &Path) {
    static E: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    let set = E.get_or_init(|| Mutex::new(HashSet::new()));
    if let Ok(mut g) = set.lock() {
        g.insert(p.to_path_buf());
    }
}

fn known_esm(p: &Path) -> bool {
    static E: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    let set = E.get_or_init(|| Mutex::new(HashSet::new()));
    set.lock().map(|g| g.contains(p)).unwrap_or(false)
}

/// `.mjs`/`.ts` are ESM, `.cjs` is CJS; a `.js` follows the nearest
/// package.json `type` (`module` -> ESM, anything else -> CJS). With no
/// package.json in sight, a file under node_modules is CJS as Node says, and
/// a file of the project itself keeps the ESM behaviour of this runtime.
pub fn format_of(abs: &Path) -> Format {
    if known_esm(abs) {
        return Format::Esm;
    }
    let ext = abs
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "mjs" | "ts" | "mts" => return Format::Esm,
        "cjs" => return Format::Cjs,
        _ => {}
    }
    let mut d = abs.parent();
    while let Some(dir) = d {
        if dir
            .file_name()
            .map(|n| n == "node_modules")
            .unwrap_or(false)
        {
            break;
        }
        if let Some(v) = pkg_json(dir) {
            return match v.get("type").and_then(|t| t.as_str()) {
                Some("module") => Format::Esm,
                _ => Format::Cjs,
            };
        }
        d = dir.parent();
    }
    if abs.components().any(|c| c.as_os_str() == "node_modules") {
        Format::Cjs
    } else {
        Format::Esm
    }
}

/// `@scope/name/sub/path` -> (`@scope/name`, `sub/path`); `name/sub` -> (`name`, `sub`).
fn split_spec(spec: &str) -> (&str, &str) {
    let want = if spec.starts_with('@') { 2 } else { 1 };
    let mut seen = 0;
    for (i, c) in spec.char_indices() {
        if c == '/' {
            seen += 1;
            if seen == want {
                return (&spec[..i], &spec[i + 1..]);
            }
        }
    }
    (spec, "")
}

// ---- exports -------------------------------------------------------------

fn resolve_target(dir: &Path, rel: &str) -> Option<PathBuf> {
    let rel = rel.trim_start_matches("./");
    probe_file(&dir.join(rel))
}

/// Replace `*` in every string of an exports value with the matched tail.
fn star_subst(v: &Value, tail: &str) -> Value {
    match v {
        Value::String(s) => Value::String(s.replace('*', tail)),
        Value::Array(a) => Value::Array(a.iter().map(|x| star_subst(x, tail)).collect()),
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, x)| (k.clone(), star_subst(x, tail)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Pick a target out of a package.json `exports` value. Subpaths first, then
/// the conditions a browserless ESM loader honours: `import`, then `default`,
/// then `node`. `require`, `browser` and `types` are skipped. An array is a
/// list of fallbacks, so the first entry that lands on a real ES module wins.
fn pick_export(dir: &Path, v: &Value, sub: &str) -> Option<PathBuf> {
    match v {
        Value::String(s) => resolve_target(dir, s),
        Value::Array(items) => {
            let mut first = None;
            for it in items {
                if let Some(p) = pick_export(dir, it, sub) {
                    if format_of(&p) == Format::Esm {
                        return Some(p);
                    }
                    first.get_or_insert(p);
                }
            }
            first
        }
        Value::Object(map) => {
            let all_subpaths = !map.is_empty() && map.keys().all(|k| k.starts_with('.'));
            if all_subpaths {
                let want = if sub.is_empty() { "." } else { sub };
                if let Some(t) = map.get(want) {
                    return pick_export(dir, t, "");
                }
                let mut best: Option<(&str, &str)> = None;
                for k in map.keys() {
                    if let Some(prefix) = k.strip_suffix('*') {
                        if let Some(tail) = want.strip_prefix(prefix) {
                            if best.map(|(bk, _)| bk.len() < k.len()).unwrap_or(true) {
                                best = Some((k.as_str(), tail));
                            }
                        }
                    }
                }
                if let Some((k, tail)) = best {
                    if let Some(t) = map.get(k) {
                        return pick_export(dir, &star_subst(t, tail), "");
                    }
                }
                return None;
            }
            // head's rule for a conditional object: `import` then `default`.
            // `node` only ever fires when neither exists, never before them.
            // `require`, `types`, `browser`, `worker`, `svelte-custom-renderer`
            // are never read.
            for want in ["import", "default", "node"] {
                if let Some(t) = map.get(want) {
                    if let Some(p) = pick_export(dir, t, "") {
                        return Some(p);
                    }
                }
            }
            None
        }
        _ => None,
    }
}

/// Nearest package.json directory above a file, stopping at node_modules.
fn package_scope(file: &Path) -> Option<PathBuf> {
    let mut d = file.parent();
    while let Some(dir) = d {
        if dir
            .file_name()
            .map(|n| n == "node_modules")
            .unwrap_or(false)
        {
            break;
        }
        if is_file_c(dir.join("package.json")) {
            return Some(dir.to_path_buf());
        }
        d = dir.parent();
    }
    None
}

/// Resolve a `#` specifier through a package.json `imports` map.
fn pick_imports(dir: &Path, v: &Value, key: &str) -> Option<PathBuf> {
    let map = v.as_object()?;
    if let Some(t) = map.get(key) {
        return pick_export(dir, t, "");
    }
    let mut best: Option<(&str, &str)> = None;
    for k in map.keys() {
        if let Some(prefix) = k.strip_suffix('*') {
            if let Some(tail) = key.strip_prefix(prefix) {
                if best.map(|(bk, _)| bk.len() < k.len()).unwrap_or(true) {
                    best = Some((k.as_str(), tail));
                }
            }
        }
    }
    let (k, tail) = best?;
    pick_export(dir, &star_subst(map.get(k)?, tail), "")
}

/// Resolve a subpath inside one package directory.
fn pkg_dir_entry(dir: &Path, sub: &str) -> Option<PathBuf> {
    let pj = pkg_json(dir);
    let mut exported = false;
    if let Some(v) = &pj {
        if let Some(exports) = v.get("exports") {
            exported = true;
            let want = if sub.is_empty() {
                String::new()
            } else {
                format!("./{}", sub)
            };
            if let Some(f) = pick_export(dir, exports, &want) {
                mark_esm(&f);
                return Some(f);
            }
        }
        if sub.is_empty() {
            // `main` before `module`: Node has no `module` field at all, so a
            // package that ships an ESM build beside a CommonJS one is loaded
            // through `main` by Node and through `module` by bundlers. Taking
            // `module` first made punycode, fflate, html-encoding-sniffer and
            // @testing-library/dom fail on `Unexpected token 'export'` — files
            // Node never reads. `module` stays as the fallback for a package
            // with no `main`, and only then is the file marked ESM.
            for key in ["main", "module"] {
                if let Some(s) = v.get(key).and_then(|x| x.as_str()) {
                    let hit = resolve_target(dir, s).or_else(|| {
                        let alt = dir.join(s.trim_start_matches("./")).join("index.js");
                        if is_file_c(&alt) {
                            Some(normalize(&alt))
                        } else {
                            None
                        }
                    });
                    if let Some(f) = hit {
                        if key == "module" {
                            mark_esm(&f);
                        }
                        return Some(f);
                    }
                }
            }
        }
    }
    if exported && !sub.is_empty() {
        // exports existed and did not map this subpath: let the caller keep
        // walking, rather than guessing at a file layout Node would refuse.
        return None;
    }
    if sub.is_empty() {
        for i in ["index.mjs", "index.js", "index.ts"] {
            let q = dir.join(i);
            if is_file_c(&q) {
                return Some(normalize(&q));
            }
        }
    }
    probe_file(&dir.join(sub))
}

fn package_in(modules_dir: &Path, spec: &str) -> Option<PathBuf> {
    let (name, sub) = split_spec(spec);
    let dir = modules_dir.join(name);
    if !is_dir_c(&dir) {
        return None;
    }
    pkg_dir_entry(&dir, sub)
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct ResolveKey {
    importer: Option<PathBuf>,
    spec: String,
    cwd: PathBuf,
    store: PathBuf,
}

/// Bumped by every call that can change what a path resolves to. A cache hit
/// is trusted only while this generation is the one it was written under, so
/// the per-job stat disappears for jobs that only read — and a job that writes
/// makes every later hit re-stat instead of pointing at a file that moved.
pub static FS_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub fn fs_changed() {
    FS_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

fn resolve_cache() -> &'static Mutex<HashMap<ResolveKey, (PathBuf, u64)>> {
    static C: OnceLock<Mutex<HashMap<ResolveKey, (PathBuf, u64)>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The answer for one specifier, cached for the life of the host process.
///
/// The walk is what a per-file number is made of: 14.8 modules a file, each
/// one re-statting the same node_modules chain, is 11.6 ms of a 21.5 ms file
/// (`docs/RUN-02.md` §5, T1). The cache is positive-only and keyed by
/// everything the answer depends on: the importer, the specifier, the job's
/// cwd and the store. A hit is still checked against the *job's own* metadata
/// memo (`is_file_c`, cleared at job start), so a job that deleted a package
/// sees a miss and walks again — the memo that must not survive a job still
/// does not.
pub fn resolve(
    spec: &str,
    importer: Option<&Path>,
    cwd: &Path,
    store: &Path,
) -> Result<Resolved, String> {
    // builtins, bare or node:-prefixed
    let bare = spec.strip_prefix("node:").unwrap_or(spec);
    if BUILTINS.contains(&bare) {
        return Ok(Resolved::Builtin(
            BUILTINS.iter().find(|b| **b == bare).unwrap(),
        ));
    }
    if let Some(msg) = unimplemented(spec) {
        return Err(msg);
    }
    // The importer's *directory*, not the file: node_modules is walked from
    // the directory, so two files in one folder ask the same question and were
    // paying for the same walk twice. Keyed by file (the first version) the
    // cache never hit across the 227 files of corpus A.
    let key = ResolveKey {
        importer: importer
            .and_then(|p| p.parent())
            .map(|d| d.to_path_buf())
            .or_else(|| Some(cwd.to_path_buf())),
        spec: spec.to_string(),
        cwd: cwd.to_path_buf(),
        store: store.to_path_buf(),
    };
    let gen = FS_GEN.load(std::sync::atomic::Ordering::Relaxed);
    if let Ok(g) = resolve_cache().lock() {
        if let Some((hit, hit_gen)) = g.get(&key) {
            // Same generation: nothing has written since this answer was
            // found, so the filesystem still says what it said then.
            if *hit_gen == gen || is_file_c(hit) {
                RESOLVE_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                return Ok(Resolved::File(hit.clone()));
            }
        }
    }
    RESOLVE_MISSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let out = resolve_uncached(spec, importer, cwd, store);
    if let Ok(Resolved::File(p)) = &out {
        if let Ok(mut g) = resolve_cache().lock() {
            g.insert(key, (p.clone(), gen));
        }
    }
    out
}

fn resolve_uncached(
    spec: &str,
    importer: Option<&Path>,
    cwd: &Path,
    store: &Path,
) -> Result<Resolved, String> {
    // builtins, bare or node:-prefixed
    // a `#` specifier belongs to the nearest package.json `imports` map
    if spec.starts_with('#') {
        let scope = importer.and_then(package_scope);
        if let Some(dir) = scope {
            if let Some(v) = pkg_json(&dir) {
                if let Some(imports) = v.get("imports") {
                    if let Some(f) = pick_imports(&dir, imports, spec) {
                        return Ok(Resolved::File(f));
                    }
                }
            }
        }
        return Err(format!("Cannot find module '{}'", spec));
    }
    let is_rel = spec.starts_with("./") || spec.starts_with("../") || spec == "." || spec == "..";
    let is_abs = spec.starts_with('/') || is_drive_abs(spec);
    // the entry (no importer) is always a path, resolved against the job's cwd
    if is_rel || is_abs || importer.is_none() {
        let base = if is_abs {
            PathBuf::from(spec)
        } else {
            match importer.and_then(|p| p.parent()) {
                Some(d) => d.join(spec),
                None => cwd.join(spec),
            }
        };
        let base = normalize(&base);
        match probe_file(&base) {
            Some(f) => return Ok(Resolved::File(f)),
            None => {
                return Err(format!(
                    "Cannot find module '{}' imported from {}",
                    spec,
                    importer
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| cwd.display().to_string())
                ))
            }
        }
    }
    // a bare specifier: node_modules up from the importer, then the project's
    // own node_modules, then the package store, then the Node golden tree.
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(imp) = importer {
        let mut dir = imp.parent();
        while let Some(d) = dir {
            dirs.push(d.join("node_modules"));
            dir = d.parent();
        }
    }
    dirs.push(cwd.join("node_modules"));
    dirs.push(store.join("node_modules"));
    dirs.push(cwd.join(".aetox-rt").join("node-svelte").join("node_modules"));
    for d in dirs {
        if let Some(f) = package_in(&d, spec) {
            return Ok(Resolved::File(f));
        }
    }
    Err(format!("Cannot find module '{}'", spec))
}

// ---- CommonJS require ----------------------------------------------------

/// A CJS require probe: exact file, `.js`, `.json`, then a directory index.
fn probe_cjs(p: &Path) -> Option<PathBuf> {
    if is_file_c(p) {
        return Some(normalize(p));
    }
    let has_ext = p
        .extension()
        .map(|e| {
            matches!(
                e.to_string_lossy().as_ref(),
                "js" | "json" | "node" | "cjs" | "mjs" | "ts" | "css" | "wasm"
            )
        })
        .unwrap_or(false);
    if !has_ext {
        // `./polyfills/array.from` is a file name with a dot in it, not an
        // `array` file of type `from`: the CommonJS probe has the same rule
        // as the ESM one, or @testing-library/dom cannot load its polyfills.
        let extra = if p.extension().is_some() {
            vec![
                PathBuf::from(format!("{}.js", p.display())),
                PathBuf::from(format!("{}.json", p.display())),
            ]
        } else {
            vec![p.with_extension("js"), p.with_extension("json")]
        };
        for q in extra {
            if is_file_c(&q) {
                return Some(normalize(&q));
            }
        }
    }
    if is_dir_c(p) {
        for i in ["index.js", "index.json"] {
            let q = p.join(i);
            if is_file_c(&q) {
                return Some(normalize(&q));
            }
        }
    }
    None
}

fn cjs_package(modules_dir: &Path, spec: &str) -> Option<PathBuf> {
    let (name, sub) = split_spec(spec);
    let dir = modules_dir.join(name);
    if !is_dir_c(&dir) {
        return None;
    }
    if !sub.is_empty() {
        return probe_cjs(&dir.join(sub));
    }
    if let Some(v) = pkg_json(&dir) {
        if let Some(s) = v.get("main").and_then(|x| x.as_str()) {
            if let Some(f) = probe_cjs(&dir.join(s.trim_start_matches("./"))) {
                return Some(f);
            }
        }
    }
    probe_cjs(&dir)
}

/// Node's `require` resolution: relative and absolute paths first, then
/// node_modules up from the requiring directory, the project, the store and
/// the Node golden tree. No `module` field here, exactly as Node does it.
pub fn resolve_cjs(spec: &str, from_dir: &Path, cwd: &Path, store: &Path) -> Option<PathBuf> {
    let is_rel =
        spec.starts_with("./") || spec.starts_with("../") || spec == "." || spec == "..";
    let is_abs = spec.starts_with('/') || is_drive_abs(spec);
    if is_rel || is_abs {
        let base = if is_abs {
            PathBuf::from(spec)
        } else {
            from_dir.join(spec)
        };
        return probe_cjs(&normalize(&base));
    }
    if spec.starts_with("node:") || BUILTINS.contains(&spec) {
        return None;
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut d = Some(from_dir);
    while let Some(x) = d {
        dirs.push(x.join("node_modules"));
        d = x.parent();
    }
    dirs.push(cwd.join("node_modules"));
    dirs.push(store.join("node_modules"));
    dirs.push(cwd.join(".aetox-rt").join("node-svelte").join("node_modules"));
    for m in dirs {
        if let Some(f) = cjs_package(&m, spec) {
            return Some(f);
        }
    }
    None
}

/// Absolute path -> the name a stack trace should show for it.
pub fn display_name(abs: &Path, cwd: &Path, entry_spelling: Option<&str>, is_entry: bool) -> String {
    if is_entry {
        if let Some(s) = entry_spelling {
            return s.to_string();
        }
    }
    match abs.strip_prefix(cwd) {
        Ok(rel) => rel.to_string_lossy().replace('\\', "/"),
        Err(_) => abs.to_string_lossy().replace('\\', "/"),
    }
}
