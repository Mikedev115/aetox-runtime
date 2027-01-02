//! `aetox-rt cargo`: the Rust lane (ADR 0006). The person's own cargo, with one
//! difference: a dependency that any project on this computer has compiled is
//! copied instead of compiled again. A new checkout, a new worktree and a
//! `cargo clean` pay for their own code only.
//!
//! cargo calls this binary in place of rustc (`RUSTC_WRAPPER`). Only crates from
//! the registry or a git checkout are kept: cargo never edits those, and the key
//! holds everything else rustc reads: the compiler, the arguments, the variables
//! of the package, and the content of every crate it links and of the source its
//! build script wrote. Each project keeps its own target folder, and its own
//! crates and incremental state are not touched.
//!
//! On Windows a program or test of the person's own that is not optimised is
//! linked by the LLD that comes with their Rust, about a fifth of the time from
//! an edit to a program. Where LLD cannot, their linker does it.

use super::failf;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Tells this binary that cargo started it as its compiler.
pub const WRAP_ENV: &str = "AETOX_RUSTC_WRAP";
/// The oldest crates go when all of them are more than this.
const KEEP: u64 = 6 << 30;
/// Stands for the target folder in what is kept.
const OUT: &str = "\u{1}OUT\u{1}";

fn home() -> Option<PathBuf> {
    Some(PathBuf::from(super::scripts::user_cache_dir().ok()?).join("aetox-rt").join("crates"))
}

pub fn cmd_cargo(args: &[String]) -> i32 {
    let Some(cargo) = super::replay::look_path("cargo") else {
        failf("cargo: no cargo on PATH");
        return 2;
    };
    let (allow, _, args) = match super::confine::Allow::take(args, "") {
        Ok(a) => a,
        Err(e) => {
            failf(format!("cargo: {}", e));
            return 2;
        }
    };
    if allow.on {
        return super::confine::cargo::cmd(&cargo, &allow, args);
    }
    let mut c = Command::new(cargo);
    c.args(args);
    // Someone who has a wrapper of their own, like sccache, chose it.
    let own = ["RUSTC_WRAPPER", "CARGO_BUILD_RUSTC_WRAPPER"].iter().any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()));
    if let (false, Ok(me)) = (own, std::env::current_exe()) {
        c.env("RUSTC_WRAPPER", me).env(WRAP_ENV, "1");
    }
    let code = match c.status() {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            failf(format!("cargo: {}", e));
            return 2;
        }
    };
    trim();
    code
}

fn trim() {
    let Some(home) = home() else { return };
    let mut all: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
    for e in std::fs::read_dir(&home).into_iter().flatten().flatten() {
        let Ok(t) = e.metadata().and_then(|m| m.modified()) else { continue };
        let size = std::fs::read_dir(e.path()).into_iter().flatten().flatten().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum();
        all.push((t, size, e.path()));
    }
    let mut sum: u64 = all.iter().map(|x| x.1).sum();
    all.sort();
    for (_, size, p) in all {
        if sum <= KEEP {
            break;
        }
        sum -= size;
        let _ = std::fs::remove_dir_all(p);
    }
}

/// The body of the wrapper: `RUSTC ARGS`, as cargo wrote it.
pub fn rustc(args: &[String]) -> i32 {
    let Some((tool, rest)) = args.split_first() else { return 2 };
    let t0 = std::time::Instant::now();
    let unit = Unit::read(tool, rest);
    let had = unit.as_ref().is_some_and(|u| u.place.is_dir());
    let code = match &unit {
        Some(u) => u.make(tool, rest),
        None => match lld(rest) {
            Some(with) => linked(tool, rest, &with),
            None => plain(tool, rest),
        },
    };
    if let (Some(f), Some(n)) = (std::env::var_os("AETOX_CARGO_LOG"), rest.iter().skip_while(|a| *a != "--crate-name").nth(1)) {
        let what = if unit.is_none() { "built" } else if had { "taken" } else { "kept" };
        let line = format!("{what} {n} {} ms\n", t0.elapsed().as_millis());
        let _ = std::fs::File::options().append(true).create(true).open(f).and_then(|mut f| f.write_all(line.as_bytes()));
    }
    code
}

fn plain(tool: &str, rest: &[String]) -> i32 {
    match Command::new(tool).args(rest).status() {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            failf(format!("cargo: cannot start {}: {}", tool, e));
            2
        }
    }
}

/// What to add for LLD to link this. None where another linker does: an
/// optimised build is what people ship, and who names a linker or gives it
/// arguments chose it.
fn lld(rest: &[String]) -> Option<Vec<String>> {
    if !cfg!(windows) || !quick_program(rest) {
        return None;
    }
    // cargo tells its own path, <toolchain>/bin/cargo.exe.
    let libs = PathBuf::from(std::env::var_os("CARGO")?).parent()?.parent()?.join("lib").join("rustlib");
    let host = std::fs::read_dir(&libs).ok()?.flatten().find(|e| e.path().join("bin").join("rust-lld.exe").is_file())?;
    let bin = host.path().join("bin");
    let name = host.file_name().to_string_lossy().into_owned();
    if rest.iter().enumerate().any(|(i, a)| a.strip_prefix("--target=").is_some_and(|t| t != name) || (a == "--target" && rest.get(i + 1) != Some(&name))) {
        return None;
    }
    if name.ends_with("-msvc") {
        return Some(vec![format!("-Clinker={}", bin.join("rust-lld.exe").display())]);
    }
    let dir = bin.join("gcc-ld");
    (name.ends_with("-gnu") && dir.join("ld.lld.exe").is_file())
        .then(|| vec![format!("-Clink-arg=-B{}", dir.to_string_lossy().replace('\\', "/")), "-Clink-arg=-fuse-ld=lld".into()])
}

fn quick_program(rest: &[String]) -> bool {
    let mut program = false;
    let mut links = false;
    for (i, a) in rest.iter().enumerate() {
        let next = rest.get(i + 1).map_or("", String::as_str);
        let code = if a == "-C" || a == "--codegen" { Some(next) } else { a.strip_prefix("-C").or_else(|| a.strip_prefix("--codegen=")) };
        if code.is_some_and(|c| c.starts_with("link") || (c.starts_with("opt-level=") && c != "opt-level=0")) || a == "-O" {
            return false;
        }
        program |= a == "--test" || (a == "--crate-type" && next == "bin") || a == "--crate-type=bin";
        links |= a.strip_prefix("--emit=").is_some_and(|e| e.split(',').any(|e| e == "link"));
    }
    program && links
}

/// Links with LLD; again as the person has it where that failed. What rustc
/// says of the code goes on as it comes and once.
fn linked(tool: &str, rest: &[String], with: &[String]) -> i32 {
    let Ok(mut child) = Command::new(tool).args(rest).args(with).stderr(Stdio::piped()).spawn() else {
        return plain(tool, rest);
    };
    let (mut said, mut held) = (BTreeSet::new(), false);
    let mut each = |from: std::process::ChildStderr, again: bool| {
        let mut from = BufReader::new(from);
        let mut line = Vec::new();
        while from.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            let text = String::from_utf8_lossy(&line);
            held |= !again && ["linking with `", "linker `"].iter().any(|m| text.contains(m)) && text.contains("error");
            if if again { !said.contains(&line) } else { !held } {
                let _ = crate::out::stderr().write_all(&line);
            }
            if !again {
                said.insert(line.clone());
            }
            line.clear();
        }
        held
    };
    let failed = child.stderr.take().is_some_and(|e| each(e, false));
    let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(1);
    if code == 0 || !failed {
        return code;
    }
    let Ok(mut child) = Command::new(tool).args(rest).stderr(Stdio::piped()).spawn() else { return code };
    if let Some(e) = child.stderr.take() {
        each(e, true);
    }
    child.wait().ok().and_then(|s| s.code()).unwrap_or(1)
}

/// One crate that may be kept.
struct Unit {
    out: PathBuf,
    /// The profile's folder in the target folder. All paths in what is kept
    /// that change from project to project begin with it.
    base: PathBuf,
    /// How the names of its files begin and go on: the crate, and the hash cargo
    /// put into them. Without one the folder is this crate's own.
    name: String,
    tail: String,
    /// It uses no other crate, so cargo has nothing to compare its age with.
    alone: bool,
    place: PathBuf,
}

impl Unit {
    fn read(tool: &str, rest: &[String]) -> Option<Unit> {
        let stem = Path::new(tool).file_stem()?.to_str()?;
        if stem != "rustc" {
            return None; // clippy and the like look at the person's own code
        }
        let (mut out, mut tail, mut input, mut name, mut key) = (None, None, None, None, String::new());
        let mut alone = true;
        let mut it = rest.iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--out-dir" => out = it.next().map(PathBuf::from),
                "--crate-name" => {
                    name = it.next().cloned();
                    key.push_str(&format!("name {name:?}\n"));
                }
                "--extern" => {
                    let v = it.next()?;
                    alone = false;
                    match v.split_once('=') {
                        Some((n, f)) => key.push_str(&format!("extern {n} {}\n", digest_file(Path::new(f))?)),
                        None => key.push_str(&format!("extern {v}\n")),
                    }
                }
                // Where to look for the crates above; what is found is in the key.
                "-L" => {
                    if !it.next()?.starts_with("dependency=") {
                        return None;
                    }
                }
                "-C" | "--codegen" => {
                    let v = it.next()?;
                    if v.starts_with("incremental=") {
                        return None;
                    }
                    if let Some(t) = v.strip_prefix("extra-filename=") {
                        tail = Some(t.to_string());
                    }
                    key.push_str(&format!("C {v}\n"));
                }
                _ => {
                    if a.starts_with("-Cincremental") || a.starts_with("-lnative") || a.starts_with('@') || a == "-" {
                        return None;
                    }
                    if !a.starts_with('-') && a.ends_with(".rs") {
                        input = Some(PathBuf::from(a));
                    }
                    key.push_str(a);
                    key.push('\n');
                }
            }
        }
        let (out, name, input): (PathBuf, String, PathBuf) = (out?, name?, input?);
        let tail = tail.unwrap_or_default();
        let units = out.ancestors().find(|a| a.file_name().is_some_and(|n| n == "build" || n == "deps"))?;
        if tail.is_empty() && units.file_name().is_some_and(|n| n == "deps") {
            return None; // a folder it shares, and no way to tell its files
        }
        let base = units.parent()?.to_path_buf();
        // Only what cargo unpacked and nobody edits.
        let cargo_home = std::env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| {
            std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(|h| PathBuf::from(h).join(".cargo"))
        })?;
        let cwd = std::env::current_dir().ok()?;
        let input = cwd.join(input);
        if !input.starts_with(cargo_home.join("registry").join("src")) && !input.starts_with(cargo_home.join("git").join("checkouts")) {
            return None;
        }
        if let Some(o) = std::env::var_os("OUT_DIR") {
            key.push_str(&written(Path::new(&o), input.parent()?)?);
        }
        let stamp = std::fs::metadata(tool).and_then(|m| m.modified()).ok()?;
        key.push_str(&format!("{tool} {stamp:?}\n{}\n", cwd.display()));
        let vars: BTreeSet<String> = std::env::vars()
            .filter(|(k, _)| {
                (k.starts_with("CARGO_PKG_") || k.starts_with("CARGO_CFG_") || k.starts_with("CARGO_CRATE") || k.starts_with("RUSTC_") || k.starts_with("RUSTFLAGS"))
                    && k != "RUSTC_WRAPPER"
                    && k != "RUSTC_WORKSPACE_WRAPPER"
            })
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        key.extend(vars.iter().map(|v| format!("{v}\n")));
        Some(Unit { place: home()?.join(hex(key.as_bytes())), out, base, name, tail, alone })
    }

    fn make(&self, tool: &str, rest: &[String]) -> i32 {
        if let Some(said) = self.take() {
            eprint!("{}", said);
            return 0;
        }
        // cargo starts the crates that wait for this one at the line that says
        // its metadata is there, so every line goes on as it comes.
        let mut child = match Command::new(tool).args(rest).stderr(Stdio::piped()).spawn() {
            Ok(c) => c,
            Err(e) => {
                failf(format!("cargo: cannot start {}: {}", tool, e));
                return 2;
            }
        };
        let mut said = String::new();
        if let Some(e) = child.stderr.take() {
            let mut r = BufReader::new(e);
            let mut line = Vec::new();
            while r.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                let _ = crate::out::stderr().write_all(&line);
                said.push_str(&String::from_utf8_lossy(&line));
                line.clear();
            }
        }
        let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(1);
        if code == 0 {
            let _ = self.keep(&said);
        }
        code
    }

    fn mine(&self, name: &str) -> bool {
        let after = if self.tail.is_empty() {
            name.strip_prefix(&self.name)
        } else {
            name.split_once(&self.tail).map(|x| x.1)
        };
        after.is_some_and(|end| end.is_empty() || end.starts_with('.'))
    }

    /// Text with the target folder in it, both as it is and as JSON writes it.
    fn swap(&self, s: &str, to_kept: bool) -> String {
        let here = self.base.to_string_lossy().into_owned();
        let json = here.replace('\\', "\\\\");
        let esc = format!("{OUT}j");
        if to_kept {
            // The longer spelling first: it holds the shorter one where they are equal.
            let s = if json != here { s.replace(&json, &esc) } else { s.to_string() };
            s.replace(&here, OUT)
        } else {
            s.replace(&esc, &json).replace(OUT, &here)
        }
    }

    fn keep(&self, said: &str) -> std::io::Result<()> {
        let new = self.place.with_extension(format!("{}", std::process::id()));
        std::fs::create_dir_all(&new)?;
        let mut any = false;
        for e in std::fs::read_dir(&self.out)?.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !self.mine(&name) || !e.file_type()?.is_file() {
                continue;
            }
            any = true;
            if name.ends_with(".d") {
                std::fs::write(new.join(&name), self.swap(&std::fs::read_to_string(e.path())?, true))?;
            } else {
                // Nobody writes into these again: rustc and cargo make a new file
                // and take the old name away.
                let to = new.join(&name);
                std::fs::hard_link(e.path(), &to).or_else(|_| std::fs::copy(e.path(), &to).map(|_| ()))?;
            }
        }
        std::fs::write(new.join("said"), self.swap(said, true))?;
        // The first one to finish wins; they are the same.
        if !any || std::fs::rename(&new, &self.place).is_err() {
            let _ = std::fs::remove_dir_all(&new);
        }
        Ok(())
    }

    /// Lays the kept files into the target folder; what rustc said then.
    fn take(&self) -> Option<String> {
        let said = std::fs::read_to_string(self.place.join("said")).ok()?;
        for e in std::fs::read_dir(&self.place).ok()?.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name == "said" {
                continue;
            }
            let to = self.out.join(&name);
            if name.ends_with(".d") {
                std::fs::write(&to, self.swap(&std::fs::read_to_string(e.path()).ok()?, false)).ok()?;
            } else {
                // New files, not links: cargo compares times, and a crate older
                // than one it uses would be built again next time.
                let _ = std::fs::remove_file(&to);
                // A program is another matter: a new one is looked at by the virus
                // scanner before it starts, a link is the file it knows.
                if self.alone && self.tail.is_empty() && std::fs::hard_link(e.path(), &to).is_ok() {
                    continue;
                }
                std::fs::copy(e.path(), &to).ok()?;
                std::fs::File::options().write(true).open(&to).and_then(|f| f.set_modified(std::time::SystemTime::now())).ok()?;
            }
        }
        // Used now: `trim` lets the oldest go.
        let _ = std::fs::File::options().write(true).open(self.place.join("said")).and_then(|f| f.set_modified(std::time::SystemTime::now()));
        Some(self.swap(&said, false))
    }
}

/// What a build script wrote, for the key. None where the crate may be tied to
/// the place: it wrote something that is not source, or the crate asks where the
/// folder is for another reason than to include a file of it.
fn written(dir: &Path, src: &Path) -> Option<String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).collect();
    if files.is_empty() {
        return Some(String::new());
    }
    files.sort();
    let mut key = String::new();
    for f in &files {
        if !f.is_file() || f.extension().is_none_or(|e| e != "rs") {
            return None;
        }
        key.push_str(&format!("wrote {} {}\n", f.file_name()?.to_string_lossy(), digest_file(f)?));
    }
    static USE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r#"include!\s*\(\s*concat!\s*\(\s*env!\s*\(\s*"OUT_DIR"\s*\)"#).unwrap());
    let mut todo = vec![src.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).ok()?.flatten() {
            let p = e.path();
            if p.is_dir() {
                todo.push(p);
            } else if p.extension().is_some_and(|e| e == "rs") {
                let s = std::fs::read_to_string(&p).ok()?;
                if s.matches("OUT_DIR").count() != USE.find_iter(&s).count() {
                    return None;
                }
            }
        }
    }
    Some(key)
}

fn hex(b: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, b).as_ref()[..16].iter().map(|b| format!("{b:02x}")).collect()
}

fn digest_file(p: &Path) -> Option<String> {
    Some(hex(&std::fs::read(p).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_quick_program_gets_lld() {
        let q = |s: &str| quick_program(&s.split(' ').map(String::from).collect::<Vec<_>>());
        assert!(q("--crate-name x src/main.rs --crate-type bin --emit=dep-info,link -C debuginfo=2"));
        assert!(q("--crate-name x src/lib.rs --emit=dep-info,link -Copt-level=0 --test"));
        assert!(!q("src/main.rs --crate-type bin --emit=dep-info,link -C opt-level=3"));
        assert!(!q("src/main.rs --crate-type bin --emit=dep-info,metadata"));
        assert!(!q("src/main.rs --crate-type bin --emit=dep-info,link -C linker=mine.exe"));
        assert!(!q("src/main.rs --crate-type bin --emit=dep-info,link -C link-arg=/STACK:1"));
        assert!(!q("src/lib.rs --crate-type lib --emit=dep-info,metadata,link"));
    }

    #[test]
    fn a_target_folder_is_taken_out_and_put_back() {
        let u = |o: &str| Unit { out: o.into(), base: o.into(), name: "x".into(), tail: "-0123456789ab".into(), alone: true, place: PathBuf::new() };
        let (a, b) = if cfg!(windows) { (r"C:\one\deps", r"D:\two\deps") } else { ("/one/deps", "/two/deps") };
        let said = format!("{{\"artifact\":\"{}\"}}\n{}", format!("{a}/x").replace('\\', "\\\\"), a);
        let kept = u(a).swap(&said, true);
        assert!(!kept.contains("one"), "{kept}");
        assert_eq!(u(b).swap(&kept, false), format!("{{\"artifact\":\"{}\"}}\n{}", format!("{b}/x").replace('\\', "\\\\"), b));
        assert!(u(a).mine("libserde-0123456789ab.rlib") && u(a).mine("build_script_build-0123456789ab"));
        assert!(!u(a).mine("libserde-0123456789abc.rlib"));
        let own = Unit { tail: String::new(), name: "build_script_build".into(), ..u(a) };
        assert!(own.mine("build_script_build.exe") && own.mine("build_script_build") && !own.mine("build_script_build2.exe"));
    }
}
