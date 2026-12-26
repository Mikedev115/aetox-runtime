//! What a project's own `vitest.config` or `vite.config` says about its tests,
//! so that `aetox-rt test` runs a project as it is. An `aetox.config.json`, where
//! there is one, is asked instead of this.
//!
//! The config is a program, so it is run: bundled with stand-ins for its
//! packages (importing vite itself would cost more than the tests) and started
//! as a job that may read the project. The answer is kept until the config, a
//! file it imports, or a variable it reads changes.

use super::{is_file, sidecar, to_slash, Alias, LoadResult, Plugin, ResolveResult, TestConfig};
use crate::cli::runner::{self, Runner};
use crate::cli::{clean, go_quote, join, path_string};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

const DRIVER: &str = include_str!("viteconf.mjs");
const STUB: &str = "aetox-config-stub";

/// In vitest's own order, its files before vite's.
pub fn find(root: &str) -> Option<String> {
    ["vitest", "vite"]
        .iter()
        .flat_map(|n| ["ts", "mts", "cts", "js", "mjs", "cjs"].iter().map(move |e| format!("{n}.config.{e}")))
        .map(|f| join(&[root, &f]))
        .find(|p| is_file(p))
}

/// Every package is one function that answers any use of it: called, awaited,
/// asked for a name. What configs really compute with is spelled out.
const STAND_IN: &str = r#"
const mark = Symbol.for("aetox.stub")
const trap = { get(t, k) {
  if (k === mark) return true
  if (k === "then" || k === "__esModule" || k === "toJSON" || typeof k === "symbol") return undefined
  return k in base ? base[k] : stub()
} }
const merge = (a, b) => {
  if (Array.isArray(a) && Array.isArray(b)) return [...a, ...b]
  if (a && b && typeof a === "object" && typeof b === "object" && !(a instanceof RegExp) && !(b instanceof RegExp)) {
    const o = { ...a }
    for (const k in b) o[k] = k in a ? merge(a[k], b[k]) : b[k]
    return o
  }
  return b === undefined ? a : b
}
const include = ["**/*.{test,spec}.?(c|m)[jt]s?(x)"], exclude = ["**/node_modules/**", "**/.git/**"]
const base = {
  defineConfig: (c) => c, defineProject: (c) => c, defineWorkspace: (c) => c, mergeConfig: merge,
  loadEnv: () => ({}), searchForWorkspaceRoot: (d) => d, normalizePath: (p) => p.replaceAll("\\", "/"),
  configDefaults: { include, exclude, coverage: { exclude: [], include: [] } }, defaultExclude: exclude, defaultInclude: include,
}
function stub() { const f = function () { return stub() }; Object.setPrototypeOf(f, new Proxy(function () {}, trap)); return f }
module.exports = stub()
"#;

static LOCAL: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r#"(?:\bfrom\s*|\bimport\s*\(?\s*|\brequire\s*\(\s*)["'](\.{1,2}/[^"'\n]+)["']"#).unwrap());
static ENV: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"process\.env\.(\w+)").unwrap());

/// The config and what it imports from beside it, with the variables they name.
fn inputs(file: &str, seen: &mut BTreeMap<String, String>, env: &mut BTreeMap<String, String>) {
    if seen.len() > 200 || seen.contains_key(file) {
        return;
    }
    let Ok(text) = std::fs::read_to_string(file) else { return };
    seen.insert(file.to_string(), text.clone());
    for c in ENV.captures_iter(&text) {
        env.insert(c[1].to_string(), std::env::var(&c[1]).unwrap_or_default());
    }
    let dir = path_string(Path::new(file).parent().unwrap_or(Path::new("")));
    for c in LOCAL.captures_iter(&text) {
        let p = clean(&join(&[&dir, &super::from_slash(&c[1])]));
        for e in ["", ".ts", ".mts", ".js", ".mjs", ".json", "/index.ts", "/index.js"] {
            let p = format!("{p}{}", super::from_slash(e));
            if is_file(&p) {
                inputs(&p, seen, env);
                break;
            }
        }
    }
}

/// Changes when a source file comes, goes or is written: an own hook was asked
/// about the names those files import.
fn sources(dir: &Path, n: &mut u64, sum: &mut u64) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(md) = e.metadata() else { continue };
        if md.is_dir() {
            if !["node_modules", "dist", "build", "coverage"].contains(&name.as_str()) && !name.starts_with('.') {
                sources(&e.path(), n, sum);
            }
        } else {
            *n += 1;
            let t = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as u64);
            *sum = sum.wrapping_mul(31).wrapping_add(t ^ md.len());
        }
    }
}

#[derive(serde::Deserialize, serde::Serialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
struct Said {
    options: serde_json::Map<String, serde_json::Value>,
    vitest: bool,
    globals: bool,
    pass_with_no_tests: bool,
    setup_files: Vec<String>,
    environment: String,
    include: Vec<String>,
    exclude: Vec<String>,
    define: BTreeMap<String, String>,
    alias: Vec<Alias>,
    exact: BTreeMap<String, String>,
    dedupe: Vec<String>,
    hooks: bool,
    #[serde(default)]
    stamp: String,
}

static ASKED: LazyLock<Mutex<BTreeMap<String, TestConfig>>> = LazyLock::new(Default::default);

/// The answer for `root`; empty where there is no config. One that cannot be run
/// is said once and taken as empty.
pub fn read(root: &str) -> TestConfig {
    // Held for the whole reading: the builders all ask at once, one answers.
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = asked.get(root) {
        return c.clone();
    }
    let file = find(root);
    let own = file.as_deref().is_some_and(|f| crate::cli::base(f).starts_with("vitest."));
    let said = match file {
        None => Said::default(),
        Some(file) => ask(root, &file).unwrap_or_else(|e| {
            crate::cli::failf(format!("test: {} could not be read ({}); an aetox.config.json can say what the tests need", file, e));
            Said::default()
        }),
    };
    let c = TestConfig {
        resolve: Vec::new(),
        vitest: own || said.vitest,
        globals: said.globals,
        pass_with_no_tests: said.pass_with_no_tests,
        setup_files: said.setup_files,
        environment: said.environment,
        include: said.include,
        exclude: said.exclude,
        define: said.define,
        alias: said.alias,
        exact: said.exact,
        dedupe: said.dedupe,
        options: said.options,
    };
    asked.insert(root.to_string(), c.clone());
    c
}

fn ask(root: &str, file: &str) -> Result<Said, String> {
    let (mut files, mut env) = (BTreeMap::new(), BTreeMap::new());
    inputs(file, &mut files, &mut env);
    let id = {
        let text = format!("{}|{}|{:?}|{:?}", DRIVER, STAND_IN, files, env);
        let d = ring::digest::digest(&ring::digest::SHA256, text.as_bytes());
        d.as_ref()[..8].iter().map(|b| format!("{b:02x}")).collect::<String>()
    };
    let stamp = || {
        let (mut n, mut sum) = (0, 0);
        sources(Path::new(root), &mut n, &mut sum);
        format!("{n}-{sum:x}")
    };
    let home = join(&[root, ".aetox-rt", "config"]);
    let kept = join(&[&home, &format!("{id}.json")]);
    let last = std::fs::read(&kept).ok().and_then(|b| serde_json::from_slice::<Said>(&b).ok());
    if let Some(s) = last {
        if !s.hooks || s.stamp == stamp() {
            return Ok(s);
        }
    }
    std::fs::create_dir_all(&home).map_err(|e| crate::cli::io_err_op("mkdir", Path::new(&home), &e))?;
    let mut said = run(root, file, &home, &id)?;
    if said.hooks {
        said.stamp = stamp();
    }
    // Whole or not at all; a second run may be reading.
    let new = join(&[&home, &format!("{id}.{}", std::process::id())]);
    if let Ok(b) = serde_json::to_vec(&said) {
        let _ = std::fs::write(&new, b).and_then(|()| std::fs::rename(&new, &kept));
    }
    Ok(said)
}

fn run(root: &str, file: &str, home: &str, id: &str) -> Result<Said, String> {
    let me = std::process::id();
    let bundle = join(&[home, &format!("{id}.{me}.mjs")]);
    let driver = join(&[home, &format!("driver.{me}.mjs")]);
    struct Gone(Vec<String>);
    impl Drop for Gone {
        fn drop(&mut self) {
            for f in &self.0 {
                let _ = std::fs::remove_file(f);
            }
        }
    }
    let _gone = Gone(vec![bundle.clone(), driver.clone()]);
    // Each file of the config has its own place, as it has before bundling.
    let place = Plugin::new("aetox-config-place").load(r"\.[cm]?[jt]s$", "", |a, _| {
        if a.namespace != "file" {
            return Ok(LoadResult::default());
        }
        let src = super::read_string(&a.path)?;
        let d = path_string(Path::new(&a.path).parent().unwrap_or(Path::new("")));
        let url = format!("file:///{}", to_slash(&a.path).trim_start_matches('/'));
        let mut head = String::new();
        for (name, v) in [("__dirname", &d), ("__filename", &a.path)] {
            if src.contains(name) && !regex::Regex::new(&format!(r"\b(?:const|let|var)\s+{name}\b")).unwrap().is_match(&src) {
                head.push_str(&format!("const {name} = {};", go_quote(v)));
            }
        }
        let src = src
            .replace("import.meta.url", &go_quote(&url))
            .replace("import.meta.dirname", &go_quote(&d))
            .replace("import.meta.filename", &go_quote(&a.path));
        let loader = if a.path.ends_with("ts") { "ts" } else { "js" };
        Ok(LoadResult::text(format!("{head}{src}"), loader).dir(&d))
    });
    let stubs = Plugin::new("aetox-config-stubs")
        .resolve(r"^[^./\\]", "", |a, _| {
            let abs = a.path.len() > 1 && a.path.as_bytes()[1] == b':';
            if abs || a.kind == "entry-point" {
                return Ok(ResolveResult::default());
            }
            let name = a.path.strip_prefix("node:").unwrap_or(&a.path);
            if a.path.starts_with("node:") || crate::loader::is_node_builtin(name) {
                return Ok(ResolveResult { path: format!("node:{name}"), external: true, ..Default::default() });
            }
            Ok(ResolveResult { path: a.path.clone(), namespace: STUB.into(), ..Default::default() })
        })
        .load(".*", STUB, |_, _| Ok(LoadResult::text(STAND_IN.into(), "js")));
    let opt = sidecar::BuildOptions {
        abs_working_dir: root.to_string(),
        entry_points: vec![file.to_string()],
        outfile: bundle.clone(),
        bundle: true,
        format: "esm".into(),
        platform: "node".into(),
        target: "es2022".into(),
        plugins: vec![stubs, place],
        write: true,
        ..Default::default()
    };
    let res = sidecar::build_for(&None, &opt);
    if let Some(e) = res.errors.first() {
        return Err(sidecar::format_message(e));
    }
    std::fs::write(&driver, DRIVER).map_err(|e| crate::cli::io_err_op("open", Path::new(&driver), &e))?;
    let said: Arc<Mutex<Vec<String>>> = Default::default();
    let sink = said.clone();
    let mut grant = vec![root.to_string()];
    grant.extend(super::linked_modules(root));
    let mut rn = Runner::new(runner::Options {
        rtd_path: std::env::current_exe().map_err(|e| e.to_string())?,
        cwd: root.to_string(),
        timeout: Duration::from_secs(30),
        heap_mb: 512,
        allow_fs: grant,
        allow_env: vec!["*".into()],
        on_event: Some(Arc::new(move |line: &str| {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
                if v["ev"] == "out" {
                    sink.lock().unwrap().push(v["text"].as_str().unwrap_or("").to_string());
                }
            }
        })),
        ..Default::default()
    });
    let term = rn.job(&driver, &[bundle.clone(), root.to_string()]);
    rn.close();
    if term.ev != "job.result" {
        let why = [&term.message, &term.reason, &term.internal].into_iter().find(|s| !s.is_empty()).cloned();
        return Err(why.unwrap_or_else(|| term.ev.clone()));
    }
    let said = said.lock().unwrap();
    said.last().ok_or("it said nothing".to_string()).and_then(|l| serde_json::from_str(l).map_err(|e| e.to_string()))
}

/// `automatic` where the project does not import React for its JSX: its config has
/// the React plugin, or its tsconfig leaves JSX to somebody else, as Next's does.
pub fn jsx(root: &str) -> &'static str {
    static SEEN: LazyLock<Mutex<BTreeMap<String, bool>>> = LazyLock::new(Default::default);
    static TS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r#""jsx"\s*:\s*"(?:preserve|react-jsx|react-jsxdev)""#).unwrap());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let yes = *seen.entry(root.to_string()).or_insert_with(|| {
        let has = |f: &str, t: &dyn Fn(&str) -> bool| std::fs::read_to_string(f).is_ok_and(|s| t(&s));
        find(root).is_some_and(|f| has(&f, &|s| s.contains("plugin-react")))
            || ["tsconfig.json", "tsconfig.app.json"].iter().any(|f| has(&join(&[root, f]), &|s| TS.is_match(s)))
    });
    if yes { "automatic" } else { "" }
}

/// Whether vitest would take `rel` (slashes) as a test of the project.
pub fn takes(c: &TestConfig, rel: &str) -> bool {
    let hit = |list: &[String]| list.iter().filter_map(|g| glob(g)).any(|r| r.is_match(rel));
    let default = [String::from("**/*.{test,spec}.?(c|m)[jt]s?(x)")];
    hit(if c.include.is_empty() { &default } else { &c.include }) && !hit(&c.exclude)
}

/// A glob of the kind vitest reads, as a pattern for a whole relative path.
fn glob(g: &str) -> Option<regex::Regex> {
    let g = g.strip_prefix("./").unwrap_or(g);
    let c: Vec<char> = g.chars().collect();
    let (mut o, mut i, mut close) = (String::from("^"), 0, Vec::new());
    while i < c.len() {
        let next = c.get(i + 1).copied();
        match c[i] {
            '*' if next == Some('*') => {
                i += 1;
                if c.get(i + 1) == Some(&'/') {
                    i += 1;
                    o.push_str("(?:.*/)?");
                } else {
                    o.push_str(".*");
                }
            }
            x @ ('?' | '*' | '+' | '@') if next == Some('(') => {
                o.push_str("(?:");
                close.push(if x == '@' { String::from(")") } else { format!("){x}") });
                i += 1;
            }
            '*' => o.push_str("[^/]*"),
            '?' => o.push_str("[^/]"),
            '{' => {
                o.push_str("(?:");
                close.push(")".into());
            }
            '}' | ')' if !close.is_empty() => o.push_str(&close.pop()?),
            ',' | '|' if !close.is_empty() => o.push('|'),
            '[' => {
                let end = c[i..].iter().position(|x| *x == ']')? + i;
                let set: String = c[i + 1..end].iter().collect();
                o.push_str(&format!("[{}]", set.replacen('!', "^", usize::from(set.starts_with('!')))));
                i = end;
            }
            x => o.push_str(&regex::escape(&x.to_string())),
        }
        i += 1;
    }
    regex::Regex::new(&(o + "$")).ok()
}

/// Every test of the project, the way `vitest run` finds them.
pub fn tests_of(root: &str) -> Vec<String> {
    let c = super::read_config(root).unwrap_or_default().test;
    let found = tests_in(&c, root, root);
    found.iter().filter_map(|p| Path::new(p).strip_prefix(root).ok()).map(path_string).collect()
}

/// The tests below `dir`, a folder of the project at `root` or that project.
pub fn tests_in(c: &TestConfig, root: &str, dir: &str) -> Vec<String> {
    fn walk(dir: &Path, root: &Path, c: &TestConfig, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                if name != "node_modules" && name != ".git" && name != ".aetox-rt" {
                    walk(&p, root, c, out);
                }
            } else if p.strip_prefix(root).is_ok_and(|r| takes(c, &to_slash(&path_string(r)))) {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    walk(Path::new(dir), Path::new(root), c, &mut out);
    out.sort();
    out.iter().map(|p| path_string(p)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_are_read_as_vitest_reads_them() {
        let c = TestConfig::default();
        for (f, want) in [("src/a.test.ts", true), ("a.spec.tsx", true), ("x/y/b.test.mjs", true), ("a.ts", false), ("a.test.css", false), ("test/a.js", false)] {
            assert_eq!(takes(&c, f), want, "{f}");
        }
        let c = TestConfig { include: vec!["src/**/*.test.{ts,tsx}".into()], exclude: vec!["**/slow/**".into()], ..Default::default() };
        for (f, want) in [("src/a.test.ts", true), ("src/x/y.test.tsx", true), ("lib/a.test.ts", false), ("src/slow/a.test.ts", false), ("src/a.test.js", false)] {
            assert_eq!(takes(&c, f), want, "{f}");
        }
    }
}
