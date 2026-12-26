//! Test and program bundles: one entry (`BuildEntry`, `BuildProgram`), a
//! batch of test files in one esbuild call (`BuildEntries`), and the setup
//! wrapper `TestEntry`.

use super::loaders::esbuild_conditions;
use super::mocks::{
    arm_resets, build_epochs, entry_mocks, entry_test_files, live_plugin, live_targets, mock_plugin, probe_mocks,
    mocks_in, scan_mocks, test_entry_files, test_source_plugin,
};
use super::sidecar::{self, BuildOptions, OutputFile, Plugin};
use super::{
    asset_loaders, bundle_defines, defines_for, dir, from_slash, glob_plugin, is_abs, join, katex_plugin, metafile,
    program_loaders, read_config, read_string, resolve_plugin, store_node_modules, svelte, to_slash, LoaderPlugin,
    Options, SvelteCache,
};
use crate::cli::go_quote;
use sha2::{Digest, Sha256};
use regex::Regex;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, SystemTime};

static BUILD_SEQ: AtomicU64 = AtomicU64::new(0);
static ENTRY_ESBUILD_NS: AtomicU64 = AtomicU64::new(0);
static ENTRY_EPOCHS_NS: AtomicU64 = AtomicU64::new(0);
static ENTRY_WRITE_NS: AtomicU64 = AtomicU64::new(0);
static ENTRY_TOTAL_NS: AtomicU64 = AtomicU64::new(0);
static ENTRY_N: AtomicU64 = AtomicU64::new(0);

struct Stopwatch {
    start: std::time::Instant,
    slot: &'static AtomicU64,
}

impl Stopwatch {
    fn new(slot: &'static AtomicU64) -> Self {
        Self { start: std::time::Instant::now(), slot }
    }
}

impl Drop for Stopwatch {
    fn drop(&mut self) {
        self.slot.fetch_add(self.start.elapsed().as_nanos() as u64, Ordering::Relaxed);
    }
}

struct CallGuard(std::time::Instant);

impl Drop for CallGuard {
    fn drop(&mut self) {
        ENTRY_TOTAL_NS.fetch_add(self.0.elapsed().as_nanos() as u64, Ordering::Relaxed);
        ENTRY_N.fetch_add(1, Ordering::Relaxed);
    }
}

pub fn stats_line() -> String {
    format!(
        "timing entry-batch esbuild_ms={} epochs_ms={} write_ms={} total_ms={} n_chunks={}",
        ENTRY_ESBUILD_NS.load(Ordering::Relaxed) / 1_000_000,
        ENTRY_EPOCHS_NS.load(Ordering::Relaxed) / 1_000_000,
        ENTRY_WRITE_NS.load(Ordering::Relaxed) / 1_000_000,
        ENTRY_TOTAL_NS.load(Ordering::Relaxed) / 1_000_000,
        ENTRY_N.load(Ordering::Relaxed),
    )
}
const SCRATCH_TTL: Duration = Duration::from_secs(60);

pub fn is_runtime_module(spec: &str) -> bool {
    spec == "vitest" || spec.starts_with("node:")
}

struct Setup {
    root: String,
    store: String,
    cache: Arc<SvelteCache>,
}

fn setup(opt: &Options) -> Setup {
    let root = crate::cli::abs_string(&opt.root);
    let store = if opt.store.is_empty() { root.clone() } else { opt.store.clone() };
    let cache = opt
        .cache
        .clone()
        .unwrap_or_else(|| Arc::new(SvelteCache::new(&root, &store, &opt.rtd).with_service(&opt.service)));
    Setup { root, store, cache }
}

fn log_override() -> BTreeMap<String, String> {
    BTreeMap::from([("import-is-undefined".to_string(), "silent".to_string())])
}

/// `process.env.NODE_ENV` is a constant in a test bundle, so that a package brings
/// one of its two builds and not both. A test that names it means to change it
/// (`vi.stubEnv('NODE_ENV', …)`), and there it is read when the code runs.
fn defines(cache: &SvelteCache, test: &super::TestConfig, files: &std::collections::BTreeSet<String>) -> BTreeMap<String, String> {
    let mut d = defines_for(cache);
    if cache.dev() && files.iter().any(|f| read_string(f).is_ok_and(|s| s.contains("NODE_ENV"))) {
        d.insert("process.env.NODE_ENV".into(), "globalThis.process.env.NODE_ENV".into());
    }
    d.extend(test.define.clone());
    d
}

fn metafile_wanted() -> bool {
    std::env::var("AETOX_METAFILE").map(|v| !v.is_empty()).unwrap_or(false)
}

/// One test file (or a setup wrapper around one) to one ESM bundle for the
/// host; returns the path written, a scratch name beside `out_file`.
pub fn build_entry(opt: &Options, entry: &str, out_file: &str) -> Result<String, String> {
    let s = setup(opt);
    let cfg = read_config(&s.root)?;
    let loaders = Arc::new(
        LoaderPlugin::new(&s.root, &dir(out_file), &s.store, opt.minify, s.cache.dev())
            .with_service(&opt.service)
            .with_dedupe(&cfg.test.dedupe)
            .for_host(),
    );
    let entry_src = read_string(entry)?;
    let mut mocks = mocks_in(entry, &entry_src);
    mocks.extend(entry_mocks(&entry_src));
    let mut bo = BuildOptions {
        abs_working_dir: s.root.clone(),
        bundle: true,
        format: "esm".into(),
        platform: "browser".into(),
        target: "es2022".into(),
        entry_names: "[name]".into(),
        asset_names: "assets/[name]-[hash]".into(),
        public_path: "/".into(),
        loader: asset_loaders(),
        plugins: vec![
            resolve_plugin(&s.root, &cfg.test),
            loaders.bare_plugin(),
            glob_plugin(&s.root, true),
            super::addon_plugin(),
            loaders.plugin(),
            katex_plugin(),
            svelte::svelte_plugin(s.cache.clone(), true),
        ],
        node_paths: vec![store_node_modules(&s.store)],
        external: vec!["vitest".into(), "node:*".into()],
        jsx: super::viteconf::jsx(&s.root).into(),
        define: defines(&s.cache, &cfg.test, &entry_test_files(entry, &entry_src)),
        write: false,
        preserve_symlinks: true,
        metafile: metafile_wanted(),
        log_override: log_override(),
        ..Default::default()
    };
    let files = entry_test_files(entry, &entry_src);
    let live = live_targets(&files);
    s.cache.set_live(&live);
    let probes = probe_mocks(&mocks, &bo, &opt.service);
    let mut ps = vec![live_plugin(&live), test_source_plugin(&files, &s.root, s.cache.dev()), mock_plugin(&mocks, &probes, &super::Finder::new(&s.root, &cfg.test))];
    ps.append(&mut bo.plugins);
    bo.plugins = ps;
    bo.entry_points = vec![entry.to_string()];
    bo.conditions = esbuild_conditions(s.cache.dev());
    bo.outfile = scratch_out(out_file);
    let out = bo.outfile.clone();
    let res = sidecar::build_for(&opt.service, &bo);
    if !res.errors.is_empty() {
        return Err(sidecar::format_messages(&res.errors));
    }
    write_outputs(&res.output_files)?;
    let plugins = bo.plugins.clone();
    build_epochs(&s.root, &files, s.cache.dev(), &bo, &|_, _| plugins.clone(), &opt.service)?;
    if !res.metafile.is_empty() && metafile_wanted() {
        let p = format!("{out}.meta.json");
        std::fs::write(&p, &res.metafile).map_err(|e| crate::cli::io_err_op("open", Path::new(&p), &e))?;
    }
    Ok(out)
}

fn scratch_out(out_file: &str) -> String {
    let e = crate::cli::ext(out_file);
    let b = &out_file[..out_file.len() - e.len()];
    let seq = BUILD_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    let out = format!("{}.aetox-{}-{}{}", b, std::process::id(), seq, e);
    if seq.is_multiple_of(32) {
        sweep_scratch(&dir(out_file), &format!("{}.aetox-", crate::cli::base(b)), &e, SCRATCH_TTL);
    }
    out
}

fn sweep_scratch(d: &str, prefix: &str, e: &str, ttl: Duration) {
    let Ok(ents) = std::fs::read_dir(d) else { return };
    let cutoff = SystemTime::now() - ttl;
    for ent in ents.flatten() {
        let name = ent.file_name().to_string_lossy().into_owned();
        if ent.file_type().map(|t| t.is_dir()).unwrap_or(true) || !name.starts_with(prefix) || crate::cli::ext(&name) != e {
            continue;
        }
        let Ok(m) = ent.metadata().and_then(|m| m.modified()) else { continue };
        if m > cutoff {
            continue;
        }
        let _ = std::fs::remove_file(join(&[d, &name]));
    }
}

/// Many test files in one esbuild call, each behind a one-line wrapper so
/// two files with one base name cannot collide. Returns entry → bundle.
pub fn build_entries(opt: &Options, entries: &[String], out_dir: &str) -> Result<BTreeMap<String, String>, String> {
    let _total = CallGuard(std::time::Instant::now());
    if entries.is_empty() {
        return Ok(BTreeMap::new());
    }
    let s = setup(opt);
    std::fs::create_dir_all(out_dir).map_err(|e| crate::cli::io_err_op("mkdir", Path::new(out_dir), &e))?;
    let cfg = read_config(&s.root)?;
    let loaders = Arc::new(
        LoaderPlugin::new(&s.root, out_dir, &s.store, opt.minify, s.cache.dev())
            .with_service(&opt.service)
            .with_dedupe(&cfg.test.dedupe)
            .for_host(),
    );
    let wrap_dir = join(&[out_dir, ".aetox-entries"]);
    std::fs::create_dir_all(&wrap_dir).map_err(|e| crate::cli::io_err_op("mkdir", Path::new(&wrap_dir), &e))?;
    let mut by_wrapper: BTreeMap<String, String> = BTreeMap::new();
    let mut points = Vec::with_capacity(entries.len());
    for e in entries {
        let key = to_slash(&crate::cli::abs_string(e));
        let sum = Sha256::digest(key.as_bytes());
        let w = join(&[&wrap_dir, &format!("entry-{}.mjs", crate::cli::npmfetch::hex(&sum[..8]))]);
        if let Some(prev) = by_wrapper.get(&to_slash(&w)) {
            if prev != e {
                return Err(format!("entries {} and {} want one output name", go_quote(prev), go_quote(e)));
            }
        }
        by_wrapper.insert(to_slash(&w), e.clone());
        std::fs::write(&w, format!("import {}\n", go_quote(&key))).map_err(|er| crate::cli::io_err_op("open", Path::new(&w), &er))?;
        points.push(w);
    }
    let test_files = test_entry_files(entries);
    let live = live_targets(&test_files);
    s.cache.set_live(&live);
    let batch = BuildOptions {
        abs_working_dir: s.root.clone(),
        entry_points: points,
        outdir: out_dir.to_string(),
        out_extension: BTreeMap::from([(".js".to_string(), ".mjs".to_string())]),
        bundle: true,
        format: "esm".into(),
        splitting: std::env::var("AETOX_SPLITTING").map(|v| !v.is_empty()).unwrap_or(false),
        conditions: esbuild_conditions(s.cache.dev()),
        chunk_names: "chunk-[hash]".into(),
        platform: "browser".into(),
        target: "es2022".into(),
        entry_names: "[name]".into(),
        asset_names: "assets/[name]-[hash]".into(),
        metafile: true,
        loader: asset_loaders(),
        plugins: vec![
            live_plugin(&live),
            test_source_plugin(&test_files, &s.root, s.cache.dev()),
            resolve_plugin(&s.root, &cfg.test),
            loaders.bare_plugin(),
            glob_plugin(&s.root, true),
            super::addon_plugin(),
            loaders.plugin(),
            katex_plugin(),
            svelte::svelte_plugin(s.cache.clone(), true),
        ],
        node_paths: vec![store_node_modules(&s.store)],
        external: vec!["vitest".into(), "node:*".into()],
        jsx: super::viteconf::jsx(&s.root).into(),
        define: defines(&s.cache, &cfg.test, &test_files),
        write: false,
        preserve_symlinks: true,
        log_override: log_override(),
        ..Default::default()
    };
    let res = {
        let _t = Stopwatch::new(&ENTRY_ESBUILD_NS);
        sidecar::build_for(&opt.service, &batch)
    };
    if !res.errors.is_empty() {
        return Err(sidecar::format_messages(&res.errors));
    }
    let epoch_plugins = |f: &str, src: &str| -> Vec<Plugin> {
        let mocks = mocks_in(f, src);
        let mut ps = batch.plugins.clone();
        if !mocks.is_empty() {
            ps.insert(0, mock_plugin(&mocks, &probe_mocks(&mocks, &batch, &opt.service), &super::Finder::new(&s.root, &cfg.test)));
        }
        ps
    };
    {
        let _t = Stopwatch::new(&ENTRY_EPOCHS_NS);
        build_epochs(&s.root, &test_files, s.cache.dev(), &batch, &epoch_plugins, &opt.service)?;
    }
    let _t_write = Stopwatch::new(&ENTRY_WRITE_NS);
    write_outputs(&res.output_files)?;
    let meta = metafile(&res.metafile)?;
    let mut out = BTreeMap::new();
    for (path, o) in &meta.outputs {
        if o.entry_point.is_empty() || path.ends_with(".css") || path.ends_with(".map") {
            continue;
        }
        let abs = if is_abs(&o.entry_point) { o.entry_point.clone() } else { join(&[&s.root, &from_slash(&o.entry_point)]) };
        let Some(key) = by_wrapper.get(&to_slash(&abs)) else { continue };
        let written = if is_abs(path) { path.clone() } else { join(&[&s.root, &from_slash(path)]) };
        out.insert(key.clone(), written);
    }
    Ok(out)
}

/// esbuild leaves a `require` it cannot follow (one of node's modules in a CommonJS
/// package, a name put together at run time) to a `require` that a module does not
/// have. On the first line, so that no line moves.
pub fn with_require(mut body: Vec<u8>) -> Vec<u8> {
    const CALLS: &[u8] = b"var __require = ";
    if body.windows(CALLS.len()).any(|w| w == CALLS) {
        body.splice(0..0, *b"const require = globalThis.__aetoxRequire; ");
    }
    body
}

/// Two files with a class of one name are one scope in a bundle, and esbuild calls the
/// second `Name2` (or `_Name`, where the class speaks of itself). Each is told the name
/// it was written with, which is what `error.name`, a DI container and a test go by.
/// esbuild's own `--keep-names` does it to every function too, and then the text of one
/// (`fn.toString()`, run in a page) calls a helper the page does not have.
fn own_names(body: Vec<u8>) -> Vec<u8> {
    static CLASS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^([ \t]*)(?:(?:var|let|const) )?(?:([A-Za-z_$][\w$]*) = )?(?:[A-Za-z_$][\w$]* = )?class(?: ([A-Za-z_$][\w$]*))?( extends [^\n{]+)? \{(\r?$|\})").unwrap()
    });
    let Ok(text) = String::from_utf8(body) else { return Vec::new() };
    if !text.contains("class") {
        return text.into_bytes();
    }
    // Every name the bundle declares, by itself or in a list (`var base, Thing;`), read
    // once and only where a class has a number after its name: a bundle is megabytes.
    static DECLARED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^[ \t]*(?:(?:var|let|const|class|(?:async )?function)[ \t]([^=(\n{]*)|import[ \t]([^\n]*))").unwrap());
    let names = std::cell::OnceCell::new();
    let declared = |name: &str| {
        names
            .get_or_init(|| -> std::collections::HashSet<&str> {
                DECLARED
                    .captures_iter(&text)
                    .filter_map(|c| c.get(1).or_else(|| c.get(2)))
                    .flat_map(|m| m.as_str().split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')))
                    .collect()
            })
            .contains(name)
    };
    let out = CLASS.replace_all(&text, |c: &regex::Captures| {
        let whole = c[0].to_string();
        let Some(bound) = c.get(2).or(c.get(3)).map(|m| m.as_str()) else { return whole };
        let says = c.get(3).map_or(bound, |m| m.as_str());
        let base = bound.trim_end_matches(|d: char| d.is_ascii_digit());
        let wrote = if base.len() < bound.len() && !base.is_empty() && declared(base) { base } else { bound };
        if says == wrote {
            return whole;
        }
        let end = whole.len() - c[5].len();
        format!("{} static {{ Object.defineProperty(this, \"name\", {{ value: \"{wrote}\", configurable: true }}); }}{}", &whole[..end], &c[5])
    });
    out.into_owned().into_bytes()
}

fn write_outputs(files: &[OutputFile]) -> Result<(), String> {
    for f in files {
        if f.path.is_empty() {
            continue;
        }
        let body = own_names(with_require(arm_resets(&f.contents).map_err(|e| format!("{}: {}", f.path, e))?));
        std::fs::create_dir_all(dir(&f.path)).map_err(|e| crate::cli::io_err_op("mkdir", Path::new(&dir(&f.path)), &e))?;
        std::fs::write(&f.path, body).map_err(|e| crate::cli::io_err_op("open", Path::new(&f.path), &e))?;
    }
    Ok(())
}

/// A program for the host (`compile`, `run` of a project): node platform,
/// assets inlined as data URLs, written to `out_file`.
pub fn build_program(opt: &Options, entry: &str, out_file: &str) -> Result<String, String> {
    let s = setup(opt);
    let loaders = Arc::new(
        LoaderPlugin::new(&s.root, &dir(out_file), &s.store, opt.minify, s.cache.dev()).with_service(&opt.service),
    );
    let cfg = read_config(&s.root)?;
    let entry_src = read_string(entry)?;
    let mut mocks = mocks_in(entry, &entry_src);
    mocks.extend(entry_mocks(&entry_src));
    let mut bo = BuildOptions {
        abs_working_dir: s.root.clone(),
        bundle: true,
        format: "esm".into(),
        platform: "node".into(),
        target: "es2022".into(),
        entry_names: "[name]".into(),
        asset_names: "assets/[name]-[hash]".into(),
        loader: program_loaders(),
        plugins: vec![
            resolve_plugin(&s.root, &cfg.test),
            loaders.bare_plugin(),
            glob_plugin(&s.root, false),
            katex_plugin(),
            svelte::svelte_plugin(s.cache.clone(), false),
        ],
        node_paths: vec![store_node_modules(&s.store)],
        external: vec!["vitest".into(), "test".into(), "test/reporters".into(), "node:*".into()],
        define: bundle_defines(),
        write: true,
        preserve_symlinks: true,
        log_override: log_override(),
        ..Default::default()
    };
    let probes = probe_mocks(&mocks, &bo, &opt.service);
    bo.plugins.insert(0, mock_plugin(&mocks, &probes, &super::Finder::new(&s.root, &cfg.test)));
    bo.entry_points = vec![entry.to_string()];
    bo.outfile = out_file.to_string();
    let res = sidecar::build_for(&opt.service, &bo);
    if !res.errors.is_empty() {
        return Err(sidecar::format_messages(&res.errors));
    }
    Ok(out_file.to_string())
}

/// The setup files then the test, as one wrapper module; the test itself
/// when there is no setup.
pub fn test_entry(root: &str, d: &str, test: &str, setup: &[String], seq: i64) -> Result<String, String> {
    if setup.is_empty() {
        return Ok(test.to_string());
    }
    let mut b = String::new();
    for f in setup {
        let p = if is_abs(f) { f.clone() } else { join(&[root, f]) };
        b.push_str(&format!("import {}\n", go_quote(&to_slash(&p))));
    }
    b.push_str(&format!("import {}\n", go_quote(&to_slash(test))));
    let call = BUILD_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    let out = join(&[d, &format!("entry-{}-{}-{}.mjs", seq, std::process::id(), call)]);
    std::fs::write(&out, b).map_err(|e| crate::cli::io_err_op("open", Path::new(&out), &e))?;
    if call.is_multiple_of(64) {
        sweep_scratch(d, "entry-", ".mjs", Duration::from_secs(3600));
    }
    Ok(out)
}

/// Whether the source holds a `vi.mock` call (the batch build cannot take
/// those; they build alone).
pub fn has_mocks(src: &str) -> bool {
    !scan_mocks(src).is_empty()
}

