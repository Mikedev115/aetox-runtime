//! vitest's module tricks at bundle time: `vi.mock` and `vi.hoisted`,
//! live bindings for `vi.spyOn(ns, 'name')`, epoch imports for
//! `vi.resetModules`, and the `__esm` helper patch that lets a reset re-run
//! module bodies.

use super::sidecar::{self, BuildOptions, LoadResult, Plugin, ResolveResult};
use super::{dir, from_slash, is_abs, is_file, join, metafile, read_string, to_slash};
use crate::cli::go_quote;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};

#[derive(Clone, Debug, Default)]
pub struct Mock {
    pub spec: String,
    pub factory: String,
    pub dir: String,
    pub hoisted: Vec<Hoisted>,
    /// The test file, and what the factory uses of it.
    pub file: String,
    pub outer: Vec<String>,
    /// The file has a `vi.doMock` of it: what stands for it is asked when it runs.
    pub late: bool,
    /// And a `vi.mock` as well, or only that.
    pub early: bool,
}

/// The mocks of one test file, placed, with their factories asking the file for
/// the names they take from it.
pub fn mocks_in(file: &str, src: &str) -> Vec<Mock> {
    let mut found = scan_mocks(src);
    let top = if found.iter().all(|m| m.factory.is_empty()) { BTreeSet::new() } else { super::scopes::top_names(file, src) };
    for m in &mut found {
        // A mock's module runs the vi.hoisted factories its own factory uses.
        let hoisted = hoisted_for(&m.factory, &m.hoisted);
        let mut own: Vec<&str> = hoisted.iter().flat_map(|h| h.names()).collect();
        own.push("vi");
        let mut outer = BTreeSet::new();
        let mut ask = |f: &str| {
            let (f, used) = super::scopes::reach(file, f, &top, &own);
            outer.extend(used);
            f
        };
        m.factory = ask(&m.factory);
        m.hoisted = hoisted.iter().map(|h| Hoisted { factory: ask(&h.factory), ..h.clone() }).collect();
        m.dir = dir(file);
        m.file = file.to_string();
        m.outer = outer.into_iter().collect();
    }
    found
}

#[derive(Clone, Debug, Default)]
pub struct Hoisted {
    pub index: usize,
    /// What stands between `const` and `=`: a name, or a pattern of names.
    pub name: String,
    pub factory: String,
}

impl Hoisted {
    fn names(&self) -> Vec<&str> {
        let list = self.name.trim_start_matches('{').trim_end_matches('}');
        list.split(',')
            .map(|p| p.split('=').next().unwrap_or("").rsplit(':').next().unwrap_or("").trim().trim_start_matches("..."))
            .filter(|n| !n.is_empty())
            .collect()
    }
}

const VITEST_MOCK_NAMESPACE: &str = "aetox-vitest-mock";
const VITEST_PROBE_NAMESPACE: &str = "aetox-vitest-probe";
const PROBE_ENTRY: &str = "aetox-vitest-probe-entry";

pub fn scan_mocks(src: &str) -> Vec<Mock> {
    let hoisted = scan_hoisted(src);
    let mut out: Vec<Mock> = Vec::new();
    for call in ["vi.mock(", "vi.doMock("] {
        let late = call == "vi.doMock(";
        let mut i = 0;
        while let Some(j) = src[i..].find(call) {
            let start = i + j + call.len();
            // `vi.mock(import('./x'), …)`, the form that has types.
            let typed = src[start..].trim_start().strip_prefix("import(").map(|r| src.len() - r.len());
            let (spec, factory, end) = match typed {
                None => parse_mock_args(src, start),
                Some(at) => {
                    let (spec, _, close) = parse_mock_args(src, at);
                    let close = close.min(src.len());
                    let rest = src[close..].trim_start();
                    if rest.starts_with(',') {
                        // The rest of the call, with a name put before it.
                        let from = src.len() - rest.len();
                        let (_, factory, n) = parse_mock_args(&format!("''{}", &src[from..]), 0);
                        (spec, factory, from + n.saturating_sub(2))
                    } else {
                        (spec, String::new(), close)
                    }
                }
            };
            if late {
                match out.iter_mut().find(|m| m.spec == spec) {
                    Some(m) => m.late = true,
                    None if spec.is_empty() => {}
                    None => out.push(Mock { spec, late, ..Default::default() }),
                }
            } else if !spec.is_empty() {
                out.push(Mock { spec, factory, hoisted: hoisted.clone(), early: true, ..Default::default() });
            }
            if end <= start {
                break;
            }
            i = end.min(src.len());
        }
    }
    out
}

/// `fs` and `node:fs` are one module, and a test may name it the other way.
fn node_twin(spec: &str) -> Option<String> {
    match spec.strip_prefix("node:") {
        Some(bare) => crate::loader::is_node_builtin(bare).then(|| bare.to_string()),
        None => crate::loader::is_node_builtin(spec).then(|| format!("node:{spec}")),
    }
}

pub fn scan_hoisted(src: &str) -> Vec<Hoisted> {
    let mut out = Vec::new();
    let mut i = 0;
    loop {
        let Some(j) = src[i..].find("vi.hoisted(") else { return out };
        let at = i + j;
        let start = at + "vi.hoisted(".len();
        let (factory, end) = parse_paren(src, start);
        out.push(Hoisted { index: out.len(), name: hoisted_name(src, at), factory });
        if end <= start {
            return out;
        }
        i = end.min(src.len());
    }
}

/// The argument text up to the `)` that closes the call opened before `i`.
pub fn parse_paren(s: &str, mut i: usize) -> (String, usize) {
    let b = s.as_bytes();
    let start = i;
    let mut depth = 0;
    while i < b.len() {
        match b[i] {
            q @ (b'\'' | b'"' | b'`') => {
                i += 1;
                while i < b.len() && b[i] != q {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            b'(' | b'[' | b'{' => depth += 1,
            c @ (b')' | b']' | b'}') => {
                if c == b')' && depth == 0 {
                    return (lossy(&b[start..i]).trim().to_string(), i + 1);
                }
                if depth > 0 {
                    depth -= 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    let e = i.min(b.len());
    (lossy(&b[start..e]).trim().to_string(), i)
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn hoisted_name(s: &str, at: usize) -> String {
    let b = s.as_bytes();
    let mut i = at as isize - 1;
    while i >= 0 && is_space_byte(b[i as usize]) {
        i -= 1;
    }
    if i < 0 || b[i as usize] != b'=' {
        return String::new();
    }
    i -= 1;
    while i >= 0 && is_space_byte(b[i as usize]) {
        i -= 1;
    }
    let end = (i + 1) as usize;
    if i >= 0 && b[i as usize] == b'}' {
        // `const { a, b: c } = vi.hoisted(...)`: the whole pattern.
        while i >= 0 && b[i as usize] != b'{' {
            i -= 1;
        }
        i -= 1;
    } else {
        while i >= 0 && is_ident_byte(b[i as usize]) {
            i -= 1;
        }
    }
    let name = &s[(i + 1) as usize..end];
    if name.is_empty() {
        return String::new();
    }
    while i >= 0 && is_space_byte(b[i as usize]) {
        i -= 1;
    }
    for kw in ["const", "let", "var"] {
        let j = i - kw.len() as isize + 1;
        if j >= 0 && &s.as_bytes()[j as usize..(i + 1) as usize] == kw.as_bytes() {
            if j > 0 && is_ident_byte(b[(j - 1) as usize]) {
                return String::new();
            }
            return name.to_string();
        }
    }
    String::new()
}

pub fn is_space_byte(b: u8) -> bool {
    b == b' ' || b == b'\t' || b == b'\n' || b == b'\r'
}

pub fn is_ident_byte(b: u8) -> bool {
    b == b'_' || b == b'$' || b.is_ascii_alphanumeric()
}

pub fn rewrite_hoisted(src: &str) -> Option<String> {
    let mut b = String::new();
    let mut last = 0;
    let mut index = 0;
    let mut i = 0;
    while let Some(j) = src[i..].find("vi.hoisted(") {
        let at = i + j;
        b.push_str(&src[last..at]);
        b.push_str(&format!("__aetoxHoist({index}, "));
        last = at + "vi.hoisted(".len();
        index += 1;
        i = last;
    }
    if index == 0 {
        return None;
    }
    b.push_str(&src[last..]);
    Some(format!("import {{ __aetoxHoist }} from \"vitest\";\n{b}"))
}

/// Go's `strconv.Unquote` for the three JS quote kinds, as far as a module
/// specifier needs.
fn unquote(q: u8, body: &str) -> Option<String> {
    if q == b'`' {
        return if body.contains('`') { None } else { Some(body.to_string()) };
    }
    if !body.contains('\\') {
        return Some(body.to_string());
    }
    let wrapped = format!("\"{}\"", if q == b'\'' { body.replace("\\'", "'").replace('"', "\\\"") } else { body.to_string() });
    serde_json::from_str::<String>(&wrapped).ok()
}

fn parse_mock_args(s: &str, mut i: usize) -> (String, String, usize) {
    let b = s.as_bytes();
    let skip = |mut k: usize| {
        while k < b.len() && is_space_byte(b[k]) {
            k += 1;
        }
        k
    };
    i = skip(i);
    if i >= b.len() || (b[i] != b'\'' && b[i] != b'"' && b[i] != b'`') {
        return (String::new(), String::new(), i);
    }
    let q = b[i];
    i += 1;
    let mut raw: Vec<u8> = Vec::new();
    while i < b.len() && b[i] != q {
        if b[i] == b'\\' && i + 1 < b.len() {
            raw.push(b[i]);
            i += 1;
        }
        raw.push(b[i]);
        i += 1;
    }
    if i >= b.len() {
        return (String::new(), String::new(), i);
    }
    let raw = lossy(&raw);
    let spec = unquote(q, &raw).unwrap_or(raw);
    i += 1;
    i = skip(i);
    if i >= b.len() || b[i] != b',' {
        while i < b.len() && b[i] != b')' {
            i += 1;
        }
        return (spec, String::new(), i + 1);
    }
    i += 1;
    i = skip(i);
    let start = i;
    let mut depth = 0i32;
    while i < b.len() {
        match b[i] {
            q @ (b'\'' | b'"' | b'`') => {
                i += 1;
                while i < b.len() && b[i] != q {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                if depth == 0 {
                    return (spec, lossy(&b[start..i]).trim().to_string(), i + 1);
                }
                depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    let e = i.min(b.len());
    (spec, lossy(&b[start..e]).trim().to_string(), i)
}

pub static ENTRY_IMPORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?m)^import "([^"]+)"$"#).unwrap());

pub fn entry_mocks(entry_src: &str) -> Vec<Mock> {
    let mut out = Vec::new();
    for m in ENTRY_IMPORT.captures_iter(entry_src) {
        let p = from_slash(&m[1]);
        let Ok(src) = read_string(&p) else { continue };
        out.extend(mocks_in(&p, &src));
    }
    out
}

fn imported_names(importer: &str, spec: &str) -> Vec<String> {
    let Ok(s) = read_string(importer) else { return Vec::new() };
    let mut seen = BTreeSet::new();
    let mut names = Vec::new();
    let mut add = |n: &str| {
        let n = n.trim();
        if n.is_empty() || !seen.insert(n.to_string()) {
            return;
        }
        names.push(n.to_string());
    };
    let re = Regex::new(&format!(r#"(?s)\bimport\s+([^;'"]*?)\s*from\s*["']{}["']"#, regex::escape(spec))).unwrap();
    for m in re.captures_iter(&s) {
        let clause = m[1].trim();
        if let Some(open) = clause.find('{') {
            if let Some(close) = clause[open..].find('}') {
                for part in clause[open + 1..open + close].split(',') {
                    let part = part.trim();
                    let mut part = part.strip_prefix("type ").unwrap_or(part).trim();
                    if let Some(i) = part.find(" as ") {
                        part = &part[..i];
                    }
                    add(part);
                }
            }
            let before = clause[..open].trim();
            let before = before.strip_suffix(',').unwrap_or(before).trim();
            if !before.is_empty() {
                add("default");
            }
            continue;
        }
        if clause.starts_with('*') {
            continue;
        }
        if !clause.is_empty() {
            add("default");
        }
    }
    names
}

#[derive(Clone, Default)]
pub struct MockProbe {
    resolved: String,
    names: Vec<String>,
    graph: BTreeSet<String>,
}

pub type MockProbes = BTreeMap<String, MockProbe>;

/// Set by a run that ends with its tests. What a module exports and imports is
/// the same for every test file that mocks it, and each time it is asked for is a
/// build of all that lies behind it. A session outlives the files, and asks again.
pub static ONE_RUN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn probe_once(m: &Mock, tmpl: &BuildOptions, svc: &Option<sidecar::Service>) -> Result<MockProbe, String> {
    type Known = HashMap<(String, String), Arc<std::sync::OnceLock<Result<MockProbe, String>>>>;
    static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Default::default);
    if !ONE_RUN.load(std::sync::atomic::Ordering::Relaxed) {
        return probe_exports(&m.dir, &m.spec, tmpl, svc);
    }
    let what = if m.spec.starts_with('.') { join(&[&m.dir, &from_slash(&m.spec)]) } else { m.spec.clone() };
    let slot = KNOWN.lock().unwrap().entry((tmpl.abs_working_dir.clone(), what)).or_default().clone();
    // Two that ask at once wait for one build.
    slot.get_or_init(|| probe_exports(&m.dir, &m.spec, tmpl, svc)).clone()
}

pub fn probe_mocks(mocks: &[Mock], tmpl: &BuildOptions, svc: &Option<sidecar::Service>) -> MockProbes {
    let mut seen = BTreeSet::new();
    let todo: Vec<&Mock> = mocks.iter().filter(|m| !m.dir.is_empty() && seen.insert(m.spec.clone())).collect();
    // Each is a build of its own, and none waits for another.
    std::thread::scope(|s| {
        let runs: Vec<_> = todo.iter().map(|m| (m, s.spawn(|| probe_once(m, tmpl, svc)))).collect();
        runs.into_iter()
            .filter_map(|(m, h)| Some((m.spec.clone(), h.join().ok()?.ok()?)))
            .filter(|(_, p)| !p.names.is_empty())
            .collect()
    })
}

fn probe_exports(d: &str, spec: &str, tmpl: &BuildOptions, svc: &Option<sidecar::Service>) -> Result<MockProbe, String> {
    let src = format!("export * from {}\n", go_quote(spec));
    let resolved: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let (r2, d2, spec2) = (resolved.clone(), d.to_string(), spec.to_string());
    let plugin = Plugin::new("aetox-vitest-probe")
        .resolve(&format!("^{}$", regex::escape(PROBE_ENTRY)), "", |_, _| {
            Ok(ResolveResult { path: PROBE_ENTRY.into(), namespace: VITEST_PROBE_NAMESPACE.into(), ..Default::default() })
        })
        .load(".*", VITEST_PROBE_NAMESPACE, move |_, ctx| {
            let r = ctx.resolve(&spec2, &d2, "entry-point");
            if !r.path.is_empty() && is_file(&r.path) {
                *r2.lock().unwrap() = r.path;
            }
            Ok(LoadResult::text(src.clone(), "js").dir(&d2))
        });
    let mut opt = tmpl.clone();
    opt.plugins = std::iter::once(plugin).chain(tmpl.plugins.iter().cloned()).collect();
    opt.entry_points = vec![PROBE_ENTRY.into()];
    opt.outfile = "probe.mjs".into();
    opt.write = false;
    opt.metafile = true;
    let res = sidecar::build_for(svc, &opt);
    if !res.errors.is_empty() {
        return Err(sidecar::format_messages(&res.errors));
    }
    let mf = metafile(&res.metafile)?;
    let mut names: Vec<String> = mf.outputs.values().flat_map(|o| o.exports.iter().cloned()).collect::<BTreeSet<_>>().into_iter().collect();
    names.sort();
    let mut graph = BTreeSet::new();
    for input in mf.inputs.keys() {
        let mut p = strip_namespace(&from_slash(input));
        if !is_abs(&p) {
            p = join(&[&opt.abs_working_dir, &p]);
        }
        graph.insert(clean_path(&p));
    }
    let resolved = resolved.lock().unwrap().clone();
    if names.is_empty() {
        names = commonjs_names(&resolved);
    }
    Ok(MockProbe { resolved, names, graph })
}

/// What a CommonJS file exports, as its text says: esbuild knows it only when it runs.
fn commonjs_names(file: &str) -> Vec<String> {
    static SAID: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"Object\.defineProperty\(exports,\s*["']([A-Za-z_$][\w$]*)["']|\bexports\.([A-Za-z_$][\w$]*)\s*="#).unwrap()
    });
    let Ok(src) = read_string(file) else { return Vec::new() };
    let all: BTreeSet<String> = SAID
        .captures_iter(&src)
        .filter_map(|c| c.get(1).or_else(|| c.get(2)))
        .map(|m| m.as_str().to_string())
        .filter(|n| n != "__esModule")
        .collect();
    all.into_iter().collect()
}

fn strip_namespace(p: &str) -> String {
    if let Some(i) = p.find(':') {
        if i > 1 && !p[..i].contains(['\\', '/']) {
            return p[i + 1..].to_string();
        }
    }
    p.to_string()
}

fn clean_path(p: &str) -> String {
    let c = crate::cli::clean(p);
    if cfg!(windows) {
        c.to_lowercase()
    } else {
        c
    }
}

static JS_IDENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z_$][\w$]*$").unwrap());
const MOCK_LOCAL: &str = "__aetoxMock";
const TOP_NAMESPACE: &str = "aetox-vitest-top";

fn write_exports(js: &mut String, names: &[String], default_expr: &str) {
    for (i, n) in names.iter().enumerate() {
        if n == "default" {
            continue;
        }
        // Never declared under its own name: the factory above may use that name
        // for something of the test's.
        if JS_IDENT.is_match(n) {
            js.push_str(&format!("const __m{i} = {}[{}]\nexport {{ __m{i} as {} }}\n", MOCK_LOCAL, go_quote(n), n));
        }
    }
    js.push_str(&format!("export default {default_expr}\n"));
}

#[derive(Clone, Default)]
struct MockTarget {
    mock: Mock,
    spec: String,
    importer: String,
    resolved: String,
    names: Vec<String>,
    original: String,
}

impl MockTarget {
    fn dir(&self) -> String {
        if !self.mock.dir.is_empty() {
            self.mock.dir.clone()
        } else {
            dir(&self.importer)
        }
    }
}

pub fn spec_tails(spec: &str) -> Vec<String> {
    let mut s = spec;
    loop {
        if let Some(r) = s.strip_prefix("./") {
            s = r;
        } else if let Some(r) = s.strip_prefix("../") {
            s = r;
        } else {
            break;
        }
    }
    let segs: Vec<&str> = s.split('/').collect();
    (0..segs.len().saturating_sub(1)).map(|i| segs[i..].join("/")).collect()
}

#[derive(Default)]
struct MockState {
    by_path: HashMap<String, MockTarget>,
    resolved: HashMap<String, String>,
}

/// One file under one name, whichever link or address led to it: a test may mock a
/// package of another package by the path of its file.
fn real_file(p: &str) -> String {
    let p = match url::Url::parse(p) {
        Ok(u) if u.scheme() == "file" => u.to_file_path().map(|f| crate::cli::path_string(&f)).unwrap_or_else(|_| p.to_string()),
        _ => p.to_string(),
    };
    match std::fs::canonicalize(&p) {
        Ok(r) if is_abs(&p) => {
            let r = crate::cli::path_string(&r);
            r.strip_prefix(r"\\?\").filter(|s| !s.starts_with("UNC")).unwrap_or(&r).to_string()
        }
        _ => p,
    }
}

/// The file node loads for `spec` from a file in `dir`.
fn node_file(spec: &str, dir: &str) -> Option<String> {
    let real = real_file(dir);
    let at = Path::new(&real);
    match crate::loader::resolve(spec, Some(&at.join("entry.mjs")), at, at) {
        Ok(crate::loader::Resolved::File(f)) => Some(real_file(&crate::cli::path_string(&f))),
        _ => None,
    }
}

pub fn mock_plugin(mocks: &[Mock], probes: &MockProbes, find: &super::Finder) -> Plugin {
    let mut by_spec: HashMap<String, Mock> = HashMap::new();
    for m in mocks {
        if let Some(twin) = node_twin(&m.spec) {
            by_spec.entry(twin).or_insert_with(|| m.clone());
        }
        by_spec.insert(m.spec.clone(), m.clone());
    }
    let mut by_resolved: HashMap<String, MockProbe> = HashMap::new();
    let mut by_spec_path: HashMap<String, Mock> = HashMap::new();
    for m in mocks {
        if let Some(p) = probes.get(&m.spec) {
            let real = real_file(&p.resolved);
            if !p.resolved.is_empty() && !by_resolved.contains_key(&real) {
                by_resolved.insert(real.clone(), p.clone());
                by_spec_path.insert(real, m.clone());
            }
        }
    }
    let mut by_tail: HashMap<String, Mock> = HashMap::new();
    for m in mocks {
        for t in spec_tails(&m.spec) {
            by_tail.entry(t).or_insert_with(|| m.clone());
        }
    }
    let plugin = Plugin::new("aetox-vitest-mock");
    if by_spec.is_empty() {
        return plugin;
    }
    let probes = probes.clone();
    let find = find.clone();
    let st: Arc<Mutex<MockState>> = Arc::new(Mutex::new(MockState::default()));
    let st2 = st.clone();
    let mock_for_tail = move |p: &str| -> Option<Mock> { spec_tails(p).iter().find_map(|t| by_tail.get(t).cloned()) };
    let from_real_graph = {
        let probes = probes.clone();
        move |spec: &str, importer: &str| probes.get(spec).is_some_and(|p| p.graph.contains(&clean_path(importer)))
    };
    let answer = {
        let st = st.clone();
        move |t: MockTarget| -> ResolveResult {
            let path = if t.resolved.is_empty() { format!("{}\x00{}", t.spec, t.importer) } else { t.resolved.clone() };
            st.lock().unwrap().by_path.entry(path.clone()).or_insert(t);
            ResolveResult { path, namespace: VITEST_MOCK_NAMESPACE.into(), ..Default::default() }
        }
    };
    plugin
        .resolve(".*", "", move |args, ctx| {
            if args.namespace == VITEST_MOCK_NAMESPACE || args.namespace == super::loaders::INTEROP || args.importer.is_empty() {
                return Ok(ResolveResult::default());
            }
            let d = dir(&args.importer);
            if let Some(m) = by_spec.get(&args.path) {
                if from_real_graph(&args.path, &args.importer) {
                    return Ok(ResolveResult::default());
                }
                let mut t = MockTarget { mock: m.clone(), spec: args.path.clone(), importer: args.importer.clone(), ..Default::default() };
                if let Some(p) = probes.get(&args.path) {
                    if !p.resolved.is_empty() {
                        t.resolved = p.resolved.clone();
                        t.names = p.names.clone();
                    }
                }
                return Ok(answer(t));
            }
            if by_resolved.is_empty() && mock_for_tail(&args.path).is_none() {
                return Ok(ResolveResult::default());
            }
            let key = format!("{}\x00{}", d, args.path);
            // Two files of one folder may ask for the same name at once; both
            // get the answer. The question below comes back here without an
            // importer and is let through above.
            let cached = st.lock().unwrap().resolved.get(&key).cloned();
            let abs = match cached {
                Some(a) => a,
                None => {
                    let path = find.file(&args.path, &d).unwrap_or_else(|| find.ask(&args.path, &d, "entry-point", ctx).path);
                    let mut path = real_file(&path);
                    // A mock may name the file of a package, and the one node takes for
                    // it: esbuild takes another where a package has one for bundlers.
                    if !by_resolved.contains_key(&path) && !args.path.starts_with('.') && !is_abs(&args.path) {
                        let f = node_file(&args.path, &d);
                        if super::debug() {
                            eprintln!("mock: {} from {d}: {path}, node {f:?}, mocked {:?}", args.path, by_resolved.keys());
                        }
                        if let Some(f) = f.filter(|f| by_resolved.contains_key(f)) {
                            path = f;
                        }
                    }
                    st.lock().unwrap().resolved.insert(key, path.clone());
                    path
                }
            };
            let Some(p) = by_resolved.get(&abs) else {
                if let Some(m) = mock_for_tail(&args.path) {
                    return Ok(answer(MockTarget {
                        mock: m,
                        spec: args.path.clone(),
                        importer: args.importer.clone(),
                        original: abs,
                        ..Default::default()
                    }));
                }
                return Ok(ResolveResult::default());
            };
            if let Some(m) = by_spec_path.get(&abs) {
                if from_real_graph(&m.spec, &args.importer) {
                    return Ok(ResolveResult::default());
                }
            }
            Ok(answer(MockTarget {
                mock: by_spec_path.get(&abs).cloned().unwrap_or_default(),
                spec: args.path.clone(),
                importer: args.importer.clone(),
                resolved: p.resolved.clone(),
                names: p.names.clone(),
                original: String::new(),
            }))
        })
        .load(".*", VITEST_MOCK_NAMESPACE, move |args, _| {
            let t = st2.lock().unwrap().by_path.get(&args.path).cloned().unwrap_or_default();
            let out = mock_module_source(&t);
            // Only a factory that holds JSX is read as such: there a `<T>x` is a tag.
            let f = &t.mock.factory;
            let loader = if f.contains("/>") || f.contains("</") { "tsx" } else { "ts" };
            Ok(LoadResult::text(out, loader).dir(&t.dir()))
        })
}

fn mock_module_source(t: &MockTarget) -> String {
    let m = &t.mock;
    let mut js = String::new();
    let mut names = t.names.clone();
    if t.resolved.is_empty() {
        names.extend(imported_names(&t.importer, &t.spec));
    }
    let original = if !t.original.is_empty() {
        t.original.clone()
    } else if !t.resolved.is_empty() {
        t.resolved.clone()
    } else {
        t.spec.clone()
    };
    // One double for all who import it, by whatever name.
    let key = if !t.resolved.is_empty() {
        t.resolved.clone()
    } else if !t.original.is_empty() {
        t.original.clone()
    } else if t.spec.starts_with('.') {
        join(&[&dir(&t.importer), &from_slash(&t.spec)])
    } else {
        t.spec.trim_start_matches("node:").to_string()
    };
    let once = |make: &str| format!("await globalThis.__aetoxOnce({}, {make})", go_quote(&key));
    if m.late {
        names.push("default".into());
        let names = unique_sorted(names);
        js.push_str("import { vi, __aetoxAutomock, __aetoxRegisterActual } from 'vitest'\n");
        if !m.outer.is_empty() {
            js.push_str(&super::scopes::asks(&m.file));
        }
        for h in &hoisted_for(&m.factory, &m.hoisted) {
            js.push_str(&format!("const {} = __aetoxHoist({}, {})\n", h.name, h.index, h.factory));
        }
        if !hoisted_for(&m.factory, &m.hoisted).is_empty() {
            js.insert_str(0, "import { __aetoxHoist } from 'vitest'\n");
        }
        let auto = format!("__aetoxAutomock(await __aetoxImportOriginal(), {})", json_array(&names));
        let early = if !m.early {
            "await __aetoxImportOriginal()".to_string()
        } else if m.factory.is_empty() {
            auto.clone()
        } else {
            once(&format!("() => ({})(__aetoxImportOriginal)", m.factory))
        };
        js.push_str(&format!(
            "const __aetoxImportOriginal = () => import({})\n__aetoxRegisterActual({}, __aetoxImportOriginal)\n\
             const __late = globalThis.__aetoxLate({})\n\
             const {MOCK_LOCAL} = !__late ? {early} : __late.real ? await __aetoxImportOriginal() : \
             __late.factory ? await (__late.made ??= __late.factory(__aetoxImportOriginal)) : {auto}\n",
            go_quote(&original), go_quote(&m.spec), go_quote(&m.spec)
        ));
        write_exports(&mut js, &names, &default_of(MOCK_LOCAL));
        return js;
    }
    if m.factory.is_empty() {
        names.push("default".into());
        let names = unique_sorted(names);
        js.push_str("import { __aetoxAutomock } from 'vitest'\n");
        js.push_str(&format!("import * as __aetoxOriginal from {}\n", go_quote(&original)));
        js.push_str(&format!("const {} = __aetoxAutomock(__aetoxOriginal, {})\n", MOCK_LOCAL, json_array(&names)));
        write_exports(&mut js, &names, &format!("{MOCK_LOCAL}.default"));
        return js;
    }
    let hoisted = hoisted_for(&m.factory, &m.hoisted);
    js.push_str("import { vi, __aetoxRegisterActual");
    if !hoisted.is_empty() {
        js.push_str(", __aetoxHoist");
    }
    js.push_str(" } from 'vitest'\n");
    if !m.outer.is_empty() {
        js.push_str(&super::scopes::asks(&m.file));
    }
    for h in &hoisted {
        js.push_str(&format!("const {} = __aetoxHoist({}, {})\n", h.name, h.index, h.factory));
    }
    let wanted = wants_original(m);
    if wanted == Wanted::Never {
        // Nobody asks for the real one, and then it does not run: what it does when it
        // is loaded, and what it imports, is no part of the test.
        js.push_str("const __aetoxImportOriginal = undefined\n");
    } else if wanted == Wanted::Now && !t.resolved.is_empty() {
        js.push_str(&format!("import * as __aetoxOriginal from {}\n", go_quote(&original)));
        js.push_str("const __aetoxImportOriginal = () => Promise.resolve(__aetoxOriginal)\n");
    } else {
        js.push_str(&format!("const __aetoxImportOriginal = () => import({})\n", go_quote(&original)));
    }
    if wanted != Wanted::Never {
        js.push_str(&format!("__aetoxRegisterActual({}, __aetoxImportOriginal)\n", go_quote(&m.spec)));
    }
    js.push_str(&format!("const {MOCK_LOCAL} = {}\n", once(&format!("() => ({})(__aetoxImportOriginal)", m.factory))));
    names.push("default".into());
    write_exports(&mut js, &unique_sorted(names), &default_of(MOCK_LOCAL));
    js
}

/// When the module a factory stands in for is asked for.
#[derive(PartialEq, Clone, Copy)]
enum Wanted {
    Never,
    /// By `vi.importActual` or `vi.doUnmock`, if the test gets there.
    Perhaps,
    /// By the factory's own parameter.
    Now,
}

fn wants_original(m: &Mock) -> Wanted {
    static NO_PARAMETER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?:async\s*)?(?:function\s*[\w$]*\s*)?\(\s*\)").unwrap());
    if !NO_PARAMETER.is_match(&m.factory) {
        return Wanted::Now;
    }
    match read_string(&m.file) {
        Ok(s) if !["importActual", "unmock", "doUnmock"].iter().any(|w| s.contains(w)) => Wanted::Never,
        _ => Wanted::Perhaps,
    }
}

fn default_of(m: &str) -> String {
    format!("({m} && typeof {m} === \"object\" && \"default\" in {m} ? {m}.default : {m})")
}

fn word_re(name: &str) -> Regex {
    Regex::new(&format!(r"(^|[^A-Za-z0-9_$]){}([^A-Za-z0-9_$]|$)", regex::escape(name))).unwrap()
}

fn hoisted_for(factory: &str, all: &[Hoisted]) -> Vec<Hoisted> {
    all.iter().filter(|h| !h.factory.is_empty() && h.names().iter().any(|n| word_re(n).is_match(factory))).cloned().collect()
}

fn json_array(names: &[String]) -> String {
    crate::cli::go_escape(serde_json::to_string(names).unwrap_or_else(|_| "[]".into()))
}

fn unique_sorted(names: Vec<String>) -> Vec<String> {
    let set: BTreeSet<String> = names.into_iter().filter(|n| !n.is_empty()).collect();
    set.into_iter().collect()
}

fn lower_clean(p: &str) -> String {
    crate::cli::clean(&from_slash(p)).to_lowercase()
}

pub fn test_source_plugin(files: &BTreeSet<String>, root: &str, dev: bool) -> Plugin {
    let set: BTreeSet<String> = files.iter().map(|f| lower_clean(f)).collect();
    let root = root.to_string();
    let tops: Arc<Mutex<HashMap<String, String>>> = Arc::default();
    let said = tops.clone();
    let plugin = Plugin::new("aetox-vitest-hoisted")
        .resolve(r"\?aetox-top=\d+$", "", |args, _| {
            Ok(ResolveResult { path: args.path.clone(), namespace: TOP_NAMESPACE.into(), ..Default::default() })
        })
        .load(".*", TOP_NAMESPACE, move |args, _| {
            let js = said.lock().unwrap().get(&args.path).cloned().unwrap_or_default();
            Ok(LoadResult::text(js, "js").dir(&dir(&args.path)))
        });
    plugin.load(r"\.[cm]?[jt]sx?$", "", move |args, _| {
        if !set.contains(&lower_clean(&args.path)) {
            return Ok(LoadResult::default());
        }
        let src = read_string(&args.path)?;
        let mut changed = false;
        let given: BTreeSet<String> = mocks_in(&args.path, &src).into_iter().flat_map(|m| m.outer).collect();
        let mut out = match rewrite_hoisted(&src) {
            Some(o) => {
                changed = true;
                o
            }
            None => src,
        };
        if let Some(m) = rewrite_meta_url(&out, &args.path) {
            out = m;
            changed = true;
        }
        if let Some((ep, _)) = rewrite_epoch_imports(&out, &epoch_file(&root, &args.path, dev)) {
            out = ep;
            changed = true;
        }
        let place = super::dirname_header(&out, &args.path);
        if !place.is_empty() {
            out.insert_str(0, &place.replace('\n', " "));
            changed = true;
        }
        if let Some(js) = super::with_metadata(&root, &out, &args.path) {
            out = js;
            changed = true;
        }
        let (globbed, any) = super::rewrite_globs(&out, &args.path, &root)?;
        if any {
            out = globbed;
            changed = true;
        }
        if !given.is_empty() {
            let mut rest = given.clone();
            // From the last to the first, so that the places stay true.
            for (i, (end, names, js)) in super::scopes::gives_imports(&args.path, &out, &given).into_iter().enumerate().rev() {
                let name = format!("{}?aetox-top={i}", args.path);
                out.insert_str(end, &format!("; import {};", go_quote(&name)));
                rest.retain(|n| !names.contains(n));
                tops.lock().unwrap().insert(name, js);
            }
            if !rest.is_empty() {
                let head = super::scopes::gives(&args.path, &out, &rest);
                out.insert_str(0, &head);
            }
            changed = true;
        }
        if !changed {
            return Ok(LoadResult::default());
        }
        let loader = match crate::cli::ext(&args.path).to_lowercase().as_str() {
            ".js" | ".mjs" | ".cjs" => "js",
            ".jsx" => "jsx",
            ".tsx" => "tsx",
            _ => "ts",
        };
        Ok(LoadResult::text(out, loader).dir(&dir(&args.path)))
    })
}

pub fn test_entry_files(entries: &[String]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for e in entries {
        out.insert(crate::cli::abs_string(e));
        if let Ok(src) = read_string(e) {
            for m in ENTRY_IMPORT.captures_iter(&src) {
                out.insert(crate::cli::abs_string(&m[1]));
            }
        }
    }
    out
}

pub fn entry_test_files(entry: &str, entry_src: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::from([entry.to_string()]);
    for m in ENTRY_IMPORT.captures_iter(entry_src) {
        out.insert(from_slash(&m[1]));
    }
    out
}

/// Go's `(&url.URL{Path: p}).EscapedPath()` for a file path.
fn escape_path(p: &str) -> String {
    let mut out = String::new();
    for b in p.bytes() {
        let keep = b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'_' | b'.' | b'~' | b'$' | b'&' | b'+' | b',' | b'/' | b':' | b';' | b'=' | b'@' | b'!' | b'\'' | b'(' | b')' | b'*');
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `src` with what `import.meta` says of the place of `file`, which a bundle has lost. A
/// package is where it really is, as in Node: one of a workspace is a link in node_modules.
pub fn rewrite_meta_url(src: &str, file: &str) -> Option<String> {
    if !src.contains("import.meta") {
        return None;
    }
    let mut places = super::scopes::meta_places(file, src);
    if places.is_empty() {
        return None;
    }
    let file = if to_slash(file).contains("/node_modules/") { from_slash(&real_file(file)) } else { file.to_string() };
    let esc = escape_path(&to_slash(&file));
    let mut out = src.to_string();
    places.sort_unstable();
    for (from, to, name) in places.into_iter().rev() {
        let said = match name {
            "url" => format!("file:///{}", esc.strip_prefix('/').unwrap_or(&esc)),
            "dirname" => dir(&file),
            _ => file.clone(),
        };
        out.replace_range(from..to, &go_quote(&said));
    }
    Some(out)
}

// ---------------------------------------------------------------- live

static NAMESPACE_IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^\s*import\s+\*\s+as\s+([A-Za-z_$][A-Za-z0-9_$]*)\s+from\s+(?:'([^']+)'|"([^"]+)")"#).unwrap()
});

/// `const mod = await import('./x')`, which a test makes to spy on it.
static NAMESPACE_AWAITED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\b(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*=\s*await\s+import(?:<[^>]*>)?\(\s*(?:'([^']+)'|"([^"]+)")\s*\)"#).unwrap()
});

pub fn scan_live_spies(s: &str) -> Vec<(String, Vec<String>)> {
    // One name may stand for a different module in every test.
    let mut alias_of: BTreeSet<(String, String)> = BTreeSet::new();
    for m in NAMESPACE_IMPORT.captures_iter(s).chain(NAMESPACE_AWAITED.captures_iter(s)) {
        let spec = m.get(2).or_else(|| m.get(3)).map(|x| x.as_str()).unwrap_or("");
        alias_of.insert((m[1].to_string(), spec.to_string()));
    }
    let mut order: Vec<String> = Vec::new();
    let mut by_spec: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (alias, spec) in &alias_of {
        for name in spy_on_names(s, alias) {
            let t = by_spec.entry(spec.clone()).or_insert_with(|| {
                order.push(spec.clone());
                Vec::new()
            });
            if !t.contains(&name) {
                t.push(name);
            }
        }
    }
    order.into_iter().filter_map(|s| by_spec.remove(&s).filter(|n| !n.is_empty()).map(|n| (s, n))).collect()
}

fn spy_on_names(s: &str, alias: &str) -> Vec<String> {
    let mut out = Vec::new();
    let needle = format!("vi.spyOn({alias}");
    let b = s.as_bytes();
    let mut i = 0;
    loop {
        let Some(j) = s[i..].find(&needle) else { return out };
        let at = i + j + needle.len();
        let mut k = at;
        while k < b.len() && is_space_byte(b[k]) {
            k += 1;
        }
        if k >= b.len() || b[k] != b',' {
            i = at;
            continue;
        }
        let (arg, end) = parse_paren(s, k + 1);
        let name = first_string_literal(&arg);
        if !name.is_empty() {
            out.push(name);
        }
        if end <= at {
            return out;
        }
        i = end.min(s.len());
    }
}

fn first_string_literal(arg: &str) -> String {
    let a = arg.trim().as_bytes();
    if a.len() < 2 {
        return String::new();
    }
    let q = a[0];
    if q != b'\'' && q != b'"' && q != b'`' {
        return String::new();
    }
    let mut i = 1;
    while i < a.len() {
        if a[i] == b'\\' {
            i += 2;
            continue;
        }
        if a[i] == q {
            return lossy(&a[1..i]);
        }
        i += 1;
    }
    String::new()
}

pub fn live_targets(files: &BTreeSet<String>) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for file in files {
        if !seen.insert(file.to_lowercase()) {
            continue;
        }
        let Ok(src) = read_string(file) else { continue };
        for (spec, names) in scan_live_spies(&src) {
            let path = resolve_live_spec(&dir(file), &spec);
            if path.is_empty() {
                continue;
            }
            let list = out.entry(path).or_default();
            for n in names {
                if !list.contains(&n) {
                    list.push(n);
                }
            }
        }
    }
    out
}

const LIVE_EXTENSIONS: [&str; 8] = [".svelte.ts", ".svelte.js", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs"];

fn resolve_live_spec(d: &str, spec: &str) -> String {
    if !spec.starts_with("./") && !spec.starts_with("../") {
        return String::new();
    }
    let b = crate::cli::clean(&join(&[d, &from_slash(spec)]));
    if is_file(&b) {
        return b;
    }
    for e in LIVE_EXTENSIONS {
        let p = format!("{b}{e}");
        if is_file(&p) {
            return p;
        }
    }
    for e in LIVE_EXTENSIONS {
        let p = join(&[&b, &format!("index{e}")]);
        if is_file(&p) {
            return p;
        }
    }
    String::new()
}

const LIVE_HELPER: &str = "function __aetoxLiveCell(fn, impl) {
  return fn.__aetoxCell || (fn.__aetoxCell = { impl: impl, current: impl })
}
function __aetoxLive(fn, impl, self, args) {
  return __aetoxLiveCell(fn, impl).current.apply(self, args)
}
";

pub fn wrap_live_exports(src: &str, names: &[String]) -> Option<String> {
    if names.is_empty() {
        return None;
    }
    let mut s = src.to_string();
    let mut tail = String::new();
    let mut wrapped = 0;
    for name in names {
        let re = Regex::new(&format!(r"(?m)^export\s+(async\s+)?function\s+{}\s*\(", regex::escape(name))).unwrap();
        let Some(loc) = re.captures(&s) else {
            // The same of a function kept in a constant.
            let held = Regex::new(&format!(
                r"(?m)^export\s+const\s+{}\b([^=\n]*)=(\s*(?:async\s+|async\s*)?(?:function\b|\([^;{{}}]*\)\s*(?::[^=;{{}}]+)?=>|[\w$]+\s*=>))",
                regex::escape(name)
            ))
            .unwrap();
            if held.is_match(&s) {
                wrapped += 1;
                let imp = format!("__aetoxLiveImpl{wrapped}");
                s = held.replace(&s, format!("const {imp}${{1}}=${{2}}")).into_owned();
                tail.push_str(&format!("export function {name}(...args) {{ return __aetoxLive({name}, {imp}, this, args) }}\n"));
                tail.push_str(&format!("__aetoxLiveCell({name}, {imp});\n"));
            }
            continue;
        };
        let whole = loc.get(0).unwrap();
        let after = &s[whole.end()..];
        let open = after.find('{');
        let semi = after.find(';');
        match (open, semi) {
            (None, _) => continue,
            (Some(o), Some(se)) if se < o => continue,
            _ => {}
        }
        let imp = format!("__aetoxLiveImpl{}", wrapped + 1);
        let mut repl = format!("function {imp} (");
        if let Some(a) = loc.get(1) {
            repl = format!("{}{}", a.as_str(), repl);
        }
        let (st, en) = (whole.start(), whole.end());
        s = format!("{}{}{}", &s[..st], repl, &s[en..]);
        tail.push_str(&format!("export function {name}(...args) {{ return __aetoxLive({name}, {imp}, this, args) }}\n"));
        tail.push_str(&format!("__aetoxLiveCell({name}, {imp});\n"));
        wrapped += 1;
    }
    if wrapped == 0 {
        return None;
    }
    let mut out = format!("{LIVE_HELPER}{s}");
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&tail);
    Some(out)
}

pub fn live_plugin(targets: &BTreeMap<String, Vec<String>>) -> Plugin {
    let by_lower: HashMap<String, Vec<String>> =
        targets.iter().map(|(p, n)| (crate::cli::clean(p).to_lowercase(), n.clone())).collect();
    Plugin::new("aetox-vitest-live-bindings").load(r"\.[cm]?[jt]s$", "", move |args, _| {
        if super::svelte::is_rune_module(&crate::cli::base(&args.path)) {
            return Ok(LoadResult::default());
        }
        let Some(names) = by_lower.get(&crate::cli::clean(&args.path).to_lowercase()) else {
            return Ok(LoadResult::default());
        };
        let src = read_string(&args.path)?;
        let src = rewrite_meta_url(&src, &args.path).unwrap_or(src);
        let Some(out) = wrap_live_exports(&src, names) else { return Ok(LoadResult::default()) };
        let loader = match crate::cli::ext(&args.path).to_lowercase().as_str() {
            ".js" | ".mjs" | ".cjs" => "js",
            _ => "ts",
        };
        Ok(LoadResult::text(out, loader).dir(&dir(&args.path)))
    })
}

// ---------------------------------------------------------------- epoch

pub fn epoch_file(root: &str, test_file: &str, dev: bool) -> String {
    use sha2::{Digest, Sha256};
    let mut key = to_slash(&crate::cli::abs_string(test_file)).to_lowercase();
    if dev {
        key.push_str("#dev");
    }
    let sum = Sha256::digest(key.as_bytes());
    join(&[root, ".aetox-rt", "tmp", "epoch", &format!("epoch-{}.mjs", crate::cli::npmfetch::hex(&sum[..8]))])
}

pub fn rewrite_epoch_imports(src: &str, file: &str) -> Option<(String, Vec<String>)> {
    if !src.contains("resetModules") {
        return None;
    }
    let b = src.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut specs: Vec<String> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let quoted = go_quote(&to_slash(file));
    let mut i = 0;
    const IMP: &[u8] = b"import(";
    while let Some(k) = find(&b[i..], IMP) {
        let at = i + k;
        if (at > 0 && (is_ident_byte(b[at - 1]) || b[at - 1] == b'.')) || in_line_comment(b, at) || after_typeof(b, at) {
            out.extend_from_slice(&b[i..at + IMP.len()]);
            i = at + IMP.len();
            continue;
        }
        let mut j = at + IMP.len();
        while j < b.len() && is_space_byte(b[j]) {
            j += 1;
        }
        if j >= b.len() || (b[j] != b'\'' && b[j] != b'"') {
            out.extend_from_slice(&b[i..j]);
            i = j;
            continue;
        }
        let q = b[j];
        let e = b[j + 1..].iter().position(|&c| c == q);
        let Some(e) = e.filter(|&e| !b[j + 1..j + 1 + e].contains(&b'\n')) else {
            out.extend_from_slice(&b[i..j + 1]);
            i = j + 1;
            continue;
        };
        let spec = lossy(&b[j + 1..j + 1 + e]);
        let mut c = j + 1 + e + 1;
        while c < b.len() && is_space_byte(b[c]) {
            c += 1;
        }
        if c >= b.len() || b[c] != b')' {
            out.extend_from_slice(&b[i..c.min(b.len())]);
            i = c.min(b.len());
            continue;
        }
        let n = *index.entry(spec.clone()).or_insert_with(|| {
            specs.push(spec.clone());
            specs.len() - 1
        });
        out.extend_from_slice(&b[i..at]);
        out.extend_from_slice(
            format!("globalThis.__aetoxEpochImport({}, {}, () => import({}))", quoted, n, go_quote(&spec)).as_bytes(),
        );
        i = c + 1;
    }
    if specs.is_empty() {
        return None;
    }
    out.extend_from_slice(&b[i..]);
    Some((lossy(&out), specs))
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

fn after_typeof(src: &[u8], at: usize) -> bool {
    let mut e = at;
    while e > 0 && (src[e - 1] == b' ' || src[e - 1] == b'\t') {
        e -= 1;
    }
    src[..e].ends_with(b"typeof")
}

fn in_line_comment(src: &[u8], at: usize) -> bool {
    let ls = src[..at].iter().rposition(|&c| c == b'\n').map(|p| p + 1).unwrap_or(0);
    let mut s = ls;
    while s < at && (src[s] == b' ' || src[s] == b'\t') {
        s += 1;
    }
    let line = &src[s..at];
    line.starts_with(b"//") || line.starts_with(b"*")
}

fn epoch_entry_source(specs: &[String]) -> String {
    specs.iter().enumerate().map(|(i, s)| format!("export * as t{} from {}\n", i, go_quote(s))).collect()
}

pub fn build_epochs(
    root: &str,
    files: &BTreeSet<String>,
    dev: bool,
    tmpl: &BuildOptions,
    plugins: &dyn Fn(&str, &str) -> Vec<Plugin>,
    svc: &Option<sidecar::Service>,
) -> Result<(), String> {
    for f in files {
        if crate::cli::base(f).starts_with("entry-") {
            continue;
        }
        let Ok(src) = read_string(f) else { continue };
        let Some((_, specs)) = rewrite_epoch_imports(&src, &epoch_file(root, f, dev)) else { continue };
        build_epoch(root, f, &specs, dev, tmpl, plugins(f, &src), svc).map_err(|e| format!("epoch bundle for {f}: {e}"))?;
    }
    Ok(())
}

fn build_epoch(root: &str, test_file: &str, specs: &[String], dev: bool, tmpl: &BuildOptions, plugins: Vec<Plugin>, svc: &Option<sidecar::Service>) -> Result<(), String> {
    let out = epoch_file(root, test_file, dev);
    let mut bo = tmpl.clone();
    bo.entry_points = Vec::new();
    bo.outdir = String::new();
    bo.outfile = out.clone();
    bo.splitting = false;
    bo.metafile = false;
    bo.write = false;
    bo.plugins = plugins;
    bo.stdin = Some(sidecar::Stdin {
        contents: epoch_entry_source(specs),
        resolve_dir: dir(test_file),
        sourcefile: format!("{}.epoch.ts", crate::cli::base(test_file)),
        loader: "ts".into(),
    });
    let res = sidecar::build_for(svc, &bo);
    if !res.errors.is_empty() {
        return Err(sidecar::format_messages(&res.errors));
    }
    std::fs::create_dir_all(dir(&out)).map_err(|e| crate::cli::io_err_op("mkdir", std::path::Path::new(&dir(&out)), &e))?;
    for f in &res.output_files {
        if f.path.is_empty() || !f.path.ends_with(".mjs") {
            continue;
        }
        let body = super::entry::with_require(configurable_exports(&f.contents));
        let tmp = format!("{}.{}.tmp", out, std::process::id());
        std::fs::write(&tmp, body).map_err(|e| crate::cli::io_err_op("open", std::path::Path::new(&tmp), &e))?;
        if let Err(e) = std::fs::rename(&tmp, &out) {
            let _ = std::fs::remove_file(&tmp);
            return Err(crate::cli::io_err_op("rename", std::path::Path::new(&tmp), &e));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- reset

const ESM_HEAD: &[u8] = b"var __esm";
const ESM_PREFIX: &str = "var ";
const ESM_BODY: &[u8] = b" = (fn, res, err) => function __init() {
  if (err) throw err[0];
  try {
    return fn && (res = (0, fn[__getOwnPropNames(fn)[0]])(fn = 0)), res;
  } catch (e) {
    throw err = [e], e;
  }
};";
const RESET_MARKER: &str = "__aetoxBundleInits";

fn helper_with_arm(name: &str) -> String {
    format!(
        "var __aetoxArms = [];\nvar __aetoxCur = null;\nvar {name} = (fn, res, err) => {{
  var first = fn;
  var used = false;
  var init = function __init() {{
    if (__aetoxCur && __aetoxCur !== init) used = true;
    if (err) throw err[0];
    var prev = __aetoxCur;
    __aetoxCur = init;
    try {{
      return fn && (res = (0, fn[__getOwnPropNames(fn)[0]])(fn = 0)), res;
    }} catch (e) {{
      throw err = [e], e;
    }} finally {{
      __aetoxCur = prev;
    }}
  }};
  var arm = function () {{
    if (used) return false;
    fn = first;
    err = void 0;
    return true;
  }};
  __aetoxArms.push(arm);
  return init;
}};
(globalThis.{RESET_MARKER} || (globalThis.{RESET_MARKER} = [])).push(__aetoxArms);"
    )
}

pub fn arm_resets(src: &[u8]) -> Result<Vec<u8>, String> {
    let Some((start, end)) = find_esm(src, 0) else { return Ok(configurable_exports(src)) };
    let mut out = Vec::with_capacity(src.len() + 512);
    out.extend_from_slice(&src[..start]);
    out.extend_from_slice(helper_with_arm(&lossy(&src[start + ESM_PREFIX.len()..end])).as_bytes());
    out.extend_from_slice(&src[end + ESM_BODY.len()..]);
    if find_esm(&out, 0).is_some() {
        return Err("esbuild's module helper was not in the shape this patch knows".into());
    }
    Ok(configurable_exports(&out))
}

static EXPORT_BODY: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    regex::bytes::Regex::new(r"\{ get: all\[([A-Za-z_$][A-Za-z0-9_$]*)\], enumerable: true \}").unwrap()
});

pub fn configurable_exports(src: &[u8]) -> Vec<u8> {
    if !EXPORT_BODY.is_match(src) {
        return src.to_vec();
    }
    EXPORT_BODY.replace_all(src, &b"{ get: all[$1], enumerable: true, configurable: true }"[..]).into_owned()
}

fn find_esm(src: &[u8], mut from: usize) -> Option<(usize, usize)> {
    loop {
        let i = from + find(&src[from..], ESM_HEAD)?;
        let mut j = i + ESM_HEAD.len();
        while j < src.len() && src[j].is_ascii_digit() {
            j += 1;
        }
        if src[j..].starts_with(ESM_BODY) {
            return Some((i, j));
        }
        from = i + ESM_HEAD.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mocks_and_hoisted() {
        let src = "const h = vi.hoisted(() => ({ a: 1 }))\nvi.mock('./x', () => ({ f: h.a }))\nvi.mock(\"y\")\n";
        let m = scan_mocks(src);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].spec, "./x");
        assert_eq!(m[0].factory, "() => ({ f: h.a })");
        assert_eq!(m[1].spec, "y");
        assert_eq!(m[0].hoisted[0].name, "h");
        assert!(rewrite_hoisted(src).unwrap().contains("__aetoxHoist(0, () =>"));
    }

    #[test]
    fn epoch_rewrite() {
        let src = "vi.resetModules()\nconst m = await import('./a')\n// import('./b')\n";
        let (out, specs) = rewrite_epoch_imports(src, "/t/e.mjs").unwrap();
        assert_eq!(specs, vec!["./a"]);
        assert!(out.contains(r#"globalThis.__aetoxEpochImport("/t/e.mjs", 0, () => import("./a"))"#));
    }

    #[test]
    fn live_wrap() {
        let out = wrap_live_exports("export function f(a) {\n  return a\n}\n", &["f".into()]).unwrap();
        assert!(out.contains("function __aetoxLiveImpl1 (a) {"));
        assert!(out.contains("export function f(...args)"));
    }

    #[test]
    fn tails() {
        assert_eq!(spec_tails("../lib/api/x"), vec!["lib/api/x", "api/x"]);
    }
}
