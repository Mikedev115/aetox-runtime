//! What the Python lane needs of Windows: an AppContainer for each job, a
//! scratch folder beside it, and grants that hang on a capability.

use super::super::sandbox_win::spawn::{self, Container};
pub use super::super::sandbox_win::spawn::{Contained, Limits};
use super::lane::{timing, STOP};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Instant;

pub const PYTHON: &str = "python";
pub const SANDBOX: &str = "appcontainer";
/// Of the person's environment. Nothing else is passed on.
pub const ENV: [&str; 5] = ["SystemRoot", "windir", "SystemDrive", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE"];

/// How a scratch folder in TEMP is named, before "PID-NUMBER".
const SCRATCH: &str = "aetox-py-";

extern "system" fn on_ctrl(_: u32) -> i32 {
    STOP.store(true, Ordering::SeqCst);
    1
}

#[link(name = "kernel32")]
extern "system" {
    fn SetConsoleCtrlHandler(f: extern "system" fn(u32) -> i32, add: i32) -> i32;
}

pub fn on_stop() {
    unsafe { SetConsoleCtrlHandler(on_ctrl, 1) };
}

fn container_name(pid: u32, n: u64) -> String {
    format!("Aetox.Runtime.Python.{}.{}", pid, n)
}

/// Clears what a killed lane could not: its scratch folders and the profiles of
/// their containers. The names carry the process, and only a dead one's go.
pub fn sweep() {
    let Ok(dir) = std::fs::read_dir(std::env::temp_dir()) else { return };
    for e in dir.flatten() {
        let name = e.file_name();
        let ids = name.to_str().and_then(|n| n.strip_prefix(SCRATCH)).and_then(|n| n.split_once('-'));
        let Some((Ok(pid), Ok(n))) = ids.map(|(p, n)| (p.parse(), n.parse())) else { continue };
        if !spawn::alive(pid) {
            spawn::forget(&container_name(pid, n));
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Granting a folder rewrites the ACL of everything below it.
pub fn too_wide(real: &Path) -> bool {
    let system = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramData", "USERPROFILE"];
    real.parent().is_none()
        || system.iter().filter_map(std::env::var_os).filter_map(|v| std::fs::canonicalize(v).ok()).any(|s| s.starts_with(real))
}

/// Folders of the person that every container of one lane may use.
pub struct Grants(spawn::Grants);

impl Grants {
    pub fn new(id: u64, dirs: &[PathBuf]) -> Result<Grants, String> {
        let mut g = spawn::Grants::new(&format!("aetoxRuntimePython{}x{}", std::process::id(), id))?;
        for d in dirs {
            g.allow(&d.to_string_lossy())?;
        }
        Ok(Grants(g))
    }
}

/// A folder and a container of one job. They go after its process: drop them
/// later than that.
pub struct Scratch {
    dir: PathBuf,
    _container: Option<Container>,
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub struct Start<'a> {
    pub exe: &'a Path,
    pub boot: &'a Path,
    pub args: Vec<String>,
    pub cwd: Option<&'a Path>,
    pub env: &'a [String],
    pub limits: &'a Limits,
    pub grants: &'a Grants,
}

pub fn start(n: u64, s: &Start) -> Result<(Contained, Scratch), String> {
    let t0 = Instant::now();
    let dir = std::env::temp_dir().join(format!("{}{}-{}", SCRATCH, std::process::id(), n));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {}", dir.display(), e))?;
    let mut scratch = Scratch { dir, _container: None };
    let mut env = s.env.to_vec();
    // LOCALAPPDATA has to be there: Windows points it and TEMP into the
    // container's own folder, and refuses to start without it.
    env.extend(["USERPROFILE", "LOCALAPPDATA"].iter().map(|k| format!("{}={}", k, scratch.dir.to_string_lossy())));
    // -I: no PYTHON* variables, no user packages, not the current folder.
    let mut argv = vec![s.exe.to_string_lossy().into_owned()];
    argv.extend(["-I", "-B", "-X", "utf8"].map(String::from));
    argv.push(s.boot.to_string_lossy().into_owned());
    argv.extend(s.args.iter().cloned());
    let c = Container::new(&container_name(std::process::id(), n))?;
    timing("container", t0);
    c.allow_scratch(&scratch.dir)?;
    timing("scratch", t0);
    let p = c.spawn(&argv, s.cwd.unwrap_or(&scratch.dir), &env, s.limits, &s.grants.0)?;
    timing("process", t0);
    scratch._container = Some(c);
    Ok((p, scratch))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_roots_of_the_computer_are_not_granted() {
        for k in ["SystemRoot", "USERPROFILE", "ProgramFiles"] {
            let dir = std::fs::canonicalize(std::env::var(k).unwrap()).unwrap();
            assert!(too_wide(&dir), "{}", dir.display());
            assert!(too_wide(dir.ancestors().last().unwrap()));
        }
        assert!(!too_wide(&std::fs::canonicalize(std::env::temp_dir()).unwrap()));
    }
}
