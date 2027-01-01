//! An AppContainer for each program. Folders are opened by naming a right on them
//! (a capability) that only the containers made here hold.
//!
//! The right stays on the folder when the program has ended: putting it on and
//! taking it off rewrites the permissions of every file below, 3 s each for 30,000,
//! and two programs in one project would take it from under each other. It lets in
//! nobody but these containers. `aetox-rt sandbox forget DIR` takes it away.
//!
//! All of a folder is opened, its `.git` too: Windows lets a container by every entry
//! that refuses a capability, and by an integrity label as well (both were tried).

use super::super::sandbox_win::spawn::{self, Capability, Contained, Container, Limits};
use super::Spec;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub use super::super::py::too_wide;

/// How a scratch folder in TEMP is named, before "PID-NUMBER".
const SCRATCH: &str = "aetox-box-";

fn container_name(pid: u32, n: u64) -> String {
    format!("Aetox.Runtime.Box.{}.{}", pid, n)
}

pub struct Running {
    p: Contained,
    pub stdout: Option<File>,
    pub stderr: Option<File>,
    scratch: PathBuf,
    /// The container goes after its process.
    _container: Container,
}

impl Running {
    /// The exit code, or None when it still runs after `ms`.
    pub fn wait(&mut self, ms: u32) -> Option<i32> {
        self.p.wait(ms)
    }

    /// Ends the program and all it started.
    pub fn kill(&self) {
        self.p.kill();
    }

    /// The most memory it and all it started had committed at once, in bytes.
    pub fn memory(&self) -> u64 {
        self.p.usage().peak
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // What the program left running ends here, or its files could not go.
        self.p.kill();
        let _ = std::fs::remove_dir_all(&self.scratch);
    }
}

fn right(dir: &Path, write: bool) -> Result<Capability, String> {
    Capability::named(&format!("aetoxRuntimeBox|{}|{}", if write { "write" } else { "read" }, dir.to_string_lossy().to_lowercase()))
}

/// Where it is noted that `dir` was opened to its last file.
fn note(dir: &Path, write: bool) -> Result<PathBuf, String> {
    Ok(super::store(if write { "opened-write" } else { "opened-read" }, Path::new(&dir.to_string_lossy().to_lowercase()))?.join("done"))
}

/// What changes when files come into the folder that bring their own permissions:
/// pnpm and `aetox-rt install` link them in from a store.
fn stamp(dir: &Path) -> String {
    let when = |p: &str| std::fs::metadata(dir.join(p)).and_then(|m| m.modified()).ok();
    let packages = ["node_modules", "node_modules/.modules.yaml", "node_modules/.package-lock.json"];
    format!("{:?}", packages.map(when))
}

fn open(dir: &Path, write: bool) -> Result<Option<Capability>, String> {
    // Program Files and Windows are open to every container as they are.
    if !write && Capability::all_containers()?.is_on(dir) {
        return Ok(None);
    }
    let right = right(dir, write)?;
    let note = note(dir, write)?;
    let was = || std::fs::read_to_string(&note).unwrap_or_default();
    let now = stamp(dir);
    if was() == now && right.is_on(dir) {
        return Ok(Some(right));
    }
    // Two at once would each write what the other had not read yet.
    let lock = File::create(note.with_file_name("lock")).map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    if was() == now && right.is_on(dir) {
        return Ok(Some(right));
    }
    right.open(dir, write)?;
    let _ = std::fs::write(&note, &now);
    Ok(Some(right))
}

/// A program of one file where a container can start it too. Node's installer closes
/// its folder to containers, and only an administrator could open it: a copy does.
pub fn program(exe: &Path) -> Result<PathBuf, String> {
    if Capability::all_containers()?.is_on(exe) {
        return Ok(exe.to_path_buf());
    }
    let m = std::fs::metadata(exe).map_err(|e| e.to_string())?;
    let dir = super::store("program", Path::new(&format!("{}|{}|{:?}", exe.display(), m.len(), m.modified().ok())))?;
    let copy = dir.join(exe.file_name().ok_or("a program without a name")?);
    if !std::fs::metadata(&copy).is_ok_and(|c| c.len() == m.len()) {
        let (tmp, _) = crate::cli::create_temp(&dir, "copy-*")?;
        std::fs::copy(exe, &tmp).map_err(|e| format!("{}: {e}", exe.display()))?;
        std::fs::rename(&tmp, &copy).or_else(|e| if copy.is_file() { Ok(()) } else { Err(e.to_string()) })?;
    }
    Ok(copy)
}

pub fn forget(dir: &Path) -> Result<(), String> {
    for write in [true, false] {
        let right = right(dir, write)?;
        if right.is_on(dir) {
            right.take_back(dir)?;
        }
        let _ = std::fs::remove_file(note(dir, write)?);
    }
    Ok(())
}

pub fn start(s: &Spec) -> Result<Running, String> {
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    if n == 0 {
        spawn::sweep(SCRATCH, container_name);
    }
    let mut rights = Vec::new();
    for (dirs, write) in [(&s.write, true), (&s.read, false)] {
        for d in dirs {
            rights.extend(open(d, write)?);
        }
    }
    if s.net {
        rights.push(Capability::internet()?);
    }
    let pid = std::process::id();
    let name = container_name(pid, n);
    let scratch = std::env::temp_dir().join(format!("{SCRATCH}{pid}-{n}"));
    // Windows points TEMP here for a program in a container, and makes no such folder.
    std::fs::create_dir_all(scratch.join("Packages").join(name.to_lowercase()).join("AC").join("Temp"))
        .map_err(|e| format!("{}: {}", scratch.display(), e))?;
    let started = Container::new(&name).and_then(|c| {
        c.allow_scratch(&scratch)?;
        let mut env: Vec<String> = ["SystemRoot", "windir", "SystemDrive", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE", "PATHEXT", "ComSpec"]
            .iter()
            .chain(&["ProgramData", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "CommonProgramFiles"])
            .filter_map(|k| Some(format!("{}={}", k, std::env::var(k).ok()?)))
            .collect();
        env.extend(["USERPROFILE", "LOCALAPPDATA", "APPDATA"].iter().map(|k| format!("{}={}", k, scratch.display())));
        // The later of two with one name counts.
        env.extend(s.env.iter().map(|(k, v)| format!("{k}={v}")));
        // A little above what the caller stops it at, so that it is the caller who
        // says so and not an allocation that fails somewhere.
        let limits = Limits { memory: s.memory * 2, processes: 0 };
        let p = c.spawn(s.argv, s.cwd, &env, &limits, &rights.iter().collect::<Vec<_>>(), s.piped)?;
        Ok((c, p))
    });
    match started {
        Ok((container, mut p)) => Ok(Running { stdout: p.stdout.take(), stderr: p.stderr.take(), p, scratch, _container: container }),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&scratch);
            Err(e)
        }
    }
}
