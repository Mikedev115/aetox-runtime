//! Module resolution: builtins, paths, and the answers this runtime gives that
//! Node does not.
//!
//! The algorithm itself — `exports`/`imports` conditions, `main` fields,
//! extension order, the `node_modules` walk, realpath — is `oxc_resolver`'s,
//! called through `resolve.rs` (`docs/PORTING.md`). This file keeps what is
//! ours: the builtin list, the `file:` URL shape `import()` is handed by Vite's
//! config loader, the metadata memo and the answer cache, the ESM/CJS verdict,
//! and the TypeScript extension rules Node has no notion of.

use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Whether a bare `name` is one of node's own modules. `vitest` is in the list for
/// the loader's sake, and `test` is node's only when it is written `node:test`.
pub fn is_node_builtin(name: &str) -> bool {
    BUILTINS.contains(&name) && !matches!(name, "vitest" | "test" | "test/reporters")
}

pub const BUILTINS: [&str; 54] = [
    "fs",
    "fs/promises",
    "path",
    "url",
    "process",
    "buffer",
    "crypto",
    "events",
    "stream",
    // `stream/web` is the module form of the WHATWG streams the prelude already
    // defines as globals; a DOM library imports it by this name (happy-dom's
    // Blob does, at module scope, so the whole library fails without it).
    "stream/web",
    "util",
    "os",
    "tty",
    "readline",
    "repl",
    "perf_hooks",
    "async_hooks",
    "module",
    "assert",
    "querystring",
    "string_decoder",
    "net",
    "http",
    "https",
    // Named so a package that requires it at module scope loads: Vite's
    // bundled http-proxy does, on every start, whether or not a proxy is
    // configured. The module itself answers with stubs (module.rs) that name
    // themselves when used, the way crypto's absent half does.
    "http2",
    "tls",
    "dns",
    "dgram",
    "child_process",
    "zlib",
    "diagnostics_channel",
    "worker_threads",
    "cluster",
    "stream/promises",
    "stream/consumers",
    "v8",
    "console",
    "timers",
    "timers/promises",
    "util/types",
    "vm",
    "vitest",
    // The test runner Node ships in the box, and its reporters: a test file
    // imports them by these two names and nothing else.
    "test",
    "test/reporters",
    // The constants table, RFC 3492, the legacy error domain, and the four
    // names that are a view of a module above rather than a module of their
    // own. Each answers from `js/node/`; none needs a host call.
    "constants",
    "punycode",
    "domain",
    "assert/strict",
    "path/posix",
    "path/win32",
    "dns/promises",
    "readline/promises",
    // No inspector session runs in this host (js/node/inspector.js says why),
    // but the module has to resolve: a file that imports it at module scope is
    // a guarded profiling path, and failing the load would fail the whole file.
    "inspector",
    "inspector/promises",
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
    // The resolver crate memoises file types of its own, and it has the same
    // rule: what a job wrote is not evidence for the job after it.
    crate::resolve::clear_cache();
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

type PkgJson = std::sync::Arc<Option<Value>>;

fn pkg_cache() -> &'static Mutex<HashMap<PathBuf, PkgJson>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, PkgJson>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Parsed package.json for a directory, cached until `new_call`. Shared, not
/// copied: every module of a package asks for the same one.
fn pkg_json(dir: &Path) -> PkgJson {
    if let Ok(g) = pkg_cache().lock() {
        if let Some(v) = g.get(dir) {
            return v.clone();
        }
    }
    let val: PkgJson = std::sync::Arc::new(
        std::fs::read_to_string(dir.join("package.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok()),
    );
    if let Ok(mut g) = pkg_cache().lock() {
        g.insert(dir.to_path_buf(), val.clone());
    }
    val
}

/// A session's call starts: what the last one learned about where a specifier
/// leads and what a `package.json` says is not evidence any more. Between two
/// calls an agent edits, installs and deletes, and none of that passes through
/// this process, so nothing here would hear of it (`FS_GEN` counts only what
/// jobs write). `run`, `test` and `build` keep both for as long as they live:
/// theirs is one look at one tree.
pub fn new_call() {
    if let Ok(mut g) = pkg_cache().lock() {
        g.clear();
    }
    if let Ok(mut g) = resolve_cache().lock() {
        g.clear();
    }
    if let Some(Ok(mut g)) = esm_files().get().map(|s| s.lock()) {
        g.clear();
    }
    SESSION.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// A session is asking: answers are kept with what they rest on (`Proven`).
static SESSION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Where a specifier led, and what the filesystem looked like in the places that
/// decided it. While every one of them looks the same the answer is the same, and
/// looking costs a tenth of resolving: a session asks for its entry and its few
/// packages on every call.
struct Proven {
    path: PathBuf,
    esm: bool,
    rests_on: Vec<(PathBuf, Option<crate::host::FileStamp>)>,
}

fn proven() -> &'static Mutex<HashMap<ResolveKey, Proven>> {
    static P: OnceLock<Mutex<HashMap<ResolveKey, Proven>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(HashMap::new()))
}

fn still_proven(key: &ResolveKey) -> Option<PathBuf> {
    let mut g = proven().lock().ok()?;
    let p = g.get(key)?;
    if p.rests_on.iter().any(|(f, s)| crate::host::file_stamp(f) != *s) {
        g.remove(key);
        return None;
    }
    if p.esm {
        mark_esm(&p.path);
    }
    Some(p.path.clone())
}

fn prove(key: ResolveKey, path: &Path) {
    let from = key.importer.clone().unwrap_or_else(|| key.cwd.clone());
    let Some(places) = decided_by(&key.spec, &from, path) else { return };
    let rests_on: Vec<_> = places.into_iter().map(|p| (crate::host::file_stamp(&p), p)).map(|(s, p)| (p, s)).collect();
    // git's rule for its index: what changed this moment may have changed between
    // the answer and the look, and would then be taken for what was answered.
    if rests_on.iter().any(|(_, s)| s.as_ref().is_some_and(crate::host::stamped_just_now)) {
        return;
    }
    if let Ok(mut g) = proven().lock() {
        if g.len() >= 1 << 14 {
            g.clear();
        }
        g.insert(key, Proven { path: path.to_path_buf(), esm: known_esm(path), rests_on });
    }
}

/// The places whose change could make `spec` lead somewhere else, or `None` when
/// this cannot name them all. A directory's stamp moves when an entry in it
/// comes or goes, which is what probing for an extension or an index asks about.
fn decided_by(spec: &str, from: &Path, path: &Path) -> Option<Vec<PathBuf>> {
    let plain = |p: &Path| p.to_string_lossy().trim_start_matches(r"\\?\").to_string();
    if spec.starts_with('#') || spec.starts_with('/') || is_drive_abs(spec) {
        return None;
    }
    if spec.starts_with('.') || !path.iter().any(|c| c == "node_modules") {
        let base = normalize(&from.join(spec));
        let (dir, asked) = (path.parent()?, base.parent()?);
        // Through a link the answer is somewhere else, and so is what decides it.
        if plain(dir) == plain(asked) {
            // Not the file: what is in it does not say where it is.
            return Some(vec![dir.to_path_buf()]);
        }
        if plain(dir) == plain(&base) {
            return Some(vec![base.join("package.json"), asked.to_path_buf(), base]);
        }
        return None;
    }
    let mut parts = spec.splitn(3, '/');
    let mut name = parts.next()?.to_string();
    if name.starts_with('@') {
        name = format!("{name}/{}", parts.next()?);
    }
    let mut out = Vec::new();
    for d in from.ancestors().filter(|d| d.file_name().is_none_or(|n| n != "node_modules")) {
        // Each nearer directory that has no such package, and the one that does.
        let root = d.join("node_modules").join(&name);
        let found = crate::host::file_stamp(&root).is_some();
        out.push(root.clone());
        if !found {
            continue;
        }
        out.push(root.join("package.json"));
        let mut at = path.parent()?;
        if !plain(path).starts_with(&plain(&root)) {
            // A linked package: the link is above, this is where it leads.
            let real = path.ancestors().skip(1).find(|a| a.join("package.json").is_file())?;
            out.push(real.join("package.json"));
            out.push(real.to_path_buf());
        }
        // Two levels, for `name/dir` that may be `dir.js` or `dir/index.js`.
        for _ in 0..2 {
            out.push(at.to_path_buf());
            at = at.parent()?;
        }
        return Some(out);
    }
    None
}

/// Files the resolver reached through an `import`-side field (`exports`
/// conditions, or `"module"`). A package that keeps `"type": "commonjs"`
/// (or none) and still ships its ESM build through `module` — fflate,
/// html-encoding-sniffer, @testing-library/dom, @dimforge/rapier3d-compat —
/// would otherwise be wrapped in the CommonJS wrapper and die on its first
/// `export` with `Unexpected token 'export'`. The file's own syntax is the
/// truth; the package.json type only decides the default entry.
pub fn mark_esm(p: &Path) {
    let set = esm_files().get_or_init(|| Mutex::new(HashSet::new()));
    if let Ok(mut g) = set.lock() {
        g.insert(p.to_path_buf());
    }
}

/// The one set `mark_esm` writes and `known_esm` reads. Two function-local
/// statics of the same name are two statics, and for a while they were: the
/// mark landed in a set nothing ever read, which is what kept fflate,
/// html-encoding-sniffer, data-urls, whatwg-url and jsdom on the CommonJS
/// wrapper and `Unexpected token 'export'`.
fn esm_files() -> &'static OnceLock<Mutex<HashSet<PathBuf>>> {
    static E: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    &E
}

fn known_esm(p: &Path) -> bool {
    let set = esm_files().get_or_init(|| Mutex::new(HashSet::new()));
    set.lock().map(|g| g.contains(p)).unwrap_or(false)
}

/// What `type` leaves open is decided by the text: CommonJS, unless it holds an
/// `import` or an `export` that CommonJS has no reading for. Node finds out by
/// parsing twice; here a look for the words comes first, and a file that has them
/// at the start of a line is parsed once.
fn by_syntax(abs: &Path) -> Format {
    use oxc_allocator::Allocator;
    use oxc_parser::Parser;
    use oxc_span::SourceType;
    type Seen = Mutex<HashMap<PathBuf, (std::time::SystemTime, bool)>>;
    static SEEN: OnceLock<Seen> = OnceLock::new();
    static WORDS: OnceLock<regex::bytes::Regex> = OnceLock::new();
    if !abs.extension().is_some_and(|e| e == "js" || e == "jsx") {
        return Format::Cjs;
    }
    let as_format = |esm: bool| if esm { Format::Esm } else { Format::Cjs };
    let Ok(at) = std::fs::metadata(abs).and_then(|m| m.modified()) else { return Format::Cjs };
    let seen = SEEN.get_or_init(Default::default);
    if let Some((t, esm)) = seen.lock().unwrap_or_else(|e| e.into_inner()).get(abs) {
        if *t == at {
            return as_format(*esm);
        }
    }
    let words = WORDS.get_or_init(|| {
        regex::bytes::Regex::new(r#"(?m)(?:^|[;}])\s*(?:import\s+[\w$]|import\s*[{*"']|export\s+\w|export\s*[{*]|import\.meta)"#).expect("a constant")
    });
    let esm = std::fs::read(abs).is_ok_and(|b| {
        words.is_match(&b) && {
            let text = String::from_utf8_lossy(&b);
            let a = Allocator::default();
            let p = Parser::new(&a, &text, SourceType::mjs()).parse();
            p.diagnostics.is_empty() && p.module_record.has_module_syntax
        }
    });
    seen.lock().unwrap_or_else(|e| e.into_inner()).insert(abs.to_path_buf(), (at, esm));
    as_format(esm)
}

/// Node's `ESM_FILE_FORMAT` rule — <https://nodejs.org/api/esm.html#esm_file_format>
/// for the algorithm, <https://nodejs.org/api/packages.html#type> for its
/// wording: `.mjs` is an ES module, `.cjs` is CommonJS whatever the package
/// says, and a `.js` follows the nearest package.json `type`, where the search
/// stops at a `node_modules` path segment (`LOOKUP_PACKAGE_SCOPE` answers null
/// there). `"module"` is an ES module; `"commonjs"`, any other value, a missing
/// `type` field, and **no package.json in sight are all CommonJS**.
///
/// That last case is the one this function used to answer the other way: a
/// `.js` of the project itself, with no package.json, was loaded as ESM —
/// "the ESM behaviour of this runtime" — and Node loads that file as
/// CommonJS. `--experimental-detect-module`, default since v22.7, only retries
/// a *failed* CommonJS parse as ESM; it never moves the default.
///
/// `.ts`, `.mts` and `.tsx` are this runtime's own extensions and stay ESM by
/// extension, the rule TypeScript itself uses, before any package.json is
/// read. `known_esm` outranks all of it: a file a resolved `import`-side field
/// proved to be an ES module is one, whatever its package.json says.
pub fn format_of(abs: &Path) -> Format {
    if known_esm(abs) {
        return Format::Esm;
    }
    let ext = abs
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        // A `require` of json never asks; an import gets it as a default export.
        "mjs" | "ts" | "mts" | "tsx" | "json" => return Format::Esm,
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
        if let Some(v) = pkg_json(dir).as_ref() {
            return match v.get("type").and_then(|t| t.as_str()) {
                Some("module") => Format::Esm,
                Some(_) => Format::Cjs,
                None => by_syntax(abs),
            };
        }
        d = dir.parent();
    }
    // No package.json between this file and the `node_modules` boundary (or
    // the root): Node's `packageType` is null, and its next step is
    // `DETECT_MODULE_SYNTAX`.
    by_syntax(abs)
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
/// `file:///D:/x/y.mjs` -> `D:\x\y.mjs`, percent-decoded (a URL escapes what a
/// filename is allowed to contain literally), with the query and fragment
/// dropped. A non-localhost authority is not a path, and answers None.
fn file_url_path(spec: &str) -> Option<PathBuf> {
    let rest = spec.strip_prefix("file://")?;
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
        return None;
    }
    let path = path.split(['?', '#']).next().unwrap_or(path);
    let decoded = percent_decode(path);
    #[cfg(windows)]
    let decoded = {
        let b = decoded.as_bytes();
        if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
            decoded[1..].replace('/', "\\")
        } else {
            decoded.replace('/', "\\")
        }
    };
    Some(PathBuf::from(decoded))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hi = (b[i + 1] as char).to_digit(16);
            let lo = (b[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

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
    // A `file:` URL is a path in Node's ESM loader, not a bare specifier, and
    // `import()` is given one by anything that writes a module out first and
    // imports it by URL — Vite's config loader does exactly that
    // (`loadConfigFromBundledFile`), so without this a project with a
    // vite.config.ts cannot start at all.
    if let Some(p) = file_url_path(spec) {
        return if p.is_file() || p.exists() {
            Ok(Resolved::File(p))
        } else {
            Err(format!("Cannot find module '{}'", spec))
        };
    }
    // A package's own `./file.js`, there under exactly that name: the answer is
    // that file whatever the rest of the rules say (the resolver tries the exact
    // name first), and it is nearly every import inside a package.
    if let Some(p) = importer.and_then(|i| beside_in_package(spec, i)) {
        return Ok(Resolved::File(p));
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
    let session = SESSION.load(std::sync::atomic::Ordering::Relaxed);
    let known = if session { still_proven(&key) } else { None };
    let out = match known {
        Some(p) => Ok(Resolved::File(p)),
        None => {
            RESOLVE_MISSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let out = resolve_uncached(spec, importer, cwd, store);
            if let (true, Ok(Resolved::File(p))) = (session, &out) {
                prove(key.clone(), p);
            }
            out
        }
    };
    if let Ok(Resolved::File(p)) = &out {
        if let Ok(mut g) = resolve_cache().lock() {
            g.insert(key, (p.clone(), gen));
        }
    }
    out
}

fn beside_in_package(spec: &str, importer: &Path) -> Option<PathBuf> {
    if !(spec.starts_with("./") || spec.starts_with("../")) || spec.contains(['?', '#', '%', '\\']) {
        return None;
    }
    if !matches!(Path::new(spec).extension()?.to_str()?, "js" | "mjs" | "cjs") {
        return None;
    }
    if !importer.iter().any(|c| c == "node_modules") {
        return None;
    }
    let p = normalize(&importer.parent()?.join(spec));
    // A link's answer is the file it leads to, which is the resolver's to find.
    crate::host::job().known_plain(&p).then_some(p)
}

fn resolve_uncached(
    spec: &str,
    importer: Option<&Path>,
    cwd: &Path,
    store: &Path,
) -> Result<Resolved, String> {
    // `import.meta.dirname` of the importing file, or the job's cwd when there
    // is no importer (the entry point). The resolver reads directories, not
    // files: two importers in one folder ask one question.
    let from = importer
        .and_then(|p| p.parent())
        .map(|d| d.to_path_buf())
        .unwrap_or_else(|| cwd.to_path_buf());
    // a `#` specifier belongs to the `imports` map of the package.json that
    // owns the importing file
    if spec.starts_with('#') {
        return match crate::resolve::imports(spec, &from) {
            Some(f) => Ok(Resolved::File(f)),
            None => Err(format!("Cannot find module '{}'", spec)),
        };
    }
    let is_rel = spec.starts_with("./") || spec.starts_with("../") || spec == "." || spec == "..";
    let is_abs = spec.starts_with('/') || is_drive_abs(spec);
    // the entry (no importer) is always a path, resolved against the job's cwd
    if is_rel || is_abs || importer.is_none() {
        if let Some(f) = crate::resolve::path(spec, &from, false) {
            return Ok(Resolved::File(f));
        }
        // What neither Node nor the resolver's rules answer, kept from the
        // hand-written probe because a job depends on it: a dot in a file name
        // that is not an extension (`./polyfills/array.from`, `index.esm`),
        // which Node reads as a file and then appends `.js` to. The resolver's
        // `extension_alias` already covers `./x.js` naming a `./x.ts`.
        let base = if is_abs {
            PathBuf::from(spec)
        } else {
            from.join(spec)
        };
        return match probe_file(&normalize(&base)) {
            Some(f) => Ok(Resolved::File(f)),
            None => Err(format!(
                "Cannot find module '{}' imported from {}",
                spec,
                importer
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| cwd.display().to_string())
            )),
        };
    }
    // a bare specifier: the importer's node_modules chain, then the project's
    // own node_modules, then the package store, then the Node golden tree
    // (`resolve::roots`).
    match crate::resolve::bare(spec, &from, cwd, store, false) {
        Some(f) => Ok(Resolved::File(f)),
        None => Err(format!("Cannot find module '{}'", spec)),
    }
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

/// Node's `require` resolution: relative and absolute paths first, then
/// node_modules up from the requiring directory, the project, the store and
/// the Node golden tree. No `module` field here, exactly as Node does it.
pub fn resolve_cjs(spec: &str, from_dir: &Path, cwd: &Path, store: &Path) -> Option<PathBuf> {
    let is_rel =
        spec.starts_with("./") || spec.starts_with("../") || spec == "." || spec == "..";
    let is_abs = spec.starts_with('/') || is_drive_abs(spec);
    if is_rel || is_abs {
        if let Some(f) = crate::resolve::path(spec, from_dir, true) {
            return Some(f);
        }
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
    crate::resolve::bare(spec, from_dir, cwd, store, true)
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

#[cfg(test)]
mod format_tests {
    use super::{format_of, mark_esm, Format};
    use std::fs;
    use std::path::PathBuf;

    /// A scratch tree per test, deleted on drop. `pkg_json` caches by absolute
    /// path for the life of the process, so each test gets a tree of its own.
    struct Tree(PathBuf);

    impl Tree {
        fn new(name: &str) -> Tree {
            let p = std::env::temp_dir().join(format!("aetox-format-{}-{}", name, std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Tree(p)
        }

        fn write(&self, rel: &str, body: &str) -> PathBuf {
            let p = self.0.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, body).unwrap();
            p
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// packages.html#type: "Files with a `.js` extension with no parent
    /// package.json file or where the nearest parent package.json file lacks a
    /// type field ... are loaded as CommonJS." This is the case the project's
    /// own `.js` used to answer the other way.
    #[test]
    fn js_with_no_package_json_is_commonjs() {
        let t = Tree::new("bare");
        let js = t.write("plain.js", "const path = require('node:path');\n");
        assert_eq!(format_of(&js), Format::Cjs);
    }

    #[test]
    fn package_type_module_applies_to_the_whole_package() {
        let t = Tree::new("module");
        t.write("package.json", r#"{"type":"module"}"#);
        let root = t.write("app.js", "export const a = 1;\n");
        let nested = t.write("lib/deep/mod.js", "export const b = 2;\n");
        assert_eq!(format_of(&root), Format::Esm);
        assert_eq!(format_of(&nested), Format::Esm);
    }

    #[test]
    fn commonjs_type_and_a_missing_type_are_commonjs() {
        let t = Tree::new("cjs");
        t.write("package.json", r#"{"type":"commonjs"}"#);
        let explicit = t.write("app.js", "module.exports = 1;\n");
        assert_eq!(format_of(&explicit), Format::Cjs);
        let other = t.write("pkg/package.json", r#"{"name":"pkg"}"#);
        assert!(other.exists());
        let missing = t.write("pkg/sub/app.js", "module.exports = 2;\n");
        assert_eq!(format_of(&missing), Format::Cjs);
    }

    #[test]
    fn extensions_outrank_the_package_type() {
        let t = Tree::new("ext");
        t.write("package.json", r#"{"type":"commonjs"}"#);
        assert_eq!(format_of(&t.write("a.mjs", "export const a = 1;\n")), Format::Esm);
        assert_eq!(format_of(&t.write("b.cjs", "module.exports = 1;\n")), Format::Cjs);
        assert_eq!(format_of(&t.write("c.ts", "export const c: number = 1;\n")), Format::Esm);
        assert_eq!(format_of(&t.write("d.mts", "export const d: number = 1;\n")), Format::Esm);
        assert_eq!(format_of(&t.write("e.tsx", "export const e = 1;\n")), Format::Esm);
    }

    /// LOOKUP_PACKAGE_SCOPE: "If scopeURL ends in a `node_modules` path
    /// segment, return null." A package's own package.json governs it; the
    /// project's `type` above `node_modules` does not.
    #[test]
    fn the_walk_stops_at_a_node_modules_segment() {
        let t = Tree::new("nm");
        t.write("package.json", r#"{"type":"module"}"#);
        let inside = t.write("node_modules/dep/index.js", "module.exports = 1;\n");
        let outside = t.write("src/app.js", "export const a = 1;\n");
        assert_eq!(format_of(&inside), Format::Cjs);
        assert_eq!(format_of(&outside), Format::Esm);
    }

    #[test]
    fn a_mark_outranks_the_package_type() {
        let t = Tree::new("mark");
        t.write("package.json", r#"{"type":"commonjs"}"#);
        let js = t.write("dual.js", "export const a = 1;\n");
        mark_esm(&js);
        assert_eq!(format_of(&js), Format::Esm);
    }
}
