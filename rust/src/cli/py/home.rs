//! The Python of the jobs. The person's own installation is only read (ADR 0006).
//!
//! On Windows it is a private one: a copy of the standard library of the
//! person's interpreter, and beside it one folder for each package a job
//! imports. Both are made once in the user cache, where a container may read
//! them. On Linux the sandbox shows the person's own files read-only, so only
//! bytecode is kept: a job cannot write any, and without it numpy takes four
//! times as long to import.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PROBE: &str = include_str!("../../py/probe.py");
const BOOT: &str = include_str!("../../py/boot.py");
/// Left out: tests, the GUI toolkit and the installer.
#[cfg(windows)]
const SKIP: [&str; 6] = ["site-packages", "test", "idlelib", "tkinter", "turtledemo", "ensurepip"];
/// Raised when the layout changes.
const LAYOUT: u32 = 2;
/// What one extra may bring along unasked, and all extras of a job together.
/// torch is an extra of transformers, and 3 GB to copy.
#[cfg(windows)]
const EXTRA: u64 = 40 << 20;
#[cfg(windows)]
const EXTRAS: u64 = 100 << 20;

#[derive(serde::Deserialize, serde::Serialize)]
#[cfg_attr(not(windows), allow(dead_code))]
struct Dist {
    version: String,
    needs: Vec<String>,
    /// Installed packages that it uses when they are there, which it says as
    /// extras: qrcode draws with Pillow.
    #[serde(default)]
    extras: Vec<String>,
    /// Bytes, as its list of files says.
    #[serde(default)]
    size: u64,
    listed: bool,
}

/// What `probe.py index` says. Kept, so that a job does not start an
/// interpreter only to ask where the interpreter is.
#[derive(serde::Deserialize, serde::Serialize)]
struct Index {
    version: String,
    implementation: String,
    bits: u32,
    base: String,
    /// The site-packages and when they last changed: installing a package
    /// makes a folder there.
    sites: Vec<(String, u64)>,
    stdlib: BTreeSet<String>,
    dists: BTreeMap<String, Dist>,
    imports: BTreeMap<String, Vec<String>>,
    /// Linux: the interpreter, and what it reads outside /usr.
    #[serde(default)]
    exe: String,
    #[serde(default)]
    see: Vec<String>,
}

pub struct Home {
    python: PathBuf,
    index: Index,
    #[cfg(windows)]
    root: PathBuf,
    pub exe: PathBuf,
    pub boot: PathBuf,
    /// What the sandbox shows of it, as (here, in the sandbox).
    #[cfg(target_os = "linux")]
    pub see: Vec<(PathBuf, PathBuf)>,
    #[cfg(target_os = "linux")]
    pyc: PathBuf,
}

/// Where all of it is kept: `$AETOX_PY_HOMES`, or the user cache.
fn root() -> Result<PathBuf, String> {
    if let Some(p) = std::env::var_os("AETOX_PY_HOMES").filter(|v| !v.is_empty()) {
        return std::path::absolute(&p).map_err(|e| e.to_string());
    }
    Ok(PathBuf::from(super::super::scripts::user_cache_dir()?).join("aetox-rt").join("python"))
}

fn short(text: &str) -> String {
    let d = ring::digest::digest(&ring::digest::SHA256, text.as_bytes());
    d.as_ref()[..6].iter().map(|b| format!("{:02x}", b)).collect()
}

fn stamp(p: &Path) -> Option<u64> {
    let t = std::fs::metadata(p).ok()?.modified().ok()?;
    Some(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos() as u64)
}

fn say(what: &Path, e: std::io::Error) -> String {
    format!("the private Python: {}: {}", what.display(), e)
}

fn ask(python: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let out = Command::new(python)
        .args(["-I", "-X", "utf8", "-c", PROBE])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot start {}: {}", python.display(), e))?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    let text = String::from_utf8_lossy(&out.stderr);
    Err(match text.trim().lines().last() {
        Some(why) => why.to_string(),
        None => format!("{} ended with {} and said nothing", python.display(), super::super::rtd::exit_string(&out.status)),
    })
}

pub fn open(python: &str) -> Result<Home, String> {
    let python = super::super::replay::look_path(python).ok_or_else(|| format!("no {} on PATH", python))?;
    let root = root()?;
    std::fs::create_dir_all(&root).map_err(|e| say(&root, e))?;
    let id = short(&format!("{}|{}|{:?}|{}", LAYOUT, python.display(), stamp(&python), PROBE));
    let file = root.join(format!("index-{}.json", id));
    let kept: Option<Index> = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let index = match kept.filter(|i| i.sites.iter().all(|(p, t)| stamp(Path::new(p)) == Some(*t))) {
        Some(i) => i,
        None => {
            let i: Index = serde_json::from_slice(&ask(&python, &["index"])?).map_err(|e| format!("the Python probe: {}", e))?;
            // Whole or not at all; another session may be reading.
            let new = root.join(format!("index-{}.{}", id, std::process::id()));
            let _ = std::fs::write(&new, serde_json::to_vec(&i).unwrap_or_default()).and_then(|()| std::fs::rename(&new, &file));
            i
        }
    };
    if index.implementation != "cpython" {
        return Err(format!("{} is not supported, only CPython", index.implementation));
    }
    finish(python, index, root)
}

/// One bytecode folder for each interpreter and place of packages.
#[cfg(target_os = "linux")]
fn finish(python: PathBuf, index: Index, root: PathBuf) -> Result<Home, String> {
    let boot = root.join(format!("boot-{}.py", short(BOOT)));
    if !boot.is_file() {
        let new = root.join(format!("boot.{}", std::process::id()));
        std::fs::write(&new, BOOT).and_then(|()| std::fs::rename(&new, &boot)).map_err(|e| say(&boot, e))?;
    }
    let places: Vec<&String> = index.sites.iter().map(|s| &s.0).collect();
    let pyc = root.join(format!("pyc-{}-{}", index.version, short(&format!("{}|{}|{:?}|{}", LAYOUT, index.exe, places, PROBE))));
    std::fs::create_dir_all(&pyc).map_err(|e| say(&pyc, e))?;
    let mut see: Vec<(PathBuf, PathBuf)> = index.see.iter().map(|p| (p.into(), p.into())).collect();
    see.push((boot, super::os::BOOT.into()));
    see.push((pyc.clone(), super::os::PYC.into()));
    let home = Home { exe: PathBuf::from(&index.exe), boot: super::os::BOOT.into(), see, pyc, python, index };
    home.compile(&[])?;
    Ok(home)
}

#[cfg(windows)]
fn finish(python: PathBuf, index: Index, root: PathBuf) -> Result<Home, String> {
    let base = PathBuf::from(&index.base);
    if !base.join("Lib").join("os.py").is_file() || !base.join("python.exe").is_file() {
        return Err(format!("no standard library and python.exe in {}", index.base));
    }
    let key = short(&format!("{}|{}|{}|{}|{}", LAYOUT, index.version, index.bits, index.base, BOOT));
    let dir = root.join(format!("{}-{}", index.version, key));
    if !dir.is_dir() {
        eprintln!("aetox-rt py: making a private Python {} (once) in {}", index.version, dir.display());
        make(&root, &dir, &|tmp| stdlib(&base, tmp))?;
    }
    Ok(Home { exe: dir.join("python.exe"), boot: dir.join("aetox_boot.py"), python, index, root })
}

/// Whether a traceback ends in a program that `subprocess` could not find, or that
/// went over the one process a job has.
fn other_program(stderr: &str) -> bool {
    let last = stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("");
    stderr.contains("subprocess.py\"") && (last.starts_with("FileNotFoundError: [WinError 2]") || last.contains("[WinError 1816]"))
}

impl Home {
    pub fn version(&self) -> &str {
        &self.index.version
    }

    /// The packages that `code` imports, as far as they are installed, and those of these modules that can be imported before a job comes.
    pub fn wanted(&self, code: &str) -> (Vec<String>, Vec<String>) {
        let (mut packages, mut modules) = (BTreeSet::new(), BTreeSet::new());
        for m in imports(code) {
            if self.index.stdlib.contains(&m) {
                modules.insert(m);
            } else if let Some(d) = self.index.imports.get(&m) {
                // A system's own packages do not say what they belong to, so
                // on Linux it is the name that is imported.
                if cfg!(windows) {
                    packages.extend(d.iter().cloned());
                } else {
                    packages.insert(m.clone());
                }
                modules.insert(m);
            }
        }
        (packages.into_iter().collect(), modules.into_iter().collect())
    }

    /// The folders that hold the packages: all of them, whatever is asked for.
    /// Bytecode is made for `names` and all they need.
    #[cfg(target_os = "linux")]
    pub fn packages(&self, names: &[String]) -> Result<Vec<PathBuf>, String> {
        let known = |n: &String| self.index.imports.contains_key(n) || self.index.dists.contains_key(&n.replace(['_', '.'], "-").to_lowercase());
        if let Some(n) = names.iter().find(|n| !known(n)) {
            return Err(format!("package {} is not installed in {}", n, self.python.display()));
        }
        if !names.is_empty() {
            self.compile(names)?;
        }
        Ok(self.index.sites.iter().map(|s| PathBuf::from(&s.0)).collect())
    }

    /// Bytecode for `names`, or for the standard library. Its mark says for
    /// which state of the packages; Python itself compares each file with its
    /// source, so what is old is slow and never wrong.
    #[cfg(target_os = "linux")]
    fn compile(&self, names: &[String]) -> Result<(), String> {
        let done = |n: &str| self.pyc.join(format!(".done-{}", n));
        let all = if names.is_empty() { vec!["stdlib"] } else { names.iter().map(String::as_str).collect() };
        let state = if names.is_empty() { String::new() } else { format!("{:?}", self.index.sites) };
        let missing: Vec<&str> = all.into_iter().filter(|n| std::fs::read_to_string(done(n)).ok().as_ref() != Some(&state)).collect();
        if missing.is_empty() {
            return Ok(());
        }
        eprintln!("aetox-rt py: compiling {} (once) into {}", missing.join(", "), self.pyc.display());
        let into = self.pyc.to_string_lossy();
        let mut args = vec!["compile", &into];
        if !names.is_empty() {
            args.extend(&missing);
        }
        ask(&self.python, &args)?;
        missing.iter().try_for_each(|n| std::fs::write(done(n), &state).map_err(|e| say(&done(n), e)))
    }

    /// `names` and all they need. A name that is not installed is an error; a
    /// requirement that is not, is for another system.
    #[cfg(windows)]
    fn needed(&self, names: &[String]) -> Result<BTreeSet<String>, String> {
        let mut need = BTreeSet::new();
        let mut todo: Vec<(String, bool)> = names.iter().map(|n| (n.replace(['_', '.'], "-").to_lowercase(), true)).collect();
        while let Some((n, asked)) = todo.pop() {
            match self.index.dists.get(&n) {
                Some(d) if !d.listed => return Err(format!("package {} has no list of its files", n)),
                Some(d) => {
                    if need.insert(n) {
                        todo.extend(d.needs.iter().map(|n| (n.clone(), false)));
                    }
                }
                None if asked => return Err(format!("package {} is not installed in {}", n, self.python.display())),
                None => {}
            }
        }
        Ok(need)
    }

    /// The small extras of `names`, smallest first, as far as they are installed.
    #[cfg(windows)]
    fn extras(&self, names: &[String], need: &mut BTreeSet<String>) {
        let dists = &self.index.dists;
        let cost = |more: &BTreeSet<String>| more.iter().map(|n| dists[n].size).sum::<u64>();
        let asked = names.iter().filter_map(|n| dists.get(&n.replace(['_', '.'], "-").to_lowercase()));
        let names: BTreeSet<&String> = asked.flat_map(|d| &d.extras).filter(|n| !need.contains(*n)).collect();
        let mut all: Vec<(u64, BTreeSet<String>)> =
            names.into_iter().filter_map(|n| self.needed(std::slice::from_ref(n)).ok()).map(|s| (cost(&(&s - &*need)), s)).collect();
        all.sort();
        let mut left = EXTRAS;
        for (_, s) in all {
            let more = &s - &*need;
            let c = cost(&more);
            if c <= EXTRA.min(left) {
                left -= c;
                need.extend(more);
            }
        }
    }

    /// What to say when a job missed a module that is installed here.
    pub fn missed(&self, stderr: &str) -> Option<String> {
        if cfg!(windows) && other_program(stderr) {
            return Some(
                "aetox-rt py: the job starts another program. It is found with --allow-env=PATH and may run with --max-procs=8; it gets the sandbox of the job, its folders included.".into(),
            );
        }
        let name = stderr.lines().rev().find_map(|l| l.strip_prefix("ModuleNotFoundError: No module named '"))?.split('\'').next()?;
        let package = self.index.imports.get(name)?.first()?;
        Some(format!("aetox-rt py: {} is installed here, but nothing the job names needs it. Give it with --with={} (packages, in run_python).", name, package))
    }

    /// The folders of `names`, of all they need and of their small extras, made
    /// where they are not there yet.
    #[cfg(windows)]
    pub fn packages(&self, names: &[String]) -> Result<Vec<PathBuf>, String> {
        let first = self.needed(names)?;
        let mut need = first.clone();
        self.extras(names, &mut need);
        let place = |n: &str| {
            let v = &self.index.dists[n].version;
            let id = short(&format!("{}|{}|{:?}", LAYOUT, self.index.version, self.index.sites.iter().map(|s| &s.0).collect::<Vec<_>>()));
            self.root.join("packages").join(format!("{}-{}-{}", n, v, id))
        };
        let missing: Vec<&str> = need.iter().map(String::as_str).filter(|n| !place(n).is_dir()).collect();
        if !missing.is_empty() {
            eprintln!("aetox-rt py: copying {} (once)", missing.join(", "));
            let mut args = vec!["files"];
            args.extend(&missing);
            let files: BTreeMap<String, Vec<(String, String)>> =
                serde_json::from_slice(&ask(&self.python, &args)?).map_err(|e| format!("the Python probe: {}", e))?;
            let home = self.root.join("packages");
            std::fs::create_dir_all(&home).map_err(|e| say(&home, e))?;
            for (n, files) in &files {
                make(&self.root, &place(n), &|tmp| package(files, tmp))?;
            }
        }
        // The extras last: an import looks through the folders in this order.
        Ok(first.iter().chain(need.difference(&first)).map(|n| place(n)).collect())
    }
}

/// The top-level names of the import statements in `code`. A line of a string
/// that looks like one costs a package too many, never a wrong answer.
fn imports(code: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let word = |s: &str| s.trim().split(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap_or("").to_string();
    for l in code.lines().flat_map(|l| l.split(';')) {
        let l = l.trim_start();
        if let Some(rest) = l.strip_prefix("import ") {
            out.extend(rest.split(',').map(word));
        } else if let Some(rest) = l.strip_prefix("from ") {
            if rest.contains(" import") {
                out.insert(word(rest));
            }
        }
    }
    out.remove("");
    out
}

/// Made under another name and renamed when whole, so what exists is complete,
/// also when two sessions make it at once.
#[cfg(windows)]
fn make(root: &Path, dir: &Path, fill: &dyn Fn(&Path) -> Result<(), String>) -> Result<(), String> {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let tmp = root.join(format!(".new-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    std::fs::create_dir_all(&tmp).map_err(|e| say(&tmp, e))?;
    let made = super::super::sandbox_win::spawn::open_to_containers(&tmp).and_then(|()| fill(&tmp));
    if let Err(e) = made {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }
    // A virus scanner may still hold a file that was just written.
    let mut left = 20;
    while let Err(e) = std::fs::rename(&tmp, dir) {
        left -= 1;
        if dir.is_dir() || left == 0 {
            let _ = std::fs::remove_dir_all(&tmp);
            return if dir.is_dir() { Ok(()) } else { Err(say(dir, e)) };
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Ok(())
}

#[cfg(windows)]
fn stdlib(base: &Path, tmp: &Path) -> Result<(), String> {
    for e in std::fs::read_dir(base).map_err(|e| say(base, e))?.flatten() {
        let (from, name) = (e.path(), e.file_name());
        let lower = name.to_string_lossy().to_ascii_lowercase();
        if from.is_file() && (lower.ends_with(".dll") || lower == "python.exe" || lower.starts_with("license")) {
            std::fs::copy(&from, tmp.join(&name)).map_err(|e| say(&from, e))?;
        }
    }
    copy_tree(&base.join("DLLs"), &tmp.join("DLLs"))?;
    copy_tree(&base.join("Lib"), &tmp.join("Lib"))?;
    std::fs::write(tmp.join("aetox_boot.py"), BOOT).map_err(|e| say(tmp, e))
}

#[cfg(windows)]
fn package(files: &[(String, String)], tmp: &Path) -> Result<(), String> {
    let mut made = BTreeSet::new();
    for (from, rel) in files {
        let to = tmp.join(rel);
        if let Some(d) = to.parent() {
            if made.insert(d.to_path_buf()) {
                std::fs::create_dir_all(d).map_err(|e| say(d, e))?;
            }
        }
        match std::fs::copy(from, &to) {
            // A package lists .pyc files that nobody has made yet.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(say(Path::new(from), e)),
            Ok(_) => {}
        }
    }
    Ok(())
}

#[cfg(windows)]
fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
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

#[cfg(test)]
mod tests {
    #[test]
    fn imports_are_read_from_the_text() {
        let code = "import os, numpy as np; import a.b.c\nfrom x.y import z\n  from . import q\nfrom __future__ import annotations\nprint('import nothing')\n# import no\nfrom it\n";
        assert_eq!(super::imports(code).into_iter().collect::<Vec<_>>(), ["__future__", "a", "numpy", "os", "x"]);
    }
}
