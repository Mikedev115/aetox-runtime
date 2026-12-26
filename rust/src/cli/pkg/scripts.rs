//! Lifecycle scripts (internal/pkg/scripts.go). None runs unless the caller
//! names the package (--allow-scripts); what was skipped is reported. A named
//! script runs with a short env allowlist, its own temp dir, a bounded output
//! buffer and a deadline; on Linux with bubblewrap inside a rebuilt root.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::lock::{install_path, Lockfile};
use crate::cli::{join, sandbox};

pub struct ScriptOptions<'a> {
    pub root: String,
    pub timeout: Duration,
    pub allow: Vec<String>,
    pub allow_all: bool,
    pub ignore: bool,
    pub log: super::link::Log<'a>,
    pub stderr: bool,
    pub verbose: bool,
}

#[derive(Serialize, Clone, Default)]
pub struct ScriptRun {
    pub package: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
    pub script: String,
    pub dir: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub command: String,
    pub ms: i64,
    pub code: i32,
    pub ok: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub stderr: String,
}

#[derive(Serialize, Clone, Default)]
pub struct ScriptSkip {
    pub package: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
    pub scripts: Vec<String>,
}

impl ScriptSkip {
    pub fn id(&self) -> String {
        package_id(&self.package, &self.version)
    }
}

#[derive(Serialize, Clone, Default)]
pub struct ScriptReport {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ran: Vec<ScriptRun>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<ScriptSkip>,
}

impl ScriptReport {
    pub fn ran_ids(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for r in &self.ran {
            let id = package_id(&r.package, &r.version);
            if seen.insert(id.clone()) {
                out.push(id);
            }
        }
        out
    }
    pub fn skipped_ids(&self) -> Vec<String> {
        self.skipped.iter().map(|s| s.id()).collect()
    }
}

pub fn package_id(name: &str, version: &str) -> String {
    let name = if name.is_empty() { "(the project)" } else { name };
    if version.is_empty() {
        name.to_string()
    } else {
        format!("{}@{}", name, version)
    }
}

impl ScriptOptions<'_> {
    fn allows(&self, name: &str) -> bool {
        if self.ignore {
            return false;
        }
        self.allow_all || self.allow.iter().any(|a| a == name)
    }
    fn logf(&self, s: String) {
        if let Some(l) = self.log {
            l(s);
        }
    }
}

const STDERR_LINES: usize = 20;
const DEFAULT_SCRIPT_TIMEOUT: Duration = Duration::from_secs(300);
const SCRIPT_OUTPUT_CAP: usize = 64 << 10;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Registry,
    Link,
    Root,
}

#[derive(Clone)]
struct ScriptPkg {
    path: String,
    dir: String,
    name: String,
    version: String,
    kind: Kind,
}

#[derive(Deserialize, Default)]
struct ScriptManifest {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    scripts: Option<HashMap<String, String>>,
}

impl ScriptManifest {
    fn script(&self, ev: &str) -> &str {
        self.scripts.as_ref().and_then(|m| m.get(ev)).map(|s| s.trim()).unwrap_or("")
    }
}

pub fn run_scripts(lf: &Lockfile, opt: &ScriptOptions) -> (ScriptReport, Result<(), String>) {
    let mut rep = ScriptReport::default();
    if opt.root.is_empty() {
        return (rep, Err("scripts: no project directory".into()));
    }
    for p in script_packages(lf) {
        let dir = if p.dir.is_empty() {
            opt.root.clone()
        } else {
            join(&[&opt.root, &p.dir.replace('/', std::path::MAIN_SEPARATOR_STR)])
        };
        let m = match read_script_manifest(&join(&[&dir, "package.json"])) {
            Ok(m) => m,
            Err(e) => {
                if p.kind == Kind::Root {
                    return (rep, Err(e));
                }
                opt.logf(format!("skip scripts for {}: {}", p.path, e));
                continue;
            }
        };
        let name = m.name.clone().filter(|s| !s.is_empty()).unwrap_or(p.name.clone());
        let version = m.version.clone().filter(|s| !s.is_empty()).unwrap_or(p.version.clone());
        let events: Vec<&str> = scripts_for(p.kind).iter().copied().filter(|e| !m.script(e).is_empty()).collect();
        if events.is_empty() {
            continue;
        }
        if !opt.allows(&name) {
            rep.skipped.push(ScriptSkip {
                package: name.clone(),
                version: version.clone(),
                scripts: events.iter().map(|s| s.to_string()).collect(),
            });
            opt.logf(format!(
                "scripts of {} not run: --allow-scripts does not name it",
                package_id(&name, &version)
            ));
            continue;
        }
        for ev in events {
            let (run, err) = run_script(&dir, &name, &version, ev, m.script(ev), opt);
            rep.ran.push(run);
            if let Err(e) = err {
                return (rep, Err(format!("{} {}: {}", name, ev, e)));
            }
        }
    }
    (rep, Ok(()))
}

fn scripts_for(k: Kind) -> &'static [&'static str] {
    match k {
        Kind::Root => &["preinstall", "install", "postinstall", "prepare"],
        Kind::Link => &["prepare"],
        Kind::Registry => &["preinstall", "install", "postinstall"],
    }
}

fn script_packages(lf: &Lockfile) -> Vec<ScriptPkg> {
    let mut pkgs = Vec::new();
    let mut seen = HashSet::new();
    for p in lf.paths() {
        let entry = &lf.packages[&p];
        if !install_path(&p) {
            if entry.name.is_empty() || !seen.insert(p.clone()) {
                continue;
            }
            pkgs.push(ScriptPkg {
                path: p.clone(),
                dir: p.clone(),
                name: entry.name.clone(),
                version: entry.version.clone(),
                kind: Kind::Link,
            });
            continue;
        }
        if entry.link || entry.name.is_empty() {
            continue;
        }
        pkgs.push(ScriptPkg {
            path: p.clone(),
            dir: p.clone(),
            name: entry.name.clone(),
            version: entry.version.clone(),
            kind: Kind::Registry,
        });
    }
    let mut pkgs = order_by_dependency(lf, pkgs);
    pkgs.push(ScriptPkg {
        path: String::new(),
        dir: String::new(),
        name: lf.name.clone(),
        version: lf.version.clone(),
        kind: Kind::Root,
    });
    pkgs
}

fn dep_path_of(lf: &Lockfile, dir: &str, name: &str) -> String {
    if !dir.is_empty() {
        let p = format!("{}/node_modules/{}", dir, name);
        if lf.packages.contains_key(&p) {
            return p;
        }
    }
    format!("node_modules/{}", name)
}

fn order_by_dependency(lf: &Lockfile, pkgs: Vec<ScriptPkg>) -> Vec<ScriptPkg> {
    let by_dir: HashSet<String> = pkgs.iter().map(|p| p.dir.clone()).collect();
    let mut rank: HashMap<String, usize> = HashMap::new();
    fn depth(
        lf: &Lockfile,
        by_dir: &HashSet<String>,
        rank: &mut HashMap<String, usize>,
        d: &str,
        seen: &mut HashSet<String>,
    ) -> usize {
        if let Some(r) = rank.get(d) {
            return *r;
        }
        if !seen.insert(d.to_string()) {
            return 0;
        }
        let mut best = 0;
        if let Some(entry) = lf.packages.get(d) {
            for name in entry.deps().keys() {
                let dp = dep_path_of(lf, d, name);
                let answered = (!d.is_empty() && lf.packages.contains_key(&format!("{}/node_modules/{}", d, name)))
                    || lf.packages.contains_key(&format!("node_modules/{}", name));
                if !answered || !install_path(&dp) || !by_dir.contains(&dp) {
                    continue;
                }
                let x = depth(lf, by_dir, rank, &dp, seen);
                if x + 1 > best {
                    best = x + 1;
                }
            }
        }
        seen.remove(d);
        rank.insert(d.to_string(), best);
        best
    }
    for p in &pkgs {
        depth(lf, &by_dir, &mut rank, &p.dir, &mut HashSet::new());
    }
    let mut out = pkgs;
    out.sort_by(|a, b| rank[&a.dir].cmp(&rank[&b.dir]).then_with(|| a.dir.cmp(&b.dir)));
    out
}

fn read_script_manifest(p: &str) -> Result<ScriptManifest, String> {
    let b = std::fs::read(p).map_err(|e| format!("read {}: {}", p, crate::cli::io_err(std::path::Path::new(p), e)))?;
    serde_json::from_slice(&b).map_err(|e| format!("{} is not JSON: {}", p, e))
}

struct Bounded {
    buf: Vec<u8>,
}
impl Bounded {
    fn write(&mut self, p: &[u8]) {
        self.buf.extend_from_slice(p);
        if self.buf.len() > SCRIPT_OUTPUT_CAP {
            let cut = self.buf.len() - SCRIPT_OUTPUT_CAP;
            self.buf.drain(..cut);
        }
    }
}

fn run_script(dir: &str, pkg: &str, version: &str, name: &str, body: &str, opt: &ScriptOptions) -> (ScriptRun, Result<(), String>) {
    let mut run = ScriptRun {
        package: pkg.into(),
        version: version.into(),
        script: name.into(),
        dir: crate::cli::to_slash(dir),
        command: body.into(),
        ..Default::default()
    };
    let start = Instant::now();
    let (tmp, cleanup) = script_temp(&opt.root, pkg);
    let _g = scopeguard(cleanup);
    let env = script_env(dir, &opt.root, pkg, name, body, &tmp);
    let (shell, args) = script_command(body);
    let mut argv = vec![shell];
    argv.extend(args);
    let argv = match confine_script(argv, pkg, dir, &opt.root, &tmp, &env, opt) {
        Ok(a) => a,
        Err(e) => {
            run.ms = start.elapsed().as_millis() as i64;
            run.code = -1;
            run.error = e.trim().to_string();
            let msg = format!("{} {} {}", pkg, name, run.error);
            return (run, Err(msg));
        }
    };
    let timeout = if opt.timeout.is_zero() { DEFAULT_SCRIPT_TIMEOUT } else { opt.timeout };
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..])
        .current_dir(dir)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for kv in &env {
        if let Some((k, v)) = kv.split_once('=') {
            cmd.env(k, v);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let out = Arc::new(Mutex::new(Bounded { buf: Vec::new() }));
    let status = match cmd.spawn() {
        Err(e) => Err(format!("exec: {}: {}", crate::cli::go_quote(&argv[0]), crate::cli::os_err(&e))),
        Ok(mut child) => {
            let pid = child.id();
            let mut readers = Vec::new();
            let verbose = opt.verbose && opt.stderr;
            for r in [
                child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>),
                child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>),
            ]
            .into_iter()
            .flatten()
            {
                let out = out.clone();
                readers.push(std::thread::spawn(move || {
                    let mut r = r;
                    let mut b = [0u8; 8192];
                    while let Ok(n) = r.read(&mut b) {
                        if n == 0 {
                            break;
                        }
                        if verbose {
                            use std::io::Write;
                            let _ = crate::out::stderr().write_all(&b[..n]);
                        }
                        out.lock().unwrap().write(&b[..n]);
                    }
                }));
            }
            let st = loop {
                match child.try_wait() {
                    Ok(Some(s)) => break Ok(s),
                    Ok(None) => {}
                    Err(e) => break Err(e.to_string()),
                }
                if start.elapsed() >= timeout {
                    crate::cli::rtd::kill_pid(pid);
                    break child.wait().map_err(|e| e.to_string());
                }
                std::thread::sleep(Duration::from_millis(10));
            };
            for r in readers {
                let _ = r.join();
            }
            st
        }
    };
    run.ms = start.elapsed().as_millis() as i64;
    run.stderr = last_lines(&String::from_utf8_lossy(&out.lock().unwrap().buf), STDERR_LINES);
    let failed = match status {
        Ok(s) if s.success() => None,
        Ok(s) => {
            run.code = crate::cli::exit_code(&s);
            run.error = format!("exited with code {}", run.code);
            Some(())
        }
        Err(e) => {
            run.code = -1;
            run.error = e.trim().to_string();
            Some(())
        }
    };
    if failed.is_some() {
        if !run.stderr.is_empty() && opt.stderr {
            eprintln!("aetox-rt install: {} {} failed: {}\n{}", pkg, name, run.error, run.stderr);
        }
        let msg = format!("{} {} {} ({}ms)", pkg, name, run.error, run.ms);
        return (run, Err(msg));
    }
    run.ok = true;
    opt.logf(format!("ran {} {} ({}ms){}", pkg, name, run.ms, first_line(&run.stderr)));
    (run, Ok(()))
}

struct Guard(Option<String>);
impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(d) = &self.0 {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}
fn scopeguard(d: Option<String>) -> Guard {
    Guard(d)
}

fn confine_script(
    argv: Vec<String>,
    pkg: &str,
    dir: &str,
    root: &str,
    tmp: &str,
    env: &[String],
    opt: &ScriptOptions,
) -> Result<Vec<String>, String> {
    let (backend, why) = script_backend();
    let boundary = match backend {
        sandbox::Backend::Bwrap => true,
        #[cfg(windows)]
        sandbox::Backend::AppContainer => true,
        _ => false,
    };
    if !boundary {
        say_unconfined(opt, pkg, why);
        return Ok(argv);
    }
    let mut write = vec![root.to_string()];
    if !tmp.is_empty() {
        write.push(tmp.to_string());
    }
    let (line, wrapped) = sandbox::wrap(
        &argv,
        &sandbox::Options {
            write,
            read: Vec::new(),
            dir: dir.into(),
            env: Some(env.to_vec()),
            net: std::env::var("AETOX_SANDBOX_NET").as_deref() == Ok("1"),
        },
    )?;
    if !wrapped {
        say_unconfined(
            opt,
            pkg,
            Some(format!("{} has no backend that rebuilds a root", std::env::consts::OS)),
        );
        return Ok(argv);
    }
    Ok(line)
}

fn script_backend() -> (sandbox::Backend, Option<String>) {
    static B: OnceLock<(sandbox::Backend, Option<String>)> = OnceLock::new();
    B.get_or_init(|| {
        if std::env::var("AETOX_SANDBOX_SCRIPTS").as_deref() == Ok("0") {
            return (sandbox::Backend::None, Some("AETOX_SANDBOX_SCRIPTS=0".into()));
        }
        let (k, e) = sandbox::available();
        if k == sandbox::Backend::Unshare {
            return (
                sandbox::Backend::None,
                Some("only unshare is available, which rebuilds no filesystem: a script would still read every file the caller can read".into()),
            );
        }
        (k, e)
    })
    .clone()
}

fn say_unconfined(opt: &ScriptOptions, pkg: &str, why: Option<String>) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let reason = why.unwrap_or_else(|| "the reason is unknown".into());
    let pkg = if pkg.is_empty() { "the project" } else { pkg };
    ONCE.call_once(|| {
        let line = format!(
            "aetox-rt install: {} ran its lifecycle script unconfined, because --allow-scripts named it; this machine gives no boundary: {}",
            pkg, reason
        );
        if opt.stderr {
            eprintln!("{}", line);
        } else {
            opt.logf(line);
        }
    });
}

pub fn last_lines(s: &str, n: usize) -> String {
    let s = s.trim_end_matches(['\r', '\n']);
    if s.is_empty() {
        return String::new();
    }
    let lines: Vec<&str> = s.split('\n').collect();
    let start = lines.len().saturating_sub(n);
    lines[start..].iter().map(|l| l.trim_end_matches('\r')).collect::<Vec<_>>().join("\n")
}

fn script_temp(root: &str, pkg: &str) -> (String, Option<String>) {
    let base = join(&[root, ".aetox-rt", "tmp", "scripts"]);
    let sys = crate::cli::path_string(&std::env::temp_dir());
    if std::fs::create_dir_all(&base).is_err() {
        return (sys, None);
    }
    match crate::cli::mkdir_temp(Some(std::path::Path::new(&base)), &format!("{}-*", sanitize_path(pkg))) {
        Ok(d) => {
            let d = crate::cli::path_string(&d);
            (d.clone(), Some(d))
        }
        Err(_) => (sys, None),
    }
}

fn sanitize_path(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|r| {
            if r.is_ascii_alphanumeric() || r == '-' || r == '_' || r == '.' {
                r
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() {
        "package".into()
    } else {
        s
    }
}

fn script_command(body: &str) -> (String, Vec<String>) {
    if cfg!(windows) {
        ("cmd.exe".into(), vec!["/d".into(), "/s".into(), "/c".into(), body.into()])
    } else {
        ("/bin/sh".into(), vec!["-c".into(), body.into()])
    }
}

fn script_env(pkg_dir: &str, root: &str, pkg: &str, event: &str, body: &str, tmp: &str) -> Vec<String> {
    let mut env = vec![
        format!("INIT_CWD={}", root),
        format!("npm_lifecycle_event={}", event),
        format!("npm_lifecycle_script={}", body),
        format!("npm_package_name={}", pkg),
        "npm_config_user_agent=aetox-rt".to_string(),
        format!("PATH={}", bin_paths(pkg_dir, root)),
    ];
    if !tmp.is_empty() {
        env.push(format!("TEMP={}", tmp));
        env.push(format!("TMP={}", tmp));
        env.push(format!("TMPDIR={}", tmp));
    }
    if cfg!(windows) {
        env.push("PATHEXT=.COM;.EXE;.BAT;.CMD;.VBS;.JS;.WS;.MSC".into());
    }
    let allow: &[&str] = if cfg!(windows) {
        &[
            "SystemRoot", "SystemDrive", "windir", "COMSPEC", "ComSpec", "PATHEXT", "USERPROFILE", "HOMEDRIVE",
            "HOMEPATH", "APPDATA", "LOCALAPPDATA", "PROGRAMFILES", "PROGRAMFILES(X86)", "PROGRAMDATA",
            "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE", "OS",
        ]
    } else {
        &["HOME", "USER", "LOGNAME", "LANG", "LC_ALL", "SHELL", "TZ", "LD_LIBRARY_PATH", "PYTHON", "PYTHONPATH"]
    };
    for name in allow {
        if let Ok(v) = std::env::var(name) {
            if !v.is_empty() {
                env.push(format!("{}={}", name, v));
            }
        }
    }
    env
}

fn bin_paths(pkg_dir: &str, root: &str) -> String {
    let sep = if cfg!(windows) { ";" } else { ":" };
    let mut parts = Vec::new();
    for d in [
        join(&[pkg_dir, "node_modules", ".bin"]),
        join(&[root, "node_modules", ".bin"]),
    ] {
        if std::fs::metadata(&d).is_ok() {
            parts.push(d);
        }
    }
    if let Ok(p) = std::env::var("PATH") {
        if !p.is_empty() {
            parts.push(p);
        }
    }
    parts.join(sep)
}

fn first_line(s: &str) -> String {
    let s = s.trim();
    if s.is_empty() {
        return String::new();
    }
    format!(": {}", s.split('\n').next().unwrap_or("").trim())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tails() {
        assert_eq!(last_lines("a\nb\r\nc\n", 2), "b\nc");
        assert_eq!(package_id("", ""), "(the project)");
        assert_eq!(first_line("x\ny"), ": x");
        assert_eq!(sanitize_path("@a/b"), "_a_b");
    }
}
