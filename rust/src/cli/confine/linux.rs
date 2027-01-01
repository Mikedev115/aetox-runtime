//! bubblewrap for each program, as the Python lane has it: an empty root with the
//! system read-only, the folders it was given, a /tmp of its own that ends with it,
//! and a filter for what namespaces do not cover.

use super::super::py::{contain, Contained, Limits};
use super::Spec;
use std::fs::File;
use std::path::{Path, PathBuf};

pub use super::super::py::too_wide;

/// The job's own folder, in memory.
const HOME: &str = "/tmp/job";

pub struct Running {
    p: Contained,
    pub stdout: Option<File>,
    pub stderr: Option<File>,
    most: std::cell::Cell<u64>,
}

impl Running {
    pub fn wait(&mut self, ms: u32) -> Option<i32> {
        self.p.wait(ms)
    }

    pub fn kill(&self) {
        self.p.kill();
    }

    /// The most memory it and all it started have been seen to hold, in bytes.
    pub fn memory(&self) -> u64 {
        self.most.set(self.most.get().max(self.p.held()));
        self.most.get()
    }
}

/// A program is seen where it is.
pub fn program(exe: &Path) -> Result<PathBuf, String> {
    Ok(exe.to_path_buf())
}

/// Nothing is left on a folder.
pub fn forget(_: &Path) -> Result<(), String> {
    Ok(())
}

pub fn start(s: &Spec) -> Result<Running, String> {
    let mut see: Vec<String> = Vec::new();
    let mut add = |x: &[&str]| see.extend(x.iter().map(|s| s.to_string()));
    for d in s.read.iter().filter(|d| !d.starts_with("/usr")) {
        let d = d.to_string_lossy();
        add(&["--ro-bind", &d, &d]);
    }
    for d in &s.write {
        let git = d.join(".git");
        let d = d.to_string_lossy();
        add(&["--bind", &d, &d]);
        // What git starts by itself the next time the person uses it.
        if git.exists() {
            let g = git.to_string_lossy();
            add(&["--ro-bind", &g, &g]);
        }
    }
    if s.net {
        for f in ["resolv.conf", "hosts", "nsswitch.conf", "ssl", "ca-certificates", "pki"] {
            let f = format!("/etc/{f}");
            // A link of it may lead into /run, which is not here.
            if let Ok(to) = std::fs::canonicalize(&f) {
                add(&["--ro-bind", &to.to_string_lossy(), &f]);
            }
        }
    }
    let mut env: Vec<String> = ["LANG", "TZ"].iter().filter_map(|k| Some(format!("{}={}", k, std::env::var(k).ok()?))).collect();
    env.push(format!("HOME={HOME}"));
    env.extend(s.env.iter().map(|(k, v)| format!("{k}={v}")));
    // The memory is looked at by the caller: a limit on the address space would stop
    // V8 and go, which reserve far more than they use.
    let limits = Limits { memory: 0, processes: 0 };
    let mut p = contain(&see, s.net, s.cwd, s.argv, &env, &limits, s.piped)?;
    Ok(Running { stdout: p.stdout.take(), stderr: p.stderr.take(), p, most: Default::default() })
}
