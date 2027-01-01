//! The system's Node in the sandbox: what `run_node` runs in a session that was
//! started with `--sandbox`, and where a program goes that this runtime cannot run.

use super::{real, Spec};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub struct Job<'a> {
    pub entry: &'a Path,
    pub args: &'a [String],
    pub cwd: &'a Path,
    /// Folders it reads and writes. One of them has to hold the entry.
    pub folders: &'a [PathBuf],
    pub env: Vec<(String, String)>,
    pub net: bool,
    pub timeout: Duration,
    pub max_mb: i64,
    pub cancel: &'a AtomicBool,
}

pub struct Done {
    pub code: i32,
    /// `timeout` or `rss`, or nothing when it ended by itself.
    pub killed: &'static str,
    pub stdout: String,
    pub stderr: String,
    pub ms: i64,
    pub peak_mb: i64,
}

impl Done {
    /// The program ended because it could not have a pipe to a child.
    pub fn wanted_pipes(&self) -> bool {
        self.stderr.contains("ERR_AETOX_SANDBOX_PIPE")
    }

    /// The error Node ended with: a line that starts with its name, above the stack.
    pub fn error(&self) -> String {
        let named = |l: &&str| {
            let name = l.split([':', ' ']).next().unwrap_or("");
            l.contains(':') && name.ends_with("Error") && name.chars().all(char::is_alphanumeric)
        };
        self.stderr.lines().find(named).map(String::from).unwrap_or_else(|| format!("node exited with code {}", self.code))
    }
}

pub const NO_PIPES: &str = "the program needs child_process pipes, which Windows gives no program in a sandbox";

/// Whether a failure is, or may be, this runtime's, so that Node may do better.
pub fn may_differ(kind: &str, code: &str, message: &str) -> bool {
    match kind {
        "runtime" => !code.starts_with("host."),
        "unsure" => true,
        "grant" => code.starts_with("denied: native "),
        // A missing member of a module reads like a misspelt one, and only Node can
        // tell which of the two it is.
        _ => {
            code == "error"
                && ["TypeError: ", "ReferenceError: "].iter().any(|k| message.starts_with(k))
                && [" is not a function", " is not a constructor", " is not defined"].iter().any(|w| message.contains(w))
        }
    }
}

/// Why a job that failed is not run a second time.
pub fn why_not(effects: bool, net: &[String]) -> Option<&'static str> {
    if effects {
        return Some("the program had already changed files or reached outside, and a second run would do that again");
    }
    let hosts = !net.is_empty() && !net.iter().any(|n| n == "*");
    hosts.then_some("its network grant names hosts, and the sandbox can only allow all of them or none")
}

/// Grants of folders for a sandbox. All of the disk cannot be one: of `*` the project
/// is left.
pub fn folders(fs: &[String], project: &str) -> Vec<PathBuf> {
    fs.iter().map(|f| PathBuf::from(if f == "*" { project } else { f })).collect()
}

/// `aetox-rt run --fallback=node`: the last line of a job that printed nothing yet, and
/// what Node made of it. None where the line stands as it is.
pub fn instead(line: &str, s: &crate::proto::JobSpec, heard: bool) -> Option<i32> {
    let e = crate::cli::protocol::Event::parse(line).filter(|e| e.ev == "job.error" && may_differ(&e.kind, &e.code, &e.message))?;
    let sure = e.kind != "code";
    let cwd = s.cwd.clone().unwrap_or_default();
    let why = why_not(e.effects, &s.allow.net).or(heard.then_some("the program had already printed something"));
    let timeout = s.limits.as_ref().map_or(0, |l| l.timeout_ms);
    let done = match why {
        Some(w) => Err(w.to_string()),
        None => run(&Job {
            entry: &if Path::new(&s.entry).is_absolute() { PathBuf::from(&s.entry) } else { Path::new(&cwd).join(&s.entry) },
            args: &s.argv,
            cwd: Path::new(&cwd),
            folders: &folders(&s.allow.fs, &cwd),
            env: s.env.clone().into_iter().collect(),
            net: !s.allow.net.is_empty(),
            timeout: Duration::from_millis(if timeout > 0 { timeout } else { 30_000 }),
            max_mb: 0,
            cancel: &AtomicBool::new(false),
        }),
    };
    let done = match done {
        Ok(d) if !d.wanted_pipes() => d,
        other => {
            if sure {
                eprintln!("aetox-rt: not run again on Node: {}", other.err().unwrap_or_else(|| NO_PIPES.into()));
            }
            return None;
        }
    };
    let good = done.code == 0 && done.killed.is_empty();
    if !sure && !good {
        return None;
    }
    if s.raw {
        eprintln!("aetox-rt: run on Node, in a sandbox: {}", e.message.lines().next().unwrap_or(""));
        crate::host::raw_write(1, done.stdout.as_bytes());
        crate::host::raw_write(2, done.stderr.as_bytes());
        if !done.killed.is_empty() {
            eprintln!("aetox-rt: killed ({}) after {} ms", done.killed, done.ms);
        }
        return Some(if done.killed.is_empty() { done.code } else { 1 });
    }
    use serde_json::json;
    let say = |v: serde_json::Value| crate::cli::println_line(&crate::host::with_runtime(v).to_string());
    say(json!({"v": 0, "ev": "job.fallback", "id": e.id, "lane": "node", "code": e.code, "message": e.message}));
    for (ev, text) in [("out", &done.stdout), ("err", &done.stderr)] {
        text.lines().for_each(|l| say(json!({"v": 0, "ev": ev, "id": e.id, "text": l})));
    }
    say(match (good, done.killed) {
        (true, _) => json!({"v": 0, "ev": "job.result", "id": e.id, "ok": true, "ms": done.ms, "lane": "node"}),
        (_, "") => json!({"v": 0, "ev": "job.error", "id": e.id, "code": "error", "message": done.error(), "loc": null, "ms": done.ms, "kind": "code", "lane": "node"}),
        (_, reason) => json!({"v": 0, "ev": "job.killed", "id": e.id, "reason": reason, "ms": done.ms, "lane": "node"}),
    });
    Some(if good { 0 } else { 1 })
}

struct Node {
    exe: PathBuf,
    version: (u32, u32),
    /// Debian and Ubuntu build theirs without it.
    typescript: bool,
}

/// The Node on PATH, by its own word: what is on PATH may be a launcher.
fn node() -> Result<&'static Node, String> {
    static N: OnceLock<Result<Node, String>> = OnceLock::new();
    N.get_or_init(|| {
        let found = crate::cli::replay::look_path("node").ok_or("node is not on PATH")?;
        let out = std::process::Command::new(found)
            .args(["-p", "[process.versions.node, process.config.variables.node_use_amaro === true, process.execPath].join(' ')"])
            .env_remove("NODE_OPTIONS")
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("node: {}", crate::cli::os_err(&e)))?;
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let mut said = text.splitn(3, ' ');
        let (Some(version), Some(typescript), Some(exe)) = (said.next(), said.next(), said.next()) else {
            return Err("node did not say what it is".into());
        };
        let mut n = version.split('.').map(|n| n.parse().unwrap_or(0));
        Ok(Node { exe: real(Path::new(exe))?, version: (n.next().unwrap_or(0), n.next().unwrap_or(0)), typescript: typescript == "true" })
    })
    .as_ref()
    .map_err(Clone::clone)
}

const PRELOAD: &str = include_str!("../../node/sandbox.cjs");

/// The file of PRELOAD, in a folder of this version's.
fn preload() -> Result<PathBuf, String> {
    let dir = super::store("node", Path::new(PRELOAD))?;
    let file = dir.join("sandbox.cjs");
    if std::fs::read_to_string(&file).ok().as_deref() != Some(PRELOAD) {
        let (tmp, mut f) = crate::cli::create_temp(&dir, "sandbox-*")?;
        std::io::Write::write_all(&mut f, PRELOAD.as_bytes()).map_err(|e| e.to_string())?;
        drop(f);
        std::fs::rename(&tmp, &file).map_err(|e| e.to_string())?;
    }
    Ok(file)
}

/// The words Node is started with, before the entry.
fn flags(n: &Node, entry: &Path) -> Result<Vec<String>, String> {
    let ext = entry.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "ts" | "mts" | "cts" if n.typescript && n.version >= (22, 7) => Ok(vec!["--experimental-transform-types".into(), "--disable-warning=ExperimentalWarning".into()]),
        "ts" | "mts" | "cts" | "tsx" | "jsx" => Err(format!("this Node {}.{} does not run .{ext} files", n.version.0, n.version.1)),
        _ => Ok(Vec::new()),
    }
}

pub fn run(j: &Job) -> Result<Done, String> {
    let n = node()?;
    let entry = real(j.entry).map_err(|e| format!("{}: {e}", j.entry.display()))?;
    let cwd = real(j.cwd).map_err(|e| format!("{}: {e}", j.cwd.display()))?;
    let folders = j.folders.iter().filter(|f| f.exists()).map(|f| real(f)).collect::<Result<Vec<_>, _>>()?;
    for (what, p) in [("the entry", &entry), ("the working folder", &cwd)] {
        if !folders.iter().any(|f| p.starts_with(f)) {
            return Err(format!("{what} {} is in no folder that is allowed", p.display()));
        }
    }
    folders.iter().try_for_each(|f| super::narrow(f))?;
    let exe = super::os::program(&n.exe)?;
    let mut argv = vec![exe.to_string_lossy().into_owned()];
    argv.extend(flags(n, &entry)?);
    let mut env = j.env.clone();
    env.retain(|(k, _)| !k.eq_ignore_ascii_case("NODE_OPTIONS"));
    // The file alone where it is in a folder of the person's, the folder where it is ours.
    let mut read = vec![if exe == n.exe { exe.clone() } else { exe.parent().map(Path::to_path_buf).unwrap_or_default() }];
    if cfg!(windows) {
        if n.version < (22, 15) || (n.version.0 == 23 && n.version.1 < 5) {
            return Err(format!("Node {}.{} cannot run in an AppContainer; 22.15 or later can", n.version.0, n.version.1));
        }
        let file = preload()?;
        // In the environment, so that a Node it starts has them too.
        let quoted = file.to_string_lossy().replace('\\', "/");
        env.push(("NODE_OPTIONS".into(), format!("--preserve-symlinks --preserve-symlinks-main --require=\"{quoted}\"")));
        read.extend(file.parent().map(Path::to_path_buf));
    }
    if !env.iter().any(|(k, _)| k.eq_ignore_ascii_case("PATH")) {
        env.push(("PATH".into(), super::system_path(exe.parent())));
    }
    argv.push(entry.to_string_lossy().into_owned());
    argv.extend(j.args.iter().cloned());

    let t0 = Instant::now();
    let memory = (j.max_mb.max(0) as u64) << 20;
    let mut p = super::start(&Spec { argv: &argv, cwd: &cwd, env, read, write: folders, net: j.net, memory, piped: true })?;
    // Opening a big folder for the first time is not the program's time.
    let started = Instant::now();
    let keep = |f: Option<std::fs::File>| {
        std::thread::spawn(move || {
            let mut all = Vec::new();
            if let Some(mut f) = f {
                let _ = f.read_to_end(&mut all);
            }
            String::from_utf8_lossy(&all).into_owned()
        })
    };
    let (out, err) = (keep(p.stdout.take()), keep(p.stderr.take()));
    let mut killed = "";
    let code = loop {
        if let Some(c) = p.wait(15) {
            break c;
        }
        if memory > 0 && p.memory() > memory {
            killed = "rss";
        } else if started.elapsed() > j.timeout || j.cancel.load(Ordering::SeqCst) {
            killed = "timeout";
        } else {
            continue;
        }
        p.kill();
        break p.wait(5000).unwrap_or(-1);
    };
    // What it left running holds the pipes open.
    p.kill();
    let peak = p.memory();
    if killed.is_empty() && memory > 0 && peak > memory && code != 0 {
        killed = "rss";
    }
    Ok(Done {
        code,
        killed,
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
        ms: t0.elapsed().as_millis() as i64,
        peak_mb: (peak >> 20) as i64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_asked_of_node() {
        assert!(may_differ("runtime", "unimplemented:node:wasi", ""));
        assert!(may_differ("unsure", "error", "Error: Could not load the sharp module"));
        assert!(may_differ("grant", "denied: native /x.node (allowed: nothing)", ""));
        assert!(may_differ("code", "error", "TypeError: v8.nope is not a function"));
        assert!(!may_differ("runtime", "host.exit", ""));
        assert!(!may_differ("grant", "denied: fs /etc (allowed: nothing)", ""));
        assert!(!may_differ("code", "error", "Error: boom"));
        assert!(!may_differ("code", "error", "TypeError: Cannot read properties of undefined (reading 'x')"));
        assert!(!may_differ("limit", "killed", "killed: timeout"));
    }

    #[test]
    fn the_error_of_node_is_found_in_what_it_prints() {
        let d = |stderr: &str, code| Done { code, killed: "", stdout: String::new(), stderr: stderr.into(), ms: 1, peak_mb: 1 };
        assert_eq!(d("/p/a.mjs:3\nthrow x\n^\n\nRangeError: too far\n    at file:///p/a.mjs:3:7\n", 1).error(), "RangeError: too far");
        assert_eq!(d("note: nothing\n", 4).error(), "node exited with code 4");
    }

    #[test]
    fn a_second_run_is_refused_where_it_would_do_more_than_the_first() {
        let v = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(why_not(false, &[]).is_none() && why_not(false, &v(&["*"])).is_none());
        assert!(why_not(true, &[]).is_some() && why_not(false, &v(&["api.test"])).is_some());
        assert_eq!(folders(&v(&["*", "/a"]), "/p"), [PathBuf::from("/p"), PathBuf::from("/a")]);
    }
}
