//! The private Python: the standard library of the person's interpreter and the
//! packages they named, copied once into the user cache, where a container may
//! read it. Their own installation is only read (ADR 0006).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PROBE: &str = include_str!("../../py/probe.py");
const BOOT: &str = include_str!("../../py/boot.py");
/// Left out: tests, the GUI toolkit and the installer.
const SKIP: [&str; 6] = ["site-packages", "test", "idlelib", "tkinter", "turtledemo", "ensurepip"];
/// Raised when the layout of a home changes.
const LAYOUT: u32 = 1;

#[derive(serde::Deserialize)]
struct Probe {
    version: String,
    implementation: String,
    bits: u32,
    base: String,
    packages: Vec<String>,
    files: Vec<(String, String)>,
}

pub struct Home {
    pub exe: PathBuf,
    pub boot: PathBuf,
    pub version: String,
}

/// Where homes are kept: `$AETOX_PY_HOMES`, or the user cache.
fn root() -> Result<PathBuf, String> {
    if let Some(p) = std::env::var_os("AETOX_PY_HOMES").filter(|v| !v.is_empty()) {
        return std::path::absolute(&p).map_err(|e| e.to_string());
    }
    Ok(PathBuf::from(super::super::scripts::user_cache_dir()?).join("aetox-rt").join("python"))
}

pub fn open(python: &str, with: &[String]) -> Result<Home, String> {
    let out = Command::new(python)
        .args(["-I", "-X", "utf8", "-c", PROBE])
        .args(with)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot start {}: {}", python, e))?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr);
        return Err(match text.trim().lines().last() {
            Some(why) => why.to_string(),
            None => format!("{} ended with {} and said nothing", python, super::super::rtd::exit_string(&out.status)),
        });
    }
    let p: Probe = serde_json::from_slice(&out.stdout).map_err(|e| format!("the Python probe: {}", e))?;
    if p.implementation != "cpython" {
        return Err(format!("{} is not supported, only CPython", p.implementation));
    }
    let base = PathBuf::from(&p.base);
    if !base.join("Lib").join("os.py").is_file() || !base.join("python.exe").is_file() {
        return Err(format!("no standard library and python.exe in {}", p.base));
    }
    let key = {
        let text = format!("{}|{}|{}|{}|{}|{}", LAYOUT, p.version, p.bits, p.base, p.packages.join(","), BOOT);
        let d = ring::digest::digest(&ring::digest::SHA256, text.as_bytes());
        d.as_ref()[..6].iter().map(|b| format!("{:02x}", b)).collect::<String>()
    };
    let root = root()?;
    let dir = root.join(format!("{}-{}", p.version, key));
    if !dir.is_dir() {
        build(&p, &base, &root, &dir)?;
    }
    Ok(Home { exe: dir.join("python.exe"), boot: dir.join("aetox_boot.py"), version: p.version })
}

/// Made under another name and renamed when whole, so a home that exists is a
/// complete one, also when two sessions make it at once.
fn build(p: &Probe, base: &Path, root: &Path, dir: &Path) -> Result<(), String> {
    let say = |what: &Path, e: std::io::Error| format!("the private Python: {}: {}", what.display(), e);
    eprintln!("aetox-rt py: making a private Python {} (once) in {}", p.version, dir.display());
    let tmp = root.join(format!(".new-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).map_err(|e| say(&tmp, e))?;
    let made = (|| {
        super::super::sandbox_win::spawn::open_to_containers(&tmp)?;
        for e in std::fs::read_dir(base).map_err(|e| say(base, e))?.flatten() {
            let (from, name) = (e.path(), e.file_name());
            let lower = name.to_string_lossy().to_ascii_lowercase();
            if from.is_file() && (lower.ends_with(".dll") || lower == "python.exe" || lower.starts_with("license")) {
                std::fs::copy(&from, tmp.join(&name)).map_err(|e| say(&from, e))?;
            }
        }
        copy_tree(&base.join("DLLs"), &tmp.join("DLLs"))?;
        copy_tree(&base.join("Lib"), &tmp.join("Lib"))?;
        let site = tmp.join("Lib").join("site-packages");
        std::fs::create_dir_all(&site).map_err(|e| say(&site, e))?;
        for (from, rel) in &p.files {
            let to = site.join(rel);
            if let Some(d) = to.parent() {
                std::fs::create_dir_all(d).map_err(|e| say(d, e))?;
            }
            match std::fs::copy(from, &to) {
                // A package lists .pyc files that nobody has made yet.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(say(Path::new(from), e)),
                Ok(_) => {}
            }
        }
        std::fs::write(tmp.join("aetox_boot.py"), BOOT).map_err(|e| say(&tmp, e))
    })();
    if let Err(e) = made {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&tmp, dir) {
        let _ = std::fs::remove_dir_all(&tmp);
        if !dir.is_dir() {
            return Err(say(dir, e));
        }
    }
    Ok(())
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    let say = |p: &Path, e: std::io::Error| format!("the private Python: {}: {}", p.display(), e);
    std::fs::create_dir_all(to).map_err(|e| say(to, e))?;
    for e in std::fs::read_dir(from).map_err(|e| say(from, e))? {
        let e = e.map_err(|e| say(from, e))?;
        let (path, name) = (e.path(), e.file_name());
        if path.is_dir() {
            if !SKIP.iter().any(|s| name == *s) {
                copy_tree(&path, &to.join(&name))?;
            }
        } else {
            // CopyFileW keeps the time of the file, so the .pyc files beside
            // the sources stay valid.
            std::fs::copy(&path, to.join(&name)).map_err(|e| say(&path, e))?;
        }
    }
    Ok(())
}
