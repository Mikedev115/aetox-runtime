//! `check`: the project's own TypeScript compiler over the project, run as an
//! ordinary job — JavaScript from the store, reading the project through the fs
//! grant. Exit 1 when the compiler found an error, 0 when none, 2 when the check
//! could not run at all.

use super::flag::FlagSet;
use super::protocol::Event;
use super::runner::{Options, Runner};
use super::{failf, json_line, println_line};
use regex::Regex;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

/// What TypeScript has learned is kept beside the driver, so that the next check
/// reads the files that changed and those that use them.
const DRIVER: &str = r#"import ts from 'typescript'
import fs from 'node:fs'
import path from 'node:path'

const [cfgPath, cache] = process.argv.slice(-2)
const text = (m) => ts.flattenDiagnosticMessageText(m, ' ')
const first = []
let errors = 0, files = 0
const say = (d) => {
  errors++
  if (first.length >= 30) return
  const where = d.file ? d.file.fileName + ':' + (d.file.getLineAndCharacterOfPosition(d.start).line + 1) : ''
  first.push((where ? where + ' ' : '') + text(d.messageText))
}
const seen = new Set()
function check(cfgPath) {
  if (seen.has(cfgPath)) return
  seen.add(cfgPath)
  const cfg = ts.readConfigFile(cfgPath, ts.sys.readFile)
  if (cfg.error) return say(cfg.error)
  const parsed = ts.parseJsonConfigFileContent(cfg.config, ts.sys, path.dirname(cfgPath), undefined, cfgPath)
  // A config that only points at others, as vite's templates have it.
  for (const r of parsed.projectReferences ?? []) check(ts.resolveProjectReferencePath(r))
  if (!parsed.fileNames.length) return
  const options = { ...parsed.options, noEmit: true, incremental: true, composite: false, tsBuildInfoFile: path.join(cache, seen.size + '.tsbuildinfo') }
  const make = () => ts.createIncrementalProgram({ rootNames: parsed.fileNames, options, projectReferences: parsed.projectReferences, configFileParsingDiagnostics: ts.getConfigFileParsingDiagnostics(parsed) })
  const all = (p) => [...p.getConfigFileParsingDiagnostics(), ...p.getOptionsDiagnostics(), ...p.getSyntacticDiagnostics(), ...p.getGlobalDiagnostics(), ...p.getSemanticDiagnostics()]
  let p, found
  try {
    p = make()
    found = all(p)
  } catch (e) {
    // What was kept does not fit any more; without it.
    fs.rmSync(options.tsBuildInfoFile, { force: true })
    p = make()
    found = all(p)
  }
  p.emit()
  files += parsed.fileNames.length
  ts.sortAndDeduplicateDiagnostics(found).forEach((d) => d.category === ts.DiagnosticCategory.Error && say(d))
}
check(path.resolve(cfgPath))
console.log(JSON.stringify({ errors, files, first }))
"#;

static IMPORT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?:\bfrom\s*|\bimport\s*\(?\s*)["'](\.{1,2}/[^"'\n?]+)["']"#).unwrap());
static PATHS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""paths"\s*:\s*\{([^}]*)\}"#).unwrap());
static RELATIVE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""(\.{1,2}/[^"]*)""#).unwrap());
static EXTENDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""extends"\s*:\s*"(\.{1,2}/[^"]+)""#).unwrap());

/// A component the project uses from outside its own folder, if there is one.
///
/// An incremental svelte-check translates the components below the folder it is
/// given and no others. One from outside is `any` to it: the parameters of its
/// callbacks are errors that are none, and a wrong property is none that is one.
fn foreign_component(root: &str, config: &str) -> Option<String> {
    let home = Path::new(root);
    let inside = |p: &str| Path::new(p).starts_with(home);
    let from = |file: &str, spec: &str| super::clean(&super::join(&[&super::dir(file), &super::bundle::from_slash(spec)]));
    // An alias that leads out: what lies there is not followed, only assumed.
    let mut next = Some(config.to_string());
    for _ in 0..5 {
        let Some(file) = next.take() else { break };
        let Ok(text) = std::fs::read_to_string(&file) else { break };
        for block in PATHS.captures_iter(&text) {
            for to in RELATIVE.captures_iter(&block[1]) {
                let p = from(&file, to[1].trim_end_matches('*'));
                if !inside(&p) && !p.contains("node_modules") {
                    return Some(p);
                }
            }
        }
        next = EXTENDS.captures(&text).map(|c| from(&file, &c[1])).map(|p| if p.ends_with(".json") { p } else { p + ".json" });
    }
    fn sources(d: &Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                if !name.starts_with('.') && !["node_modules", "dist", "build", "coverage"].contains(&name.as_str()) {
                    sources(&e.path(), out);
                }
            } else if [".svelte", ".ts", ".js", ".mts", ".mjs"].iter().any(|x| name.ends_with(x)) {
                out.push(super::path_string(&e.path()));
            }
        }
    }
    let mut todo = Vec::new();
    sources(home, &mut todo);
    let mut seen: BTreeSet<String> = BTreeSet::new();
    while let Some(file) = todo.pop() {
        let Ok(text) = std::fs::read_to_string(&file) else { continue };
        for c in IMPORT.captures_iter(&text) {
            let p = from(&file, &c[1]);
            if inside(&p) {
                continue;
            }
            if p.ends_with(".svelte") && super::bundle::is_file(&p) {
                return Some(p);
            }
            // A script out there may use one in its turn.
            let found = ["", ".ts", ".js", "/index.ts", "/index.js"].iter().map(|e| format!("{p}{}", super::bundle::from_slash(e))).find(|p| super::bundle::is_file(p));
            if let Some(f) = found.filter(|f| seen.insert(f.clone())) {
                todo.push(f);
            }
        }
    }
    None
}

#[derive(serde::Deserialize, Default)]
pub struct CheckResult {
    #[serde(default)]
    pub errors: i64,
    #[serde(default)]
    pub files: i64,
    #[serde(default)]
    pub first: Option<Vec<String>>,
}

pub fn run_check(rtd: std::path::PathBuf, root: &str, config: &str, timeout: Duration) -> Result<CheckResult, String> {
    let timeout = if timeout.is_zero() { Duration::from_secs(300) } else { timeout };
    let tmp = super::join(&[root, ".aetox-rt", "tmp", "check"]);
    std::fs::create_dir_all(&tmp).map_err(|e| super::io_err_op("mkdir", std::path::Path::new(&tmp), &e))?;
    let drv = super::join(&[&tmp, "tscheck.mjs"]);
    std::fs::write(&drv, DRIVER).map_err(|e| super::io_err(std::path::Path::new(&drv), e))?;
    let mut cfg = if config.is_empty() {
        super::join(&[root, "tsconfig.json"])
    } else {
        config.to_string()
    };
    if !std::path::Path::new(&cfg).is_absolute() {
        cfg = super::join(&[root, &cfg]);
    }
    if std::fs::metadata(&cfg).is_err() {
        return Err(format!("no tsconfig at {}", cfg));
    }
    let svelte = super::join(&[root, "node_modules", "svelte-check"]);
    // The switch came with svelte-check 4.4. One without it is not a gain.
    let svelte = std::fs::read_to_string(super::join(&[&svelte, "dist", "src", "index.js"])).is_ok_and(|s| s.contains("--incremental")).then_some(svelte);
    let out: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = out.clone();
    let mut fs = vec![super::abs_string(root)];
    fs.extend(super::bundle::linked_modules(root));
    let mut rn = Runner::new(Options {
        rtd_path: rtd,
        cwd: root.to_string(),
        timeout,
        heap_mb: 4096,
        allow_fs: fs,
        allow_env: vec!["*".into()],
        on_event: Some(Arc::new(move |line: &str| {
            if let Some(ev) = Event::parse(line) {
                if ev.ev == "out" {
                    sink.lock().unwrap().push(ev.text);
                }
            }
        })),
        ..Default::default()
    });
    // svelte-check reads the project's vite config with all its plugins, native
    // ones too, and TypeScript 7 is a program of its own. Both are node's to
    // start where there is one; what is saved here is saved by asking them for
    // an incremental check, not by the engine.
    let root = super::abs_string(root);
    let info = super::join(&[&super::abs_string(&tmp), "tsc.tsbuildinfo"]);
    let ts = super::join(&[&root, "node_modules", "typescript"]);
    let seven = svelte.is_none() && !std::path::Path::new(&super::join(&[&ts, "lib", "typescript.js"])).exists();
    let line: Option<Vec<String>> = match &svelte {
        Some(s) => {
            let a = ["--workspace", &root, "--tsconfig", &cfg, "--output", "machine"];
            let mut l: Vec<String> = std::iter::once(super::join(&[s, "bin", "svelte-check"])).chain(a.map(String::from)).collect();
            match foreign_component(&root, &super::abs_string(&cfg)) {
                None => l.push("--incremental".into()),
                Some(f) => eprintln!("check: {f} is from outside this folder, which an incremental svelte-check cannot read; checking in full"),
            }
            Some(l)
        }
        None if seven => {
            let a = ["-p", &cfg, "--noEmit", "--pretty", "false", "--incremental", "--tsBuildInfoFile", &info];
            Some(std::iter::once(super::join(&[&ts, "bin", "tsc"])).chain(a.map(String::from)).collect())
        }
        None => None,
    };
    let read = |lines: &[String]| if svelte.is_some() { svelte_result(lines) } else { Some(tsc_result(lines)) };
    if let (Some(line), Some(node)) = (&line, super::replay::look_path("node")) {
        rn.close();
        let said = outside(&node, line, &root, timeout)?;
        return read(&said).ok_or_else(|| format!("svelte-check: {}", said.last().map_or("it said nothing", String::as_str)));
    }
    let term = match &line {
        None => rn.job(&drv, &[cfg, super::abs_string(&tmp)]),
        Some(l) => rn.job(&l[0], &l[1..]),
    };
    rn.close();
    if line.is_some() && matches!(term.ev.as_str(), "job.result" | "job.error") {
        if let Some(r) = read(&out.lock().unwrap()) {
            return Ok(r);
        }
    }
    match term.ev.as_str() {
        "job.result" => {}
        "job.error" => return Err(format!("typescript: {}", term.message)),
        "job.killed" => {
            return Err(format!(
                "typescript: killed ({}) — a project this size may need a longer --timeout",
                term.reason
            ))
        }
        _ => return Err(format!("typescript: {}", term.internal)),
    }
    let out = out.lock().unwrap();
    let Some(last) = out.last() else {
        return Err("typescript: the compiler printed no result".into());
    };
    serde_json::from_str(last).map_err(|e| format!("typescript result: {}", e))
}

/// Runs a program to its end or its limit; the lines it said.
pub fn outside(program: &std::path::Path, args: &[String], cwd: &str, limit: Duration) -> Result<Vec<String>, String> {
    use std::io::Read;
    let mut c = std::process::Command::new(program);
    c.args(args).current_dir(cwd).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::inherit());
    let mut child = c.spawn().map_err(|e| super::os_err(&e))?;
    let mut o = child.stdout.take().ok_or("no output")?;
    let reader = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = o.read_to_end(&mut b);
        String::from_utf8_lossy(&b).lines().map(String::from).collect::<Vec<_>>()
    });
    let t0 = std::time::Instant::now();
    while child.try_wait().map_err(|e| super::os_err(&e))?.is_none() {
        if t0.elapsed() > limit {
            super::rtd::kill_pid(child.id());
            let _ = child.wait();
            return Err("killed (timeout) — a project this size may need a longer --timeout".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    reader.join().map_err(|_| "its output could not be read".to_string())
}

/// `file.ts(12,3): error TS2322: message`, and errors that name no file.
fn tsc_result(lines: &[String]) -> CheckResult {
    let mut r = CheckResult { first: Some(Vec::new()), ..Default::default() };
    for l in lines {
        let Some(at) = l.find("error TS") else { continue };
        if at > 0 && !l[..at].ends_with("): ") {
            continue;
        }
        r.errors += 1;
        if let Some(f) = r.first.as_mut().filter(|f| f.len() < 30) {
            let place = l[..at].trim_end_matches(": ").split_once('(').map(|(f, p)| format!("{}:{} ", f, p.split([',', ')']).next().unwrap_or("")));
            f.push(format!("{}{}", place.unwrap_or_default(), l[at..].split_once(": ").map_or(&l[at..], |x| x.1)));
        }
    }
    r
}

/// `TIME ERROR "file" 12:3 "message"` and, at the end, `TIME COMPLETED 344 FILES 0
/// ERRORS 44 WARNINGS`. None when it did not come to an end.
fn svelte_result(lines: &[String]) -> Option<CheckResult> {
    let mut r = CheckResult { first: Some(Vec::new()), ..Default::default() };
    let mut done = false;
    for l in lines.iter().flat_map(|l| l.lines()) {
        let Some((_, l)) = l.split_once(' ') else { continue };
        if let Some(e) = l.strip_prefix("ERROR ") {
            let mut it = serde_json::Deserializer::from_str(e).into_iter::<String>();
            let file = it.next()?.ok()?;
            let rest = e[it.byte_offset()..].trim();
            let (at, message) = rest.split_once(' ')?;
            let message: String = serde_json::from_str(message).unwrap_or_else(|_| message.to_string());
            if let Some(f) = r.first.as_mut().filter(|f| f.len() < 30) {
                f.push(format!("{}:{} {}", file, at.split(':').next()?, message.replace('\n', " ")));
            }
        } else if let Some(c) = l.strip_prefix("COMPLETED ") {
            let n: Vec<i64> = c.split_whitespace().filter_map(|w| w.parse().ok()).collect();
            (r.files, r.errors, done) = (*n.first()?, *n.get(1)?, true);
        }
    }
    done.then_some(r)
}

pub fn cmd_check(args: &[String]) -> i32 {
    let mut fs = FlagSet::new();
    fs.string("project", "tsconfig.json");
    fs.string("timeout", "300s");
    if let Err(e) = fs.parse(args) {
        failf(format!("check: {}", e));
        return 2;
    }
    if fs.args().len() > 1 {
        failf("check: want one <dir>, or none for this one");
        return 2;
    }
    let d = match super::units::duration(&fs.get_str("timeout")) {
        Ok(d) => d,
        Err(e) => {
            failf(format!("check: {}", e));
            return 2;
        }
    };
    let rtd = match super::rtd::discover() {
        Ok(p) => p,
        Err(e) => {
            failf(e);
            return 2;
        }
    };
    let root = fs.args().first().cloned().unwrap_or_else(|| ".".into());
    let res = match run_check(rtd, &root, &fs.get_str("project"), d) {
        Ok(r) => r,
        Err(e) => {
            failf(format!("check: {}", e));
            return 2;
        }
    };
    #[derive(serde::Serialize)]
    struct L {
        v: i64,
        ev: &'static str,
        ok: bool,
        errors: i64,
        files: i64,
        #[serde(skip_serializing_if = "Option::is_none")]
        first: Option<Vec<String>>,
        runtime: String,
    }
    let first = res.first.filter(|f| !f.is_empty());
    println_line(&json_line(&L {
        v: super::PROTOCOL_V,
        ev: "check",
        ok: res.errors == 0,
        errors: res.errors,
        files: res.files,
        first,
        runtime: super::runtime_tag(),
    }));
    if res.errors > 0 {
        1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svelte_check_is_read() {
        let lines = ["1 START \"C:\\\\p\"", "2 WARNING \"a.svelte\" 3:4 \"w\"", "2 ERROR \"src\\\\B.svelte\" 16:9 \"Type 'string'\\nis not\"", "3 COMPLETED 344 FILES 1 ERRORS 44 WARNINGS 16 FILES_WITH_PROBLEMS"];
        let r = svelte_result(&lines.map(String::from)).unwrap();
        assert_eq!((r.files, r.errors, r.first.unwrap()), (344, 1, vec!["src\\B.svelte:16 Type 'string' is not".to_string()]));
        assert!(svelte_result(&["1 START \"x\"".into()]).is_none());
    }

    #[test]
    fn a_component_from_outside_is_found() {
        let t = super::super::mkdir_temp(None, "foreign-*").unwrap();
        let s = |p: &Path| super::super::path_string(p);
        let put = |p: &str, text: &str| {
            let p = t.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, text).unwrap();
        };
        let (app, cfg) = (s(&t.join("app")), s(&t.join("app").join("tsconfig.json")));
        let found = || foreign_component(&app, &cfg).map(|p| super::super::base(&p));
        put("app/tsconfig.json", r#"{ "compilerOptions": { "paths": { "$lib/*": ["./src/*"], "svelte": ["../node_modules/svelte"] } } }"#);
        put("app/src/A.svelte", "<script>import B from './B.svelte'; import { x } from '../../shared/state.svelte'</script>");
        put("app/src/B.svelte", "");
        put("shared/state.svelte.ts", "export const x = 1");
        assert_eq!(found(), None, "a script from outside is no component");
        put("shared/Box.svelte", "");
        put("shared/state.svelte.ts", "export { default as x } from './Box.svelte'");
        assert_eq!(found().as_deref(), Some("Box.svelte"), "through a script");
        put("shared/state.svelte.ts", "export const x = 1");
        put("app/src/B.svelte", "<script lang=\"ts\">const C = import('../../shared/Box.svelte')</script>");
        assert_eq!(found().as_deref(), Some("Box.svelte"), "straight");
        put("app/src/B.svelte", "");
        put("app/base.json", r#"{ "compilerOptions": { "paths": { "@shared/*": ["../shared/*"] } } }"#);
        put("app/tsconfig.json", r#"{ "extends": "./base" }"#);
        assert_eq!(found().as_deref(), Some("shared"), "by an alias of the config it extends");
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn tsc_is_read() {
        let r = tsc_result(&["src/a.ts(41,7): error TS2322: Type 'string' is not assignable.", "  more about it", "error TS5023: Unknown option."].map(String::from));
        assert_eq!((r.errors, r.first.unwrap()), (2, vec!["src/a.ts:41 Type 'string' is not assignable.".to_string(), "Unknown option.".to_string()]));
    }
}
