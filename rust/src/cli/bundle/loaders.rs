//! Vite's import queries (`?raw`, `?url`, `?worker`), bare specifiers
//! through the store and `node_modules`, and the `exports` map walk.

use super::sidecar::{self, BuildOptions, LoadResult, Plugin, ResolveResult};
use super::{asset_loaders, dir, from_slash, is_abs, is_dir, is_file, join, metafile, read_string, rel_slash, store_node_modules};
use crate::cli::go_quote;
use std::sync::{Arc, Mutex};

pub struct LoaderPlugin {
    root: String,
    outdir: String,
    store: String,
    minify: bool,
    pub dev: bool,
    workers: Mutex<Vec<String>>,
    svc: Option<sidecar::Service>,
}

impl LoaderPlugin {
    pub fn new(root: &str, outdir: &str, store: &str, minify: bool, dev: bool) -> LoaderPlugin {
        LoaderPlugin {
            root: root.to_string(),
            outdir: outdir.to_string(),
            store: store.to_string(),
            minify,
            dev,
            workers: Mutex::new(Vec::new()),
            svc: None,
        }
    }

    pub fn with_service(mut self, svc: &Option<sidecar::Service>) -> LoaderPlugin {
        self.svc = svc.clone();
        self
    }

    pub fn emitted(&self) -> Vec<String> {
        self.workers.lock().unwrap().clone()
    }

    /// The store's `node_modules`, then each `node_modules` from `from` up to
    /// the project root.
    pub fn node_paths(&self, from: &str) -> Vec<String> {
        let mut dirs = vec![store_node_modules(&self.store)];
        let mut d = from.to_string();
        while !d.is_empty() && d.starts_with(&self.root) {
            dirs.push(join(&[&d, "node_modules"]));
            if d == self.root {
                break;
            }
            let up = dir(&d);
            if up == d {
                break;
            }
            d = up;
        }
        dirs
    }

    fn resolve_asset(&self, spec: &str, from: &str) -> Result<String, String> {
        if is_abs(spec) {
            return Ok(spec.to_string());
        }
        if spec.starts_with('.') {
            return Ok(first_file(&join(&[from, &from_slash(spec)])).0);
        }
        let segs: Vec<&str> = spec.splitn(3, '/').collect();
        let (mut pkg, mut rest) = (spec.to_string(), String::new());
        if spec.starts_with('@') && segs.len() >= 2 {
            pkg = format!("{}/{}", segs[0], segs[1]);
            if segs.len() == 3 {
                rest = segs[2].to_string();
            }
        } else if segs.len() >= 2 {
            pkg = segs[0].to_string();
            rest = segs[1].to_string();
            if segs.len() == 3 {
                rest = format!("{}/{}", segs[1], segs[2]);
            }
        }
        for d in self.node_paths(from) {
            let cand = join(&[&d, &from_slash(&pkg)]);
            if is_dir(&cand) {
                return Ok(package_entry(&cand, &rest, self.dev).0);
            }
        }
        Err(format!("cannot find package {} for {}", go_quote(&pkg), go_quote(spec)))
    }

    pub fn bare_plugin(self: &Arc<Self>) -> Plugin {
        let p = self.clone();
        Plugin::new("bare-specifiers").resolve("^[^./]", "", move |args, _| {
            if args.kind == "entry-point" || super::entry::is_runtime_module(&args.path) {
                return Ok(ResolveResult::default());
            }
            let (pkg, rest) = split_spec(&args.path);
            for d in p.node_paths(&args.resolve_dir) {
                let cand = join(&[&d, &from_slash(pkg)]);
                if is_dir(&cand) {
                    let (f, ok) = package_entry(&cand, rest, p.dev);
                    if ok {
                        return Ok(ResolveResult { path: f, ..Default::default() });
                    }
                    break;
                }
            }
            Ok(ResolveResult::default())
        })
    }

    pub fn plugin(self: &Arc<Self>) -> Plugin {
        let (p1, p2, p3) = (self.clone(), self.clone(), self.clone());
        Plugin::new("loader-queries")
            .resolve(r"\?raw$", "", move |args, _| {
                let file = p1.resolve_asset(args.path.strip_suffix("?raw").unwrap_or(&args.path), &args.resolve_dir)?;
                Ok(ResolveResult { path: file, namespace: "raw".into(), ..Default::default() })
            })
            .load(".*", "raw", |args, _| Ok(LoadResult::text(read_string(&args.path)?, "text").watch(&args.path)))
            .resolve(r"\?url$", "", move |args, _| {
                let file = p2.resolve_asset(args.path.strip_suffix("?url").unwrap_or(&args.path), &args.resolve_dir)?;
                Ok(ResolveResult { path: file, namespace: "url".into(), ..Default::default() })
            })
            .load(".*", "url", |args, _| Ok(LoadResult::text(read_string(&args.path)?, "file").watch(&args.path)))
            .resolve(r"\?worker$", "", |args, _| {
                Ok(ResolveResult {
                    path: args.path.strip_suffix("?worker").unwrap_or(&args.path).to_string(),
                    namespace: "worker".into(),
                    plugin_data: Some(args.resolve_dir.clone()),
                    ..Default::default()
                })
            })
            .load(".*", "worker", move |args, _| {
                let from = args.plugin_data.clone().unwrap_or_default();
                let file = p3.resolve_asset(&args.path, &from)?;
                let r = p3.build_worker(&file)?;
                let js = format!(
                    "export default class AetoxWorker extends Worker {{\n  constructor(options) {{\n    super(new URL({}, import.meta.url), Object.assign({{ type: \"module\" }}, options))\n  }}\n}}\n",
                    go_quote(&format!("/{}", crate::cli::to_slash(&r)))
                );
                Ok(LoadResult::text(js, "js"))
            })
    }

    fn build_worker(&self, file: &str) -> Result<String, String> {
        let res = sidecar::build_for(&self.svc, &BuildOptions {
            abs_working_dir: self.root.clone(),
            entry_points: vec![file.to_string()],
            outdir: self.outdir.clone(),
            bundle: true,
            format: "esm".into(),
            platform: "browser".into(),
            target: "es2022".into(),
            minify_whitespace: self.minify,
            minify_identifiers: self.minify,
            minify_syntax: self.minify,
            entry_names: "assets/[name]-[hash]".into(),
            asset_names: "assets/[name]-[hash]".into(),
            public_path: "/".into(),
            loader: asset_loaders(),
            node_paths: vec![store_node_modules(&self.store)],
            metafile: true,
            write: true,
            ..Default::default()
        });
        if !res.errors.is_empty() {
            return Err(format!("worker {}: {}", file, sidecar::format_messages(&res.errors)));
        }
        let meta = metafile(&res.metafile)?;
        for (out_path, output) in &meta.outputs {
            if output.entry_point.is_empty() {
                continue;
            }
            let abs = if is_abs(out_path) { out_path.clone() } else { join(&[&self.root, &from_slash(out_path)]) };
            let r = rel_slash(&self.outdir, &abs);
            self.workers.lock().unwrap().push(r.clone());
            return Ok(r);
        }
        Err(format!("worker {file} produced no bundle"))
    }
}

/// `base` itself, or with the first extension that names a file; with
/// `false` and `base` back when none does.
pub fn first_file(b: &str) -> (String, bool) {
    if is_file(b) {
        return (b.to_string(), true);
    }
    for e in [".js", ".mjs", ".cjs", ".ts", ".tsx", ".jsx"] {
        let p = format!("{b}{e}");
        if is_file(&p) {
            return (p, true);
        }
    }
    (b.to_string(), false)
}

pub fn split_spec(spec: &str) -> (&str, &str) {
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

#[derive(serde::Deserialize, Default)]
struct PkgJson {
    #[serde(default)]
    exports: Option<Box<serde_json::value::RawValue>>,
    #[serde(default, deserialize_with = "super::null_default")]
    main: String,
    #[serde(default, deserialize_with = "super::null_default")]
    module: String,
}

pub fn package_entry(d: &str, rest: &str, dev: bool) -> (String, bool) {
    if let Ok(raw) = std::fs::read(join(&[d, "package.json"])) {
        if let Ok(pkg) = serde_json::from_slice::<PkgJson>(&raw) {
            let key = if rest.is_empty() { ".".to_string() } else { format!("./{rest}") };
            if let Some(ex) = &pkg.exports {
                if ex.get() != "null" {
                    if let Some(t) = match_exports(ex.get(), &key, dev) {
                        let f = join(&[d, &from_slash(t.strip_prefix("./").unwrap_or(&t))]);
                        let (x, ok) = first_file(&f);
                        if ok {
                            return (x, true);
                        }
                    }
                }
            }
            if rest.is_empty() {
                for m in [&pkg.module, &pkg.main] {
                    if m.is_empty() {
                        continue;
                    }
                    let f = join(&[d, &from_slash(m.strip_prefix("./").unwrap_or(m))]);
                    let (x, ok) = first_file(&f);
                    if ok {
                        return (x, true);
                    }
                    if let Some(x) = index_file(&f) {
                        return (x, true);
                    }
                }
            }
        }
    }
    let (f, ok) = first_file(&join(&[d, &from_slash(rest)]));
    if ok {
        return (f, true);
    }
    match index_file(&f) {
        Some(x) => (x, true),
        None => (String::new(), false),
    }
}

fn index_file(d: &str) -> Option<String> {
    for n in ["index.js", "index.mjs", "index.cjs", "index.ts"] {
        let p = join(&[d, n]);
        if is_file(&p) {
            return Some(p);
        }
    }
    None
}

pub fn match_exports(raw: &str, sub: &str, dev: bool) -> Option<String> {
    let m: serde_json::Map<String, serde_json::Value> = serde_json::from_str(raw).ok()?;
    let mut best_len: isize = -1;
    let mut best = None;
    for (key, val) in &m {
        if !key.starts_with('.') {
            continue;
        }
        if key == sub {
            if let Some(t) = export_target(val, dev) {
                return Some(t);
            }
        }
        let Some(i) = key.find('*') else { continue };
        let (pre, suf) = (&key[..i], &key[i + 1..]);
        if !sub.starts_with(pre) || !sub.ends_with(suf) || sub.len() < pre.len() + suf.len() {
            continue;
        }
        let mid = &sub[pre.len()..sub.len() - suf.len()];
        if let Some(t) = export_target(val, dev) {
            if pre.len() as isize > best_len {
                best_len = pre.len() as isize;
                best = Some(t.replace('*', mid));
            }
        }
    }
    best
}

const PROD_CONDITIONS: [&str; 6] = ["browser", "svelte", "import", "module", "default", "require"];
const DEV_CONDITIONS: [&str; 7] = ["browser", "svelte", "development", "import", "module", "default", "require"];

pub fn esbuild_conditions(dev: bool) -> Option<Vec<String>> {
    if !dev {
        return None;
    }
    Some(vec!["development".into(), "module".into()])
}

fn export_target(v: &serde_json::Value, dev: bool) -> Option<String> {
    match v {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Object(m) => {
            let conds: &[&str] = if dev { &DEV_CONDITIONS } else { &PROD_CONDITIONS };
            for c in conds {
                if let Some(x) = m.get(*c) {
                    return export_target(x, dev);
                }
            }
            None
        }
        _ => None,
    }
}
