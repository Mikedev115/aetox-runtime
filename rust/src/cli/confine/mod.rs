//! A program of a lane in the sandbox of the operating system (ADR 0007): Node,
//! go and cargo, as the Python lane has always had it.
//!
//! The program sees the system, the tools it is made of, and the folders it was
//! given. It has no network unless it was given that. What it starts is in the same
//! sandbox and ends with it. Where no sandbox can be made nothing is run.

use super::flag::FlagSet;
use std::path::{Path, PathBuf};

#[cfg(all(python_lane, target_os = "linux"))]
#[path = "linux.rs"]
mod os;
#[cfg(windows)]
#[path = "windows.rs"]
mod os;
#[cfg(not(python_lane))]
#[path = "none.rs"]
mod os;

pub mod cargo;
pub mod go;
pub mod node;

pub use os::start;

/// Set by whoever lets an agent work alone: `1` puts every `aetox-rt go` and
/// `aetox-rt cargo` in the sandbox, with or without the flag.
pub const ENV: &str = "AETOX_SANDBOX";

pub struct Spec<'a> {
    pub argv: &'a [String],
    pub cwd: &'a Path,
    /// All of its environment but what the sandbox itself sets.
    pub env: Vec<(String, String)>,
    /// Folders or files it reads, and folders it reads and writes.
    pub read: Vec<PathBuf>,
    pub write: Vec<PathBuf>,
    pub net: bool,
    /// Bytes; past it the caller ends it. Zero is no limit. Windows holds the program
    /// to twice that by itself.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub memory: u64,
    pub piped: bool,
}

/// What a lane's command line allows, before the command of the lane itself.
#[derive(Default, Debug, PartialEq)]
pub struct Allow {
    pub on: bool,
    pub write: Vec<String>,
    pub read: Vec<String>,
    pub env: Vec<String>,
    pub net: bool,
}

impl Allow {
    /// Takes the flags of the sandbox off the front of `args`; the rest is the
    /// lane's. `also` is a flag of the lane that may stand among them.
    pub fn take<'a>(args: &'a [String], also: &str) -> Result<(Allow, Vec<String>, &'a [String]), String> {
        const OWN: [&str; 5] = ["sandbox", "allow-fs", "allow-read", "allow-env", "allow-net"];
        let mut n = 0;
        let mut others = Vec::new();
        let mut ours = Vec::new();
        for a in args {
            let name = a.strip_prefix("--").map(|a| a.split('=').next().unwrap_or(a));
            match name {
                Some(x) if OWN.contains(&x) => ours.push(a.clone()),
                Some(x) if !also.is_empty() && x == also => others.push(a.clone()),
                _ => break,
            }
            n += 1;
        }
        if let Some(a) = ours.iter().find(|a| !a.contains('=') && *a != "--sandbox") {
            return Err(format!("{a} wants a value: {a}=..."));
        }
        let mut fs = FlagSet::new();
        fs.bool("sandbox", std::env::var(ENV).is_ok_and(|v| v == "1"));
        ["allow-fs", "allow-read", "allow-env", "allow-net"].iter().for_each(|f| fs.list(f));
        fs.parse(&ours)?;
        let asked = ours.iter().any(|a| a.starts_with("--allow-"));
        // Once it is on for the session no command line turns it off.
        let on = fs.get_bool("sandbox") || asked || std::env::var(ENV).is_ok_and(|v| v == "1");
        let net = fs.get_list("allow-net");
        if let Some(n) = net.iter().find(|n| *n != "*") {
            return Err(format!("--allow-net={n}: the system's sandbox lets a program reach every host or none; only --allow-net=* is there"));
        }
        Ok((
            Allow { on, write: fs.get_list("allow-fs"), read: fs.get_list("allow-read"), env: fs.get_list("allow-env"), net: !net.is_empty() },
            others,
            &args[n..],
        ))
    }

    /// The person's folders as the system knows them, refused where one is a root
    /// of the computer or is not there.
    pub fn folders(&self) -> Result<(Vec<PathBuf>, Vec<PathBuf>), String> {
        let all = |l: &[String], flag: &str| l.iter().map(|d| real(Path::new(d)).map_err(|e| format!("{flag}={d}: {e}"))).collect::<Result<Vec<_>, _>>();
        let (write, read) = (all(&self.write, "--allow-fs")?, all(&self.read, "--allow-read")?);
        write.iter().chain(&read).try_for_each(|d| narrow(d))?;
        Ok((read, write))
    }

    /// The variables it names, out of this process's own.
    pub fn vars(&self) -> Vec<(String, String)> {
        std::env::vars_os()
            .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
            .filter(|(k, _)| self.env.iter().any(|n| n == "*" || n == k || (cfg!(windows) && n.eq_ignore_ascii_case(k))))
            .collect()
    }
}

pub fn real(p: &Path) -> Result<PathBuf, String> {
    let r = std::fs::canonicalize(p).map_err(|e| super::os_err(&e))?;
    Ok(PathBuf::from(super::rtd::plain_path(&r.to_string_lossy())))
}

/// Opening a folder opens all below it, so a whole disk or home is never one.
pub fn narrow(dir: &Path) -> Result<(), String> {
    let there = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    if os::too_wide(&there) {
        return Err(format!("{} is too much to open to a sandbox; name the folder of the project", dir.display()));
    }
    Ok(())
}

/// What is kept of a project goes with it, and everything when it was not used for so long.
const KEEP: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 3600);
/// Holds the name that a folder is for, and its time is that of the last use.
const OF: &str = "of";

/// A folder of ours for what the sandboxed programs of one project keep. Another
/// project's never write there, and programs outside the sandbox do not read it.
pub fn store(kind: &str, project: &Path) -> Result<PathBuf, String> {
    static TIDY: std::sync::Once = std::sync::Once::new();
    let home = home()?;
    TIDY.call_once(|| tidy(&home, std::time::SystemTime::now()));
    let d = ring::digest::digest(&ring::digest::SHA256, project.to_string_lossy().as_bytes());
    let id: String = d.as_ref()[..8].iter().map(|b| format!("{:02x}", b)).collect();
    let dir = home.join(kind).join(id);
    std::fs::create_dir_all(&dir).map_err(|e| super::io_err_op("mkdir", &dir, &e))?;
    let _ = std::fs::write(dir.join(OF), project.to_string_lossy().as_bytes());
    Ok(dir)
}

fn tidy(home: &Path, now: std::time::SystemTime) {
    let list = |d: &Path| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
    for kind in list(home) {
        let of_a_project = kind.file_name().is_some_and(|k| ["go", "cargo", "opened-write", "opened-read"].iter().any(|x| k == *x));
        for dir in list(&kind) {
            // One without a name is being made, by another process.
            let Ok(of) = std::fs::read_to_string(dir.join(OF)) else { continue };
            let used = std::fs::metadata(dir.join(OF)).and_then(|m| m.modified());
            let old = used.is_ok_and(|t| now.duration_since(t).is_ok_and(|d| d > KEEP));
            if old || (of_a_project && !Path::new(&of).exists()) {
                let _ = std::fs::remove_dir_all(dir);
            }
        }
    }
}

pub fn home() -> Result<PathBuf, String> {
    Ok(PathBuf::from(super::scripts::user_cache_dir()?).join("aetox-rt").join("sandbox"))
}

/// PATH for a program in a sandbox: its own folder and the system's.
pub fn system_path(first: Option<&Path>) -> String {
    let mut all: Vec<String> = first.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    if cfg!(windows) {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        all.extend([format!(r"{root}\System32"), root.clone()]);
        return all.join(";");
    }
    all.extend(["/usr/local/bin", "/usr/bin", "/bin"].map(String::from));
    all.join(":")
}

/// A command with this process's own streams, to its end.
pub fn run(what: &str, spec: &Spec) -> i32 {
    match start(spec) {
        Ok(mut p) => loop {
            if let Some(code) = p.wait(1000) {
                return code;
            }
        },
        Err(e) => {
            super::failf(format!("{what}: the sandbox could not be made, so nothing was run: {e}"));
            2
        }
    }
}

/// `aetox-rt sandbox forget DIR`: takes back what earlier runs were allowed there.
pub fn cmd_sandbox(args: &[String]) -> i32 {
    let [verb, dir] = args else {
        super::failf("sandbox: want `sandbox forget <dir>`");
        return 2;
    };
    if verb != "forget" {
        super::failf(format!("sandbox: unknown command {}", super::go_quote(verb)));
        return 2;
    }
    match real(Path::new(dir)).and_then(|d| os::forget(&d)) {
        Ok(()) => 0,
        Err(e) => {
            super::failf(format!("sandbox: {dir}: {e}"));
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_flags_of_the_sandbox_come_before_the_command() {
        let args = v(&["--sandbox", "--cores=2", "--allow-fs=a", "--allow-env=X", "test", "--allow-fs=b"]);
        let (a, others, rest) = Allow::take(&args, "cores").unwrap();
        assert_eq!(a, Allow { on: true, write: v(&["a"]), env: v(&["X"]), ..Default::default() });
        assert_eq!((others, rest), (v(&["--cores=2"]), &v(&["test", "--allow-fs=b"])[..]));
        let plain = v(&["test", "--sandbox"]);
        let (a, _, rest) = Allow::take(&plain, "").unwrap();
        assert!(!a.on && rest.len() == 2, "a flag after the command is the command's");
    }

    #[test]
    fn a_host_alone_cannot_be_promised() {
        assert!(Allow::take(&v(&["--allow-net=api.test", "test"]), "").is_err());
        assert!(Allow::take(&v(&["--allow-net=*", "test"]), "").unwrap().0.net);
        assert!(Allow::take(&v(&["--allow-fs", "a", "test"]), "").is_err());
    }

    #[test]
    fn what_is_kept_goes_with_its_project() {
        let home = std::env::temp_dir().join(format!("aetox-tidy-{}", std::process::id()));
        let project = home.join("project");
        let put = |kind: &str, id: &str, of: Option<&Path>| {
            let d = home.join("kept").join(kind).join(id);
            std::fs::create_dir_all(&d).unwrap();
            of.inspect(|of| std::fs::write(d.join(OF), of.to_string_lossy().as_bytes()).unwrap());
            d
        };
        std::fs::create_dir_all(&project).unwrap();
        let (here, gone) = (put("go", "a", Some(&project)), put("go", "b", Some(&home.join("deleted"))));
        let (tool, making) = (put("program", "c", Some(Path::new("node.exe|1|2"))), put("go", "d", None));
        let now = std::time::SystemTime::now();
        tidy(&home.join("kept"), now);
        assert!(here.exists() && !gone.exists() && tool.exists() && making.exists());
        tidy(&home.join("kept"), now + KEEP * 2);
        assert!(!here.exists() && !tool.exists() && making.exists());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_disk_is_not_a_project() {
        let root = std::env::current_dir().unwrap().ancestors().last().unwrap().to_path_buf();
        assert!(narrow(&root).is_err());
    }
}
