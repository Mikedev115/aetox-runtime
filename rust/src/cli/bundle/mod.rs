//! The bundler: a Vite-shaped project through esbuild (the sidecar), with
//! the plugins the Go bundler had — bare specifiers, `import.meta.glob`,
//! `?raw`/`?url`/`?worker`, KaTeX's fonts, svelte, config resolve rules and,
//! for tests, vitest's mocks, hoisting, live bindings and module epochs.

pub mod entry;
pub mod loaders;
pub mod mocks;
pub mod scopes;
pub mod sidecar;
pub mod svelte;
pub mod viteconf;

use super::{base, dir, ext, go_quote, join, rel, to_slash};
use regex::Regex;
use sidecar::{BuildOptions, LoadResult, Plugin, ResolveResult};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, LazyLock};

pub use loaders::LoaderPlugin;
pub use svelte::SvelteCache;

#[derive(Clone, Default)]
pub struct Options {
    pub root: String,
    pub out_dir: String,
    pub minify: bool,
    pub rtd: String,
    pub store: String,
    pub cache: Option<Arc<SvelteCache>>,
    pub service: Option<sidecar::Service>,
}

#[derive(Clone, Debug, Default)]
pub struct BuildOut {
    pub files: Vec<String>,
    pub ms: i64,
}

pub const TS_RAW: &str = r#"{"compilerOptions":{"verbatimModuleSyntax":true}}"#;

pub fn bundle_defines() -> BTreeMap<String, String> {
    BTreeMap::from([
        ("process.env.NODE_ENV".to_string(), r#""production""#.to_string()),
        (
            "import.meta.env".to_string(),
            r#"{"MODE":"production","DEV":false,"PROD":true,"BASE_URL":"/","SSR":false}"#.to_string(),
        ),
    ])
}

pub fn test_defines() -> BTreeMap<String, String> {
    BTreeMap::from([
        ("process.env.NODE_ENV".to_string(), r#""test""#.to_string()),
        (
            "import.meta.env".to_string(),
            // Kept by the vitest shim, where `vi.stubEnv` can change it.
            "globalThis.__aetoxMetaEnv".to_string(),
        ),
    ])
}

pub fn defines_for(c: &SvelteCache) -> BTreeMap<String, String> {
    if c.dev() {
        test_defines()
    } else {
        bundle_defines()
    }
}

const ASSET_EXTS: [&str; 13] =
    [".png", ".jpg", ".jpeg", ".gif", ".svg", ".ico", ".webp", ".avif", ".woff", ".woff2", ".ttf", ".otf", ".wasm"];

pub fn asset_loaders() -> BTreeMap<String, String> {
    ASSET_EXTS.iter().map(|e| (e.to_string(), "file".to_string())).collect()
}

pub fn program_loaders() -> BTreeMap<String, String> {
    ASSET_EXTS.iter().map(|e| (e.to_string(), "dataurl".to_string())).collect()
}

pub fn is_abs(p: &str) -> bool {
    Path::new(p).is_absolute()
}

pub fn from_slash(p: &str) -> String {
    super::npmfetch::from_slash(p)
}

pub fn is_file(p: &str) -> bool {
    std::fs::metadata(p).map(|m| !m.is_dir()).unwrap_or(false)
}

pub fn is_dir(p: &str) -> bool {
    std::fs::metadata(p).map(|m| m.is_dir()).unwrap_or(false)
}

pub fn read_string(p: &str) -> Result<String, String> {
    std::fs::read(p)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .map_err(|e| super::io_err_op("open", Path::new(p), &e))
}

pub fn store_node_modules(store: &str) -> String {
    join(&[store, ".aetox-rt", "store", "node_modules"])
}

/// `api.Build` errors as one Go error.
fn errors_of(res: &sidecar::BuildResult) -> Option<String> {
    if res.errors.is_empty() {
        None
    } else {
        Some(sidecar::format_messages(&res.errors))
    }
}

#[derive(serde::Deserialize, Default)]
struct MetaOutput {
    #[serde(rename = "entryPoint", default)]
    entry_point: String,
    #[serde(rename = "cssBundle", default)]
    css_bundle: String,
    #[serde(default)]
    exports: Vec<String>,
}

#[derive(serde::Deserialize, Default)]
struct Metafile {
    #[serde(default)]
    inputs: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    outputs: BTreeMap<String, MetaOutput>,
}

fn metafile(s: &str) -> Result<Metafile, String> {
    serde_json::from_str(s).map_err(|e| e.to_string())
}

/// Build bundles a project: every root `.html` page, its module scripts and
/// stylesheets, `public/`, written under the out dir with hashed names.
pub fn build(opt: &Options) -> Result<BuildOut, String> {
    let t0 = std::time::Instant::now();
    let root = super::abs_string(&opt.root);
    let outdir = if is_abs(&opt.out_dir) { opt.out_dir.clone() } else { join(&[&root, &opt.out_dir]) };
    let (pages, entry_points) = read_pages(&root)?;
    if pages.is_empty() {
        return Err(format!("no .html entry at the root of {root}"));
    }
    std::fs::create_dir_all(&outdir).map_err(|e| super::io_err_op("mkdir", Path::new(&outdir), &e))?;
    let store = if opt.store.is_empty() { root.clone() } else { opt.store.clone() };
    let cache = opt
        .cache
        .clone()
        .unwrap_or_else(|| Arc::new(SvelteCache::new(&root, &store, &opt.rtd).with_service(&opt.service)));
    cache.compile_all()?;
    let loaders = Arc::new(
        LoaderPlugin::new(&root, &outdir, &store, opt.minify, cache.dev()).with_service(&opt.service),
    );
    let bo = BuildOptions {
        abs_working_dir: root.clone(),
        entry_points,
        outdir: outdir.clone(),
        bundle: true,
        splitting: true,
        format: "esm".into(),
        platform: "browser".into(),
        target: "es2022".into(),
        minify_whitespace: opt.minify,
        minify_identifiers: opt.minify,
        minify_syntax: opt.minify,
        entry_names: "assets/[name]-[hash]".into(),
        chunk_names: "assets/[name]-[hash]".into(),
        asset_names: "assets/[name]-[hash]".into(),
        public_path: "/".into(),
        loader: asset_loaders(),
        plugins: vec![
            loaders.bare_plugin(),
            glob_plugin(&root, false),
            loaders.plugin(),
            katex_plugin(),
            svelte::svelte_plugin(cache.clone(), false),
        ],
        node_paths: vec![store_node_modules(&store)],
        define: bundle_defines(),
        preserve_symlinks: true,
        metafile: true,
        write: true,
        ..Default::default()
    };
    let res = sidecar::build_for(&opt.service, &bo);
    if let Some(e) = errors_of(&res) {
        return Err(e);
    }
    for w in &res.warnings {
        eprintln!("warning: {}", sidecar::format_message(w));
    }
    let meta = metafile(&res.metafile).map_err(|e| format!("metafile: {e}"))?;
    let mut emitted: BTreeMap<String, String> = BTreeMap::new();
    let mut css_for: BTreeMap<String, String> = BTreeMap::new();
    let mut files: BTreeSet<String> = BTreeSet::new();
    for (out_path, output) in &meta.outputs {
        let abs = if is_abs(out_path) { out_path.clone() } else { join(&[&root, &from_slash(out_path)]) };
        let r = rel_slash(&outdir, &abs);
        files.insert(r.clone());
        if !output.entry_point.is_empty() {
            let key = to_slash(&output.entry_point);
            let key = key.strip_prefix("./").unwrap_or(&key).to_string();
            emitted.insert(key.clone(), r);
            if !output.css_bundle.is_empty() {
                let css = if is_abs(&output.css_bundle) {
                    output.css_bundle.clone()
                } else {
                    join(&[&root, &from_slash(&output.css_bundle)])
                };
                css_for.insert(key, rel_slash(&outdir, &css));
            }
        }
    }
    for w in loaders.emitted() {
        files.insert(w);
    }
    for f in copy_public(&root, &outdir)? {
        files.insert(f);
    }
    for p in &pages {
        let html = p.rewrite(&emitted, &css_for)?;
        let dst = join(&[&outdir, &p.name]);
        std::fs::create_dir_all(dir(&dst)).map_err(|e| super::io_err_op("mkdir", Path::new(&dir(&dst)), &e))?;
        std::fs::write(&dst, html).map_err(|e| super::io_err_op("open", Path::new(&dst), &e))?;
        files.insert(p.name.clone());
    }
    Ok(BuildOut { files: files.into_iter().collect(), ms: t0.elapsed().as_millis() as i64 })
}

fn read_pages(root: &str) -> Result<(Vec<Page>, Vec<String>), String> {
    let mut names: Vec<(String, bool)> = std::fs::read_dir(root)
        .map_err(|e| super::io_err_op("open", Path::new(root), &e))?
        .filter_map(|e| e.ok())
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().map(|t| t.is_dir()).unwrap_or(false)))
        .collect();
    names.sort();
    let mut pages = Vec::new();
    let mut points = Vec::new();
    let mut seen = BTreeSet::new();
    for (name, is_d) in names {
        if is_d || !ext(&name).eq_ignore_ascii_case(".html") {
            continue;
        }
        let p = join(&[root, &name]);
        let src = std::fs::read(&p).map_err(|e| super::io_err_op("open", Path::new(&p), &e))?;
        let page = parse_page(&name, src);
        for r in &page.refs {
            let file = r.url.strip_prefix('/').unwrap_or(&r.url).to_string();
            if file.is_empty() || seen.contains(&file) {
                continue;
            }
            if !stays_under(root, &file) {
                return Err(format!("{}: entry {} leaves the project root", name, go_quote(&r.url)));
            }
            seen.insert(file.clone());
            points.push(file);
        }
        pages.push(page);
    }
    Ok((pages, points))
}

fn stays_under(root: &str, rel: &str) -> bool {
    if is_abs(rel) {
        return false;
    }
    let full = super::clean(&join(&[root, &from_slash(rel)]));
    full == root || full.starts_with(&format!("{}{}", root, std::path::MAIN_SEPARATOR))
}

fn walk_files(d: &str, out: &mut Vec<String>) -> Result<(), String> {
    let mut ents: Vec<_> = std::fs::read_dir(d)
        .map_err(|e| super::io_err_op("open", Path::new(d), &e))?
        .filter_map(|e| e.ok())
        .collect();
    ents.sort_by_key(|e| e.file_name());
    for e in ents {
        let p = join(&[d, &e.file_name().to_string_lossy()]);
        if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            walk_files(&p, out)?;
        } else {
            out.push(p);
        }
    }
    Ok(())
}

fn copy_public(root: &str, outdir: &str) -> Result<Vec<String>, String> {
    let src = join(&[root, "public"]);
    if !is_dir(&src) {
        return Ok(Vec::new());
    }
    let mut all = Vec::new();
    walk_files(&src, &mut all)?;
    let mut files = Vec::new();
    for p in all {
        let r = rel(&src, &p)?;
        let dst = join(&[outdir, &r]);
        std::fs::create_dir_all(dir(&dst)).map_err(|e| super::io_err_op("mkdir", Path::new(&dir(&dst)), &e))?;
        let raw = std::fs::read(&p).map_err(|e| super::io_err_op("open", Path::new(&p), &e))?;
        std::fs::write(&dst, raw).map_err(|e| super::io_err_op("open", Path::new(&dst), &e))?;
        files.push(to_slash(&r));
    }
    Ok(files)
}

pub fn rel_slash(b: &str, p: &str) -> String {
    match rel(b, p) {
        Ok(r) => to_slash(&r),
        Err(_) => to_slash(p),
    }
}

// ---------------------------------------------------------------- html

struct Ref {
    url: String,
    kind: String,
    start: usize,
    end: usize,
}

struct Page {
    name: String,
    src: Vec<u8>,
    refs: Vec<Ref>,
}

static TAG_RE: LazyLock<regex::bytes::Regex> = LazyLock::new(|| regex::bytes::Regex::new(r"(?is)<(script|link)\b[^>]*>").unwrap());
static ATTR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)\b(src|href)\s*=\s*("([^"]*)"|'([^']*)')"#).unwrap());
static TYPE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)\btype\s*=\s*("module"|'module'|module\b)"#).unwrap());
static REL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)\brel\s*=\s*("stylesheet"|'stylesheet'|stylesheet\b)"#).unwrap());

fn parse_page(name: &str, src: Vec<u8>) -> Page {
    let mut refs = Vec::new();
    for tag in TAG_RE.find_iter(&src) {
        let text = String::from_utf8_lossy(tag.as_bytes()).into_owned();
        let cut = text.find([' ', '\t', '\r', '\n', '>']).unwrap_or(text.len());
        let kind = text[1..cut].to_lowercase();
        match kind.as_str() {
            "script" if TYPE_RE.is_match(&text) => {}
            "link" if REL_RE.is_match(&text) => {}
            _ => continue,
        }
        let Some(at) = ATTR_RE.captures(&text) else { continue };
        let Some(m) = at.get(3).or_else(|| at.get(4)) else { continue };
        let value = m.as_str();
        if value.is_empty() || value.starts_with("//") || value.contains("://") || value.starts_with("data:") {
            continue;
        }
        refs.push(Ref { url: value.to_string(), kind, start: tag.start() + m.start(), end: tag.start() + m.end() });
    }
    Page { name: name.to_string(), src, refs }
}

impl Page {
    fn rewrite(&self, emitted: &BTreeMap<String, String>, css_for: &BTreeMap<String, String>) -> Result<Vec<u8>, String> {
        let mut out = self.src.clone();
        let mut spans = Vec::new();
        for r in &self.refs {
            let file = r.url.strip_prefix('/').unwrap_or(&r.url);
            let key = file.strip_prefix("./").unwrap_or(file);
            let Some(name) = emitted.get(key) else {
                return Err(format!("{}: {} was not emitted by the build", self.name, go_quote(&r.url)));
            };
            spans.push((r.start, r.end, format!("/{name}")));
        }
        for (s, e, to) in spans.iter().rev() {
            out.splice(*s..*e, to.bytes());
        }
        let mut extra = Vec::new();
        for r in &self.refs {
            if r.kind != "script" {
                continue;
            }
            let u = r.url.strip_prefix('/').unwrap_or(&r.url);
            let u = u.strip_prefix("./").unwrap_or(u);
            if let Some(css) = css_for.get(u) {
                if !css.is_empty() {
                    extra.push(format!(r#"<link rel="stylesheet" href="/{css}" />"#));
                }
            }
        }
        if !extra.is_empty() {
            let lower = String::from_utf8_lossy(&out).to_lowercase();
            if let Some(i) = lower.find("</head>") {
                let block = format!("{}\n  ", extra.join("\n    "));
                out.splice(i..i, block.bytes());
            }
        }
        Ok(out)
    }
}

// ---------------------------------------------------------------- config

#[derive(serde::Deserialize, Clone, Default, Debug)]
pub struct ResolveRule {
    #[serde(default)]
    pub pattern: String,
    #[serde(default)]
    pub to: String,
}

#[derive(serde::Deserialize, Clone, Default, Debug)]
pub struct TestConfig {
    #[serde(default, deserialize_with = "crate::cli::bundle::null_default")]
    pub resolve: Vec<ResolveRule>,
    #[serde(default)]
    pub globals: bool,
    #[serde(rename = "setupFiles", default, deserialize_with = "crate::cli::bundle::null_default")]
    pub setup_files: Vec<String>,
    #[serde(default)]
    pub environment: String,
    #[serde(rename = "passWithNoTests", default)]
    pub pass_with_no_tests: bool,
    // The rest is what a vite or vitest config says (`viteconf`).
    /// It is a vitest config, or a vite one with a `test` in it.
    #[serde(skip)]
    pub vitest: bool,
    #[serde(skip)]
    pub include: Vec<String>,
    #[serde(skip)]
    pub exclude: Vec<String>,
    #[serde(skip)]
    pub define: BTreeMap<String, String>,
    #[serde(skip)]
    pub alias: Vec<Alias>,
    /// Import name to file, as the config's own `resolveId` hooks answered.
    #[serde(skip)]
    pub exact: BTreeMap<String, String>,
    /// `resolve.dedupe`: packages that are the project's own whoever imports them.
    #[serde(skip)]
    pub dedupe: Vec<String>,
    /// What every test starts from: `testTimeout`, `restoreMocks` and their kind.
    #[serde(skip)]
    pub options: serde_json::Map<String, serde_json::Value>,
}

/// `resolve.alias` of a vite config.
#[derive(serde::Deserialize, serde::Serialize, Clone, Default, Debug)]
pub struct Alias {
    pub find: String,
    #[serde(default)]
    pub regex: bool,
    #[serde(default)]
    pub flags: String,
    pub to: String,
}

#[derive(serde::Deserialize, Clone, Default, Debug)]
pub struct Config {
    #[serde(default)]
    pub test: TestConfig,
}

pub fn read_config(root: &str) -> Result<Config, String> {
    let p = join(&[root, "aetox.config.json"]);
    let b = match std::fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Config { test: viteconf::read(root) }),
        Err(e) => return Err(super::io_err_op("open", Path::new(&p), &e)),
    };
    serde_json::from_slice(&b).map_err(|e| format!("{p}: {e}"))
}

pub const MOCK_NAMESPACE: &str = "aetox-mock";

pub fn debug() -> bool {
    std::env::var("AETOX_BUNDLE_DEBUG").map(|v| !v.is_empty()).unwrap_or(false)
}

/// Finds the file behind an import without asking esbuild, whose `resolve`
/// builds a resolver of its own for every question: 3.7 ms each, and one run of
/// 165 test files asked 12,000 times.
#[derive(Clone, Default)]
pub struct Finder {
    root: String,
    alias: Arc<Vec<(Alias, Regex)>>,
    /// Names the project sends elsewhere in other ways; only esbuild knows.
    other: Arc<Vec<Regex>>,
    exact: Arc<BTreeMap<String, String>>,
}

impl Finder {
    pub fn new(root: &str, c: &TestConfig) -> Finder {
        let alias = c.alias.iter().filter_map(|a| {
            let find = if a.regex {
                format!("{}{}", if a.flags.contains('i') { "(?i)" } else { "" }, a.find)
            } else if a.find.ends_with('/') {
                format!("^{}", regex::escape(&a.find))
            } else {
                // The name itself or what lies below it, never a longer name.
                format!("^{}(?:/|$)", regex::escape(&a.find))
            };
            Regex::new(&find).ok().map(|re| (a.clone(), re))
        });
        Finder {
            root: root.to_string(),
            alias: Arc::new(alias.collect()),
            other: Arc::new(c.resolve.iter().filter_map(|r| Regex::new(&r.pattern).ok()).collect()),
            exact: Arc::new(c.exact.clone()),
        }
    }

    /// `spec` after the project's aliases, or None when none of them is for it.
    fn aliased(&self, spec: &str) -> Option<String> {
        let (a, re) = self.alias.iter().find(|a| a.1.is_match(spec))?;
        let to = if a.regex { re.replace(spec, a.to.as_str()).into_owned() } else { spec.replacen(&a.find, &a.to, 1) };
        // vite's "/src" is the project's, not the disk's.
        Some(if to.starts_with('/') && !Path::new(&to).exists() { join(&[&self.root, &to]) } else { to })
    }

    /// The file an import from a file in `dir` means. None where it is a
    /// package, has a query, or is not found the plain way.
    pub fn file(&self, spec: &str, dir: &str) -> Option<String> {
        if self.exact.contains_key(spec) || self.other.iter().any(|r| r.is_match(spec)) {
            return None;
        }
        let to = self.aliased(spec).unwrap_or_else(|| spec.to_string());
        if to.contains('?') {
            return None;
        }
        let at = if is_abs(&to) {
            super::clean(&from_slash(&to))
        } else if to.starts_with("./") || to.starts_with("../") || to == "." || to == ".." {
            join(&[dir, &from_slash(&to)])
        } else {
            return None;
        };
        // esbuild's order, also for the .ts that is imported as .js.
        const EXT: [&str; 6] = [".tsx", ".ts", ".jsx", ".js", ".css", ".json"];
        if is_file(&at) {
            return Some(at);
        }
        if let Some(p) = EXT.iter().map(|e| format!("{at}{e}")).find(|p| is_file(p)) {
            return Some(p);
        }
        for (js, ts) in [(".js", &[".ts", ".tsx"][..]), (".jsx", &[".tsx"][..]), (".mjs", &[".mts"][..]), (".cjs", &[".cts"][..])] {
            if let Some(stem) = at.strip_suffix(js) {
                if let Some(p) = ts.iter().map(|e| format!("{stem}{e}")).find(|p| is_file(p)) {
                    return Some(p);
                }
            }
        }
        if is_dir(&at) && !is_file(&join(&[&at, "package.json"])) {
            return EXT.iter().map(|e| join(&[&at, &format!("index{e}")])).find(|p| is_file(p));
        }
        None
    }

    /// What esbuild says to a name that `file` leaves open. A package is the
    /// same for the whole project, so it is asked for once in a process.
    pub fn ask(&self, spec: &str, dir: &str, kind: &str, ctx: &sidecar::Ctx) -> sidecar::Resolved {
        type Answers = std::sync::Mutex<BTreeMap<(String, String, String), sidecar::Resolved>>;
        static SEEN: LazyLock<Answers> = LazyLock::new(Default::default);
        let bare = !is_abs(spec) && !spec.starts_with('.') && !spec.contains('?');
        // A folder below the project with packages of its own answers for itself.
        let own = |d: &str| Path::new(d).ancestors().take_while(|a| *a != Path::new(&self.root)).any(|a| a.join("node_modules").is_dir());
        if !bare || dir.contains("node_modules") || own(dir) {
            return ctx.resolve(spec, dir, kind);
        }
        let key = (self.root.clone(), kind.to_string(), spec.to_string());
        if let Some(r) = SEEN.lock().unwrap().get(&key) {
            return r.clone();
        }
        let r = ctx.resolve(spec, dir, kind);
        SEEN.lock().unwrap().insert(key, r.clone());
        r
    }
}

/// Where a test's imports go that the project sends elsewhere.
pub fn resolve_plugin(root: &str, c: &TestConfig) -> Plugin {
    let rules = &c.resolve;
    let all: Vec<(ResolveRule, Regex)> =
        rules.iter().filter_map(|r| Regex::new(&r.pattern).ok().map(|re| (r.clone(), re))).collect();
    let any = |l: Vec<String>| if l.is_empty() { None } else { Some(l.join("|")) };
    let mut p = Plugin::new("aetox-resolve");
    if let Some(filter) = any(c.exact.keys().map(|k| format!("^{}$", regex::escape(k))).collect()) {
        let exact = c.exact.clone();
        p = p.resolve(&filter, "", move |args, _| {
            Ok(exact.get(&args.path).map_or_else(ResolveResult::default, |to| ResolveResult {
                path: to.clone(),
                namespace: MOCK_NAMESPACE.into(),
                ..Default::default()
            }))
        });
    }
    let find = Finder::new(root, c);
    if let Some(filter) = any(find.alias.iter().map(|a| format!("(?:{})", a.1.as_str())).collect()) {
        p = p.resolve(&filter, "", move |args, ctx| {
            let Some(to) = find.aliased(&args.path) else { return Ok(ResolveResult::default()) };
            let at = if args.importer.is_empty() { find.root.clone() } else { dir(&args.importer) };
            if let Some(path) = find.file(&args.path, &at) {
                return Ok(ResolveResult { path, ..Default::default() });
            }
            // "?raw" and its like go to the plugin that knows them.
            let r = find.ask(&to, &at, &args.kind, ctx);
            Ok(ResolveResult { path: r.path, namespace: r.namespace, ..Default::default() })
        });
    }
    let root = root.to_string();
    let filter = any(rules.iter().map(|r| format!("(?:{})", r.pattern)).collect()).unwrap_or_else(|| "^$".into());
    p.resolve(&filter, "", move |args, _| {
            for (rule, re) in &all {
                if !re.is_match(&args.path) {
                    continue;
                }
                let to = if is_abs(&rule.to) { rule.to.clone() } else { join(&[&root, &from_slash(&rule.to)]) };
                if let Err(e) = std::fs::metadata(&to) {
                    return Err(format!(
                        "aetox.config.json: {} -> {}: {}",
                        go_quote(&rule.pattern),
                        rule.to,
                        super::io_err_op("stat", Path::new(&to), &e)
                    ));
                }
                if debug() {
                    eprintln!("resolve: {} -> {}", args.path, rule.to);
                }
                return Ok(ResolveResult { path: to, namespace: MOCK_NAMESPACE.into(), ..Default::default() });
            }
            if debug() && args.path.contains("wailsjs") {
                eprintln!("resolve: {} -> no rule", args.path);
            }
            Ok(ResolveResult::default())
        })
        .load(".*", MOCK_NAMESPACE, |args, _| {
            let js = format!("module.exports = require({})\n", go_quote(&to_slash(&args.path)));
            Ok(LoadResult::text(js, "js").dir(&dir(&args.path)))
        })
}

// ---------------------------------------------------------------- katex

static KATEX_FONT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?s),\s*url\([^)]+\.(?:woff|ttf)\)\s*format\("(?:woff|truetype)"\)"#).unwrap());

pub fn katex_plugin() -> Plugin {
    Plugin::new("katex-woff2-only").load(r"(?i)katex.*\.css$", "", |args, _| {
        if args.namespace != "file" {
            return Ok(LoadResult::default());
        }
        let raw = read_string(&args.path)?;
        let code = KATEX_FONT_RE.replace_all(&raw, "").into_owned();
        Ok(LoadResult::text(code, "css").watch(&args.path))
    })
}

// ---------------------------------------------------------------- links

/// Where the packages of `root` really are, when that is not below `root`: its
/// `node_modules` is a link (a git worktree that borrows the one of the main
/// checkout), or its packages are links into the store of a pnpm workspace.
/// A module is loaded under its real path, so a job that may read `root` has
/// to be able to read this too.
pub fn linked_modules(root: &str) -> Option<String> {
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    let home = real(Path::new(root))?;
    let modules = Path::new(root).join("node_modules");
    let mut at = real(&modules)?;
    if at.starts_with(&home) {
        let links = |d: &Path| -> Vec<std::path::PathBuf> {
            std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect()
        };
        let outside = links(&modules)
            .into_iter()
            .flat_map(|p| {
                let scope = p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('@'));
                if scope { links(&p) } else { vec![p] }
            })
            // A junction is no symlink to std, but its real path tells.
            .filter(|p| std::fs::read_link(p).is_ok())
            .filter_map(|p| real(&p))
            .find(|p| !p.starts_with(&home))?;
        // The outermost node_modules: the store's own is inside it.
        at = outside.ancestors().filter(|a| a.file_name().is_some_and(|n| n == "node_modules")).last()?.to_path_buf();
    }
    let s = super::path_string(&at);
    Some(s.strip_prefix(r"\\?\").filter(|s| !s.starts_with("UNC")).unwrap_or(&s).to_string())
}

// ---------------------------------------------------------------- dirname

static DIRNAME_DECL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:const|let|var|function|class)\s*\*?\s*(__dirname|__filename)\b").unwrap());

/// A native addon is the host's to load, from where it lies; there is nothing of
/// it to bundle.
pub fn addon_plugin() -> Plugin {
    Plugin::new("native-addon").load(r"\.node$", "", |args, _| {
        let js = format!("module.exports = globalThis.__aetoxRequire({})\n", go_quote(&args.path));
        Ok(LoadResult::text(js, "js"))
    })
}

/// Whether the project's tsconfig, or one it extends, asks for `emitDecoratorMetadata`.
pub fn wants_metadata(root: &str) -> bool {
    static ON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""emitDecoratorMetadata"\s*:\s*(true|false)"#).unwrap());
    static BASE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""extends"\s*:\s*"(\.{1,2}/[^"]+)""#).unwrap());
    static SEEN: LazyLock<std::sync::Mutex<BTreeMap<String, bool>>> = LazyLock::new(Default::default);
    if let Some(y) = SEEN.lock().unwrap().get(root) {
        return *y;
    }
    let mut at = Some(join(&[root, "tsconfig.json"]));
    let mut yes = false;
    for _ in 0..5 {
        let Some(file) = at.take() else { break };
        let Ok(text) = read_string(&file) else { break };
        if let Some(c) = ON.captures(&text) {
            yes = &c[1] == "true";
            break;
        }
        at = BASE.captures(&text).map(|c| join(&[&dir(&file), &from_slash(&c[1])])).map(|p| if p.ends_with(".json") { p } else { p + ".json" });
    }
    SEEN.lock().unwrap().insert(root.to_string(), yes);
    yes
}

/// A decorated file with the types its decorators may ask for. esbuild has the
/// decorators and not the types.
pub fn with_metadata(root: &str, src: &str, file: &str) -> Option<String> {
    static DECORATED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*@[A-Za-z_$]|[(,]\s*@[A-Z][\w$]*\(").unwrap());
    if !(file.ends_with(".ts") || file.ends_with(".mts")) || !DECORATED.is_match(src) || !wants_metadata(root) {
        return None;
    }
    crate::transform::transform_with(src, Path::new(file), file, true).ok()
}

pub fn dirname_header(src: &str, file: &str) -> String {
    // `require.main === module` in an ES module: a runner gives it a `module` that is
    // nobody's main.
    static MODULE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[=!]==?\s*module\b|\bmodule\s*[=!]==?|\bmodule\.(?:exports|id|children|parent|filename)\b").unwrap());
    static ES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*(?:import|export)\b").unwrap());
    static OWN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(?:const|let|var|function|class)\s+module\b|\bimport\s+(?:\*\s+as\s+)?module\b|\bmodule\s*\)?\s*=>").unwrap());
    let wants_module = src.contains("module") && MODULE.is_match(src) && ES.is_match(src) && !OWN.is_match(src);
    if !src.contains("__dirname") && !src.contains("__filename") && !wants_module {
        return String::new();
    }
    if to_slash(file).contains("/node_modules/") {
        return String::new();
    }
    let declared: BTreeSet<String> = DIRNAME_DECL.captures_iter(src).map(|c| c[1].to_string()).collect();
    let abs = to_slash(&super::abs_string(file));
    let d = to_slash(&dir(&super::abs_string(file)));
    let mut b = String::new();
    for name in ["__dirname", "__filename"] {
        if declared.contains(name) || !src.contains(name) {
            continue;
        }
        let val = if name == "__dirname" { &d } else { &abs };
        b.push_str(&format!("var {} = {};\n", name, go_quote(val)));
    }
    if wants_module {
        b.push_str(&format!("var module = {{ exports: {{}}, id: {0}, filename: {0}, children: [] }};\n", go_quote(&abs)));
    }
    b
}

// ---------------------------------------------------------------- glob

pub fn js_loader(ext: &str) -> Option<&'static str> {
    Some(match ext {
        ".js" | ".mjs" | ".cjs" => "js",
        ".jsx" => "jsx",
        ".ts" | ".mts" | ".cts" => "ts",
        ".tsx" => "tsx",
        _ => return None,
    })
}

pub fn glob_plugin(root: &str, esm_dirname: bool) -> Plugin {
    let root = root.to_string();
    Plugin::new("import-meta-glob").load(r"\.[cm]?[jt]sx?$", "", move |args, _| {
        if args.namespace != "file" {
            return Ok(LoadResult::default());
        }
        let Some(loader) = js_loader(&ext(&args.path).to_lowercase()) else { return Ok(LoadResult::default()) };
        let mut src = read_string(&args.path)?;
        let mut injected = false;
        if esm_dirname && !to_slash(&args.path).contains("/node_modules/") {
            if let Some(js) = with_metadata(&root, &src, &args.path) {
                src = js;
                injected = true;
            }
        }
        if esm_dirname {
            if let Some(js) = mocks::rewrite_meta_url(&src, &args.path) {
                src = js;
                injected = true;
            }
            let header = dirname_header(&src, &args.path);
            if !header.is_empty() {
                src = header + &src;
                injected = true;
            }
        }
        let (code, changed) = rewrite_globs(&src, &args.path, &root)?;
        if !changed && !injected {
            return Ok(LoadResult::default());
        }
        Ok(LoadResult::text(code, loader).dir(&dir(&args.path)).watch(&args.path))
    })
}

/// `src` with each `import.meta.glob(...)` written out as the object it makes, by Vite's
/// rules: one pattern or a list, `!` takes away, a `/` in front is the project's root, and a
/// pattern nothing matches makes an empty object.
pub fn rewrite_globs(src: &str, file: &str, root: &str) -> Result<(String, bool), String> {
    if !src.contains("import.meta.glob") {
        return Ok((src.to_string(), false));
    }
    let calls = scopes::globs(file, src).map_err(|e| format!("{file}: import.meta.glob: {e}"))?;
    if calls.is_empty() {
        return Ok((src.to_string(), false));
    }
    let mut imports = Vec::new();
    let mut out = src.to_string();
    for g in calls.iter().rev() {
        let files = expand_globs(file, root, g).map_err(|e| format!("{file}: import.meta.glob: {e}"))?;
        let mut entries = Vec::new();
        for (j, (key, path)) in files.iter().enumerate() {
            let (key, spec) = (go_quote(key), go_quote(&format!("{path}{}", g.query)));
            let ident = format!("__aetox_glob_{}_{}", g.start, j);
            let whole = g.import.is_empty() || g.import == "*";
            entries.push(match (g.eager, whole) {
                (true, _) => {
                    let what = if whole { format!("* as {ident}") } else { format!("{{ {} as {ident} }}", g.import) };
                    imports.push(format!("import {what} from {spec};"));
                    format!("{key}: {ident}")
                }
                (false, true) => format!("{key}: () => import({spec})"),
                (false, false) => format!("{key}: () => import({spec}).then((m) => m[{}])", go_quote(&g.import)),
            });
        }
        out.replace_range(g.start..g.end, &format!("({{{}}})", entries.join(", ")));
    }
    if !imports.is_empty() {
        out = format!("{}\n{}", imports.join("\n"), out);
    }
    Ok((out, true))
}

/// The files a call takes: the key each has in the object, and how the importer names it.
fn expand_globs(importer: &str, root: &str, g: &scopes::Glob) -> Result<Vec<(String, String)>, String> {
    let from = to_slash(&dir(importer));
    let root = to_slash(&super::abs_string(root));
    let whole = |p: &str| -> Result<String, String> {
        // What has no `*` yet is a path, and a folder's own name may hold a brace.
        let at = |base: &str, p: &str| {
            let (mut base, mut p) = (base.trim_end_matches('/').to_string(), p);
            loop {
                if let Some(rest) = p.strip_prefix("./") {
                    p = rest;
                } else if let Some(rest) = p.strip_prefix("../") {
                    base.truncate(base.rfind('/').unwrap_or(0));
                    p = rest;
                } else {
                    return format!("{}/{p}", glob_escape(&base));
                }
            }
        };
        match p {
            _ if p.starts_with("./") || p.starts_with("../") => Ok(at(&from, p)),
            _ if p.starts_with('/') => Ok(at(&root, &p[1..])),
            _ if p.starts_with("**") => Ok(at(&root, p)),
            _ => Err(format!("{} must start with '/', './' or '../'", go_quote(p))),
        }
    };
    let (mut take, mut leave) = (Vec::new(), Vec::new());
    for p in &g.patterns {
        match p.strip_prefix('!') {
            Some(p) => leave.push(glob_regexp(&whole(p)?)?),
            None => take.push(whole(p)?),
        }
    }
    let mut files: BTreeSet<String> = BTreeSet::new();
    for p in &take {
        let re = glob_regexp(p)?;
        // The folders that are named as they are need no search.
        let segs: Vec<&str> = p.split('/').collect();
        let plain = segs[..segs.len() - 1].iter().take_while(|s| !glob_unescape(s).1).count();
        let top = segs[..plain].iter().map(|s| glob_unescape(s).0).collect::<Vec<_>>().join("/") + "/";
        let depth = if p.contains("**") { usize::MAX } else { segs.len() - 1 - plain };
        glob_walk(&top, depth, g.exhaustive, &mut |f| {
            if re.is_match(f) && !leave.iter().any(|r| r.is_match(f)) {
                files.insert(f.to_string());
            }
        });
    }
    files.remove(&to_slash(importer));
    let relative = g.patterns.iter().all(|p| p.starts_with(['.', '!']));
    let near = |base: &str, f: &str, lone: &str| {
        let r = rel_slash(base, f);
        if r.starts_with("./") || r.starts_with("../") { r } else { format!("{lone}{r}") }
    };
    Ok(files
        .iter()
        .map(|f| {
            let path = near(&from, f, "./");
            (if relative { path.clone() } else { near(&root, f, "/") }, path)
        })
        .collect())
}

/// Each file under `top`, which ends in a slash, down to `depth` folders.
fn glob_walk(top: &str, depth: usize, all: bool, f: &mut dyn FnMut(&str)) {
    let Ok(ents) = std::fs::read_dir(top) else { return };
    for e in ents.filter_map(|e| e.ok()) {
        let name = e.file_name().to_string_lossy().into_owned();
        if !all && (name.starts_with('.') || name == "node_modules") {
            continue;
        }
        let path = format!("{top}{name}");
        if Path::new(&path).is_dir() {
            if depth > 0 {
                glob_walk(&(path + "/"), depth - 1, all, f);
            }
        } else {
            f(&path);
        }
    }
}

fn glob_escape(path: &str) -> String {
    path.chars().flat_map(|c| "*?[]{}()!\\".contains(c).then_some('\\').into_iter().chain([c])).collect()
}

/// One part of a pattern as a name, and whether it is more than a name.
fn glob_unescape(seg: &str) -> (String, bool) {
    let (mut out, mut cs) = (String::new(), seg.chars());
    while let Some(c) = cs.next() {
        match c {
            '\\' => out.extend(cs.next()),
            '*' | '?' | '[' | '{' => return (out, true),
            c => out.push(c),
        }
    }
    (out, false)
}

fn glob_regexp(pat: &str) -> Result<Regex, String> {
    let mut b = String::from("^");
    let cs: Vec<char> = pat.chars().collect();
    let (mut i, mut open) = (0, 0);
    while i < cs.len() {
        match cs[i] {
            '\\' if i + 1 < cs.len() => {
                i += 1;
                b.push_str(&regex::escape(&cs[i].to_string()));
            }
            '*' if cs.get(i + 1) == Some(&'*') => {
                i += 1;
                if cs.get(i + 1) == Some(&'/') {
                    i += 1;
                    b.push_str("(?:.*/)?");
                } else {
                    b.push_str(".*");
                }
            }
            '*' => b.push_str("[^/]*"),
            '?' => b.push_str("[^/]"),
            '[' if cs[i..].contains(&']') => {
                let to = i + cs[i..].iter().position(|c| *c == ']').unwrap();
                let said: String = cs[i + 1..to].iter().collect();
                b.push_str(&format!("[{}]", said.replace('!', "^").replace('[', "\\[")));
                i = to;
            }
            '{' => {
                open += 1;
                b.push_str("(?:");
            }
            '}' if open > 0 => {
                open -= 1;
                b.push(')');
            }
            ',' if open > 0 => b.push('|'),
            c => b.push_str(&regex::escape(&c.to_string())),
        }
        i += 1;
    }
    b.push('$');
    Regex::new(&b).map_err(|_| format!("{} is not a pattern", go_quote(pat)))
}

// ---------------------------------------------------------------- preprocess

static SCRIPT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<script([^>]*)>(.*?)</script>").unwrap());
static TS_LANG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)\blang\s*=\s*(?:"ts"|'ts'|ts(?:\s|$))"#).unwrap());

/// `<script lang="ts">` bodies through esbuild's TS loader, so the svelte
/// compiler sees JavaScript.
pub fn strip_ts(svc: &Option<sidecar::Service>, src: &str, name: &str) -> Result<String, String> {
    let spans: Vec<regex::Captures> = SCRIPT_RE.captures_iter(src).collect();
    if spans.is_empty() {
        return Ok(src.to_string());
    }
    let mut out = src.to_string();
    for m in spans.iter().rev() {
        let attrs = &m[1];
        if !TS_LANG_RE.is_match(attrs) {
            continue;
        }
        let res = sidecar::transform_for(svc, &m[2], "ts", "es2022", TS_RAW);
        if !res.errors.is_empty() {
            return Err(format!("{}: {}", name, sidecar::format_messages(&res.errors)));
        }
        let whole = m.get(0).unwrap();
        let repl = format!("<script{}>{}</script>", attrs, res.code);
        out = format!("{}{}{}", &out[..whole.start()], repl, &out[whole.end()..]);
    }
    Ok(out)
}

/// A JSON `null` reads as the zero value, as Go's decoder does.
pub fn null_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de> + Default,
{
    use serde::Deserialize;
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

#[cfg(test)]
mod glob_tests {
    use super::*;

    #[test]
    fn a_glob_takes_what_vite_takes() {
        let top = std::env::temp_dir().join(format!("aetox-glob-{}", std::process::id()));
        for f in ["src/m/go.svg", "src/m/rust.svg", "src/m/vue.svg", "src/m/deep/a.svg", "src/m/.hid.svg", "src/main.ts", "src/{x}/n.md", "lib/node_modules/p/q.svg"] {
            let p = top.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "").unwrap();
        }
        let root = super::super::path_string(&top);
        let at = |file: &str, src: &str| rewrite_globs(src, &join(&[&root, file]), &root);
        let keys = |src: &str| {
            let out = at("src/main.ts", src).unwrap().0;
            Regex::new(r#""([^"]+)": "#).unwrap().captures_iter(&out).map(|c| c[1].to_string()).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(keys("import.meta.glob('./m/*.svg')"), "./m/go.svg ./m/rust.svg ./m/vue.svg");
        assert_eq!(keys("import.meta.glob<string>([\n  './m/{go,vue}.svg', // two\n  `../src/m/r*.svg`,\n], { eager: true })"), "./m/go.svg ./m/rust.svg ./m/vue.svg");
        assert_eq!(keys("import.meta.glob<Record<string, () => void>>(['./**/*.svg', '!./m/[gr]*.svg'])"), "./m/deep/a.svg ./m/vue.svg");
        assert_eq!(keys("import.meta.glob('/src/m/?o.svg')"), "/src/m/go.svg");
        assert_eq!(keys("import.meta.glob('./*.ts')"), "", "not the file itself");
        assert_eq!(keys("import.meta.glob(['/lib/**/*.svg', './gone/*.svg'])"), "");
        assert_eq!(at("src/{x}/a.ts", "x = import.meta.glob('./*.md')").unwrap().0, "x = ({\"./n.md\": () => import(\"./n.md\")})");
        let eager = |o: &str| at("src/main.ts", &format!("x = import.meta.glob('./m/go.svg', {{ eager: true, {o} }})")).unwrap().0;
        assert!(eager("query: '?raw', import: 'default'").starts_with("import { default as __aetox_glob_4_0 } from \"./m/go.svg?raw\";\n"));
        assert!(eager("").starts_with("import * as __aetox_glob_4_0 from \"./m/go.svg\";\n"));
        assert!(eager("import: 'setup', query: 'raw'").starts_with("import { setup as __aetox_glob_4_0 } from \"./m/go.svg?raw\";\n"));
        assert_eq!(at("src/main.ts", "// import.meta.glob('./*')\nconst s = 'import.meta.glob(1)'").unwrap().1, false);
        for bad in ["import.meta.glob(dir)", "import.meta.glob('m/*.svg')", "import.meta.glob('./*', { base: './m' })"] {
            assert!(at("src/main.ts", bad).is_err(), "{bad}");
        }
        std::fs::remove_dir_all(&top).unwrap();
    }
}
