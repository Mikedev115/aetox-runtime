//! `aetox-rt cmake`: the C and C++ lane (ADR 0006). The person's own cmake and
//! GCC, with three differences:
//!
//! - An object that this computer has made is taken, not made again: after a
//!   clean, on another branch, and in another checkout. GCC writes the folder into
//!   the debug information, so the object is made with a stand-in for it, and each
//!   checkout gets its own path. Where the folder is in the program too, because of an
//!   `assert`, the assembler's text is kept and assembled again with the other
//!   path. An object that holds it for any other reason serves that folder only.
//! - A source that is edited again and again gets its `#include` lines
//!   precompiled in the background. They are used only after the last version of
//!   that source came out the same to the byte with them and without.
//! - A program that is not optimised is linked by LLD where there is one, and by
//!   their linker where LLD fails.
//!
//! cmake writes this binary in front of the compiler and the linker
//! (`CMAKE_<LANG>_COMPILER_LAUNCHER`), so a `ninja` by hand goes through it too.
//! What is not a plain GCC compile of one file is handed to the compiler as it is.

use super::failf;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

/// `aetox-rt cc-wrap COMPILER ARGS`, as cmake runs it.
pub const WRAP_VERB: &str = "cc-wrap";
/// `aetox-rt cc-head FOLDER`: precompiles the `#include` lines of one source.
pub const HEAD_VERB: &str = "cc-head";
/// In the key of everything kept: raise it when what is kept changes.
const FORM: &str = "aetox-cc 3";
/// The oldest objects go when all of them are more than this.
const KEEP: u64 = 4 << 30;
/// Precompiled heads are about 150 MB each.
const HEADS: usize = 6;
/// Versions of the headers that one source is kept for.
const ENTRIES: usize = 12;
/// A compile shorter than this gains nothing from a head.
const SLOW: Duration = Duration::from_millis(1500);
/// How far the clock of a file may be behind the clock of the program.
const TICK: Duration = Duration::from_millis(20);
/// What stands for the source and the build folder in an object: longer than
/// the folder itself, so that the real one fits in its place.
const ROOM: usize = 220;

fn home() -> Option<PathBuf> {
    Some(PathBuf::from(super::scripts::user_cache_dir().ok()?).join("aetox-rt").join("cc"))
}

pub fn cmd_cmake(args: &[String]) -> i32 {
    let Some(cmake) = super::replay::look_path("cmake") else {
        failf("cmake: no cmake on PATH");
        return 2;
    };
    let mut c = Command::new(cmake);
    c.args(args);
    if let Ok(me) = std::env::current_exe() {
        let me = format!("{};{}", me.to_string_lossy().replace('\\', "/"), WRAP_VERB);
        for lang in ["C", "CXX"] {
            for what in ["COMPILER", "LINKER"] {
                // Someone who has a launcher of their own, like ccache, chose it.
                let name = format!("CMAKE_{lang}_{what}_LAUNCHER");
                if std::env::var_os(&name).is_none_or(|v| v.is_empty()) {
                    c.env(name, &me);
                }
            }
        }
    }
    match c.status() {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            failf(format!("cmake: {}", e));
            2
        }
    }
}

/// The body of the launcher: `COMPILER ARGS`, as cmake wrote it.
pub fn wrap(args: &[String]) -> i32 {
    let Some((tool, rest)) = args.split_first() else { return 2 };
    let t0 = Instant::now();
    let (what, code) = match Job::read(tool, rest) {
        Some(job) => job.make(),
        None => match lld(tool, rest) {
            Some(with) => linked(tool, rest, &with),
            None => ("plain", plain(tool, rest)),
        },
    };
    if let Some(f) = std::env::var_os("AETOX_CC_LOG") {
        let name = rest.iter().skip_while(|a| *a != "-o").nth(1).map_or("", String::as_str);
        let line = format!("{what} {name} {} ms\n", t0.elapsed().as_millis());
        let _ = std::fs::File::options().append(true).create(true).open(f).and_then(|mut f| f.write_all(line.as_bytes()));
    }
    code
}

fn plain(tool: &str, rest: &[String]) -> i32 {
    match Command::new(tool).args(rest).status() {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            failf(format!("cmake: cannot start {}: {}", tool, e));
            2
        }
    }
}

// ---- where the project is ----

/// The two folders that change from checkout to checkout.
#[derive(Clone, Serialize, Deserialize)]
struct Roots {
    source: String,
    build: String,
}

impl Roots {
    /// From the CMakeCache.txt of the build folder this runs in.
    fn find(cwd: &Path) -> Option<Roots> {
        let at = cwd.ancestors().find(|d| d.join("CMakeCache.txt").is_file())?;
        let text = std::fs::read_to_string(at.join("CMakeCache.txt")).ok()?;
        let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)).map(|v| drive(v.trim_end().trim_end_matches('/')));
        let r = Roots { source: get("CMAKE_HOME_DIRECTORY:INTERNAL=")?, build: get("CMAKE_CACHEFILE_DIR:INTERNAL=")? };
        // A build folder that was moved or copied is not this one, and a project in
        // the root of a disk would be found in every path.
        (same_path(&r.build, &slashed(at)) && r.source.len() > 3 && r.build.len() > 3).then_some(r)
    }

    /// The folders with their names in what is kept, the longer one first: one
    /// may be inside the other.
    fn pairs(&self) -> Vec<(&str, char)> {
        let mut v = vec![(self.source.as_str(), 'S')];
        if self.build != self.source {
            v.push((self.build.as_str(), 'B'));
        }
        v.sort_by_key(|p| std::cmp::Reverse(p.0.len()));
        v
    }

    /// Text without the folders: `\u{1}S/src/a.c`.
    fn hide(&self, s: &str) -> String {
        let mut s = s.to_string();
        for (root, name) in self.pairs() {
            for (from, to) in [(root.to_string(), format!("\u{1}{name}")), (root.replace('/', "\\"), format!("\u{1}{}", name.to_ascii_lowercase()))] {
                if !s.contains(&from) {
                    continue;
                }
                let (mut out, mut left) = (String::new(), s.as_str());
                while let Some(i) = left.find(&from) {
                    let after = &left[i + from.len()..];
                    out.push_str(&left[..i]);
                    // `/a/one` is not the beginning of `/a/one2`.
                    let whole = !after.starts_with(|c: char| c.is_alphanumeric() || "_-.+~ ".contains(c));
                    out.push_str(if whole { &to } else { &from });
                    left = after;
                }
                out.push_str(left);
                s = out;
                if from == to {
                    break;
                }
            }
        }
        s
    }

    fn show(&self, s: &str) -> String {
        if !s.contains('\u{1}') {
            return s.to_string();
        }
        s.replace("\u{1}S", &self.source).replace("\u{1}B", &self.build).replace("\u{1}s", &self.source.replace('/', "\\")).replace("\u{1}b", &self.build.replace('/', "\\"))
    }

    fn mine(&self, path: &str) -> bool {
        self.hide(path).starts_with('\u{1}')
    }

    fn both(&self) -> String {
        format!("{}|{}", self.source, self.build)
    }

    /// The folder is in here, in a spelling that a program can hold.
    fn within(&self, b: &[u8]) -> bool {
        self.pairs().iter().any(|(root, _)| {
            [root.to_string(), root.replace('/', "\\")].iter().any(|r| {
                let wide: Vec<u8> = r.encode_utf16().flat_map(u16::to_le_bytes).collect();
                let wider: Vec<u8> = r.chars().flat_map(|c| (c as u32).to_le_bytes()).collect();
                holds(b, r.as_bytes()) || holds(b, &wide) || holds(b, &wider)
            })
        })
    }
}

/// cmake writes the disk of one of the two in small letters, and gives GCC both in
/// capitals.
fn drive(p: &str) -> String {
    match p.as_bytes() {
        [d, b':', ..] => format!("{}{}", d.to_ascii_uppercase() as char, &p[1..]),
        _ => p.to_string(),
    }
}

fn slashed(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn same_path(a: &str, b: &str) -> bool {
    if cfg!(windows) { a.eq_ignore_ascii_case(b) } else { a == b }
}

fn holds(b: &[u8], what: &[u8]) -> bool {
    next(b, what).is_some()
}

fn next(b: &[u8], what: &[u8]) -> Option<usize> {
    let (first, len) = (*what.first()?, what.len());
    let mut at = 0;
    while at + len <= b.len() {
        at += b[at..=b.len() - len].iter().position(|x| *x == first)?;
        if &b[at..at + len] == what {
            return Some(at);
        }
        at += 1;
    }
    None
}

/// The stand-in for a folder in an object.
fn stand(name: char) -> String {
    let mut s = format!("AETOX-FOLDER-{name}");
    while s.len() < ROOM {
        s.push('_');
    }
    s
}

/// Puts the real folders in the place of the stand-ins. The strings of DWARF 5
/// are found by where they begin, so a shorter one may leave zeros behind it.
fn settle(mut b: Vec<u8>, roots: &Roots) -> Vec<u8> {
    for (root, name) in roots.pairs() {
        let mark = stand(name);
        let mut at = 0;
        while let Some(i) = next(&b[at..], mark.as_bytes()).map(|i| i + at) {
            let end = b[i..].iter().position(|c| *c == 0).map_or(b.len(), |n| i + n);
            let rest = b[i + ROOM..end].to_vec();
            // The working folder, as Windows writes it.
            let root = if rest.starts_with(b"\\") { root.replace('/', "\\") } else { root.to_string() };
            let new: Vec<u8> = root.bytes().chain(rest).collect();
            b[i..end].fill(0);
            b[i..i + new.len()].copy_from_slice(&new);
            at = i + new.len();
        }
    }
    b
}

// ---- one compile ----

struct Job {
    tool: String,
    /// As they came, for the compiler.
    args: Vec<String>,
    /// With the response files opened, for the key.
    all: Vec<String>,
    src: String,
    out: String,
    dep: String,
    target: String,
    /// `-I`, `-iquote`, `-isystem`: where a header may appear.
    dirs: Vec<String>,
    debug: bool,
    roots: Roots,
    cwd: PathBuf,
    place: PathBuf,
    /// The key of all but the text of the source.
    how: String,
    text: Vec<u8>,
    /// Objects can move from folder to folder.
    moves: bool,
}

/// What was read to make one object, and what came of it.
#[derive(Serialize, Deserialize, Clone)]
struct Entry {
    /// Every file, with what it was.
    deps: Vec<(String, String)>,
    /// Names that `__has_include` asked for.
    asks: Vec<String>,
    /// Which of the names of these files exist in the folders of the project:
    /// a new header may come before one of them.
    near: String,
    /// The folders it is good for, where that is not all.
    bound: Option<String>,
    said: String,
    object: String,
    /// The text for the assembler, of an object that has the folder in it.
    text: Option<String>,
    /// The folders it was made in.
    from: String,
    /// The project's files speak of `__FILE__` or the like.
    names: bool,
    /// But nothing but `assert` came to use it. Looked at when another folder
    /// asks: it takes a third of a compile.
    asserts: Option<bool>,
}

/// Flags whose value is the next argument.
const PAIRS: [&str; 14] = ["-I", "-iquote", "-isystem", "-idirafter", "-D", "-U", "-MF", "-MT", "-MQ", "-o", "-x", "-A", "-Xassembler", "-Xpreprocessor"];

/// Flags that write another file, read one that is not in the list of
/// dependencies, or make an object that this cannot look into.
const NOT: [&str; 35] = [
    "-save-temps", "--coverage", "-coverage", "-fprofile", "-ftest-coverage", "-fcondition-coverage", "-fpath-coverage", "-fauto-profile", "-gsplit", "-gz", "-flto",
    "-fdump", "-fplugin", "-specs", "--specs", "-wrapper", "-Wp,", "-Wa,", "-Xassembler", "-Xpreprocessor", "-include", "-imacros", "-ftime-report", "-fstack-usage",
    "-fcallgraph", "-fopt-info", "-aux-info", "-fdebug-prefix", "-ffile-prefix", "-fmacro-prefix", "-fdiagnostics-format", "-fdiagnostics-add", "-B", "-fdeps-file", "-fdeps-target",
];

impl Job {
    fn read(tool: &str, rest: &[String]) -> Option<Job> {
        if !rest.iter().any(|a| a == "-c") {
            return None;
        }
        // What the environment adds is not in the arguments.
        if ["CPATH", "C_INCLUDE_PATH", "CPLUS_INCLUDE_PATH", "GCC_EXEC_PREFIX", "COMPILER_PATH", "DEPENDENCIES_OUTPUT", "SUNPRO_DEPENDENCIES", "GCC_COMPARE_DEBUG"].iter().any(|k| std::env::var_os(k).is_some()) {
            return None;
        }
        let who = std::fs::canonicalize(super::replay::look_path(tool)?).ok()?;
        if !is_gcc(&who.file_stem()?.to_string_lossy()) {
            return None;
        }
        let mut all = Vec::new();
        for a in rest {
            match a.strip_prefix('@') {
                Some(f) => all.extend(split(&std::fs::read_to_string(f).ok()?)?),
                None => all.push(a.clone()),
            }
        }
        let cwd = std::env::current_dir().ok()?;
        let roots = Roots::find(&cwd)?;
        let (mut src, mut out, mut dep, mut target) = (None, None, None, None);
        let (mut dirs, mut how) = (Vec::new(), String::new());
        let (mut debug, mut md, mut old) = (false, false, false);
        let mut it = all.iter();
        while let Some(a) = it.next() {
            if a == "-" || a.starts_with('@') || a == "-E" || a == "-S" || (a.starts_with("-M") && !["-MD", "-MF", "-MT", "-MQ"].contains(&a.as_str())) {
                return None;
            }
            if a != "-Wa,-mbig-obj" && NOT.iter().any(|n| a.starts_with(n)) {
                return None;
            }
            let value = if PAIRS.contains(&a.as_str()) { Some(it.next()?) } else { None };
            match (a.as_str(), value) {
                ("-o", Some(v)) => out = Some(v.clone()),
                ("-MF", Some(v)) => dep = Some(v.clone()),
                ("-MT" | "-MQ", Some(v)) => {
                    if target.replace(v.clone()).is_some() {
                        return None;
                    }
                }
                ("-x", Some(v)) if v != "c" && v != "c++" => return None,
                // A definition may be measured or compared, and then the folder is
                // in the object without a trace of its name.
                ("-D" | "-U", Some(v)) => how.push_str(&format!("{a} {v}\n")),
                (_, Some(v)) => {
                    if a.starts_with("-i") || a == "-I" {
                        dirs.push(v.clone());
                    }
                    how.push_str(&format!("{a} {}\n", roots.hide(v)));
                }
                ("-MD", _) => md = true,
                _ if a.starts_with("-D") => how.push_str(&format!("{a}\n")),
                _ if a.starts_with("-fmodule-mapper=") => {
                    // cmake gives one to every source of C++20. It matters only
                    // where there are modules.
                    let map = std::fs::read_to_string(cwd.join(&a[16..])).ok()?;
                    if map.lines().any(|l| !l.trim().is_empty() && !l.starts_with("$root")) {
                        return None;
                    }
                    how.push_str("-fmodule-mapper\n");
                }
                _ if a.starts_with("-fdeps-") => {}
                _ if !a.starts_with('-') => {
                    if src.replace(a.clone()).is_some() {
                        return None;
                    }
                }
                _ => {
                    if a.starts_with("-g") {
                        debug = a != "-g0";
                        old |= ["-gdwarf-2", "-gdwarf-3", "-gdwarf-4", "-gstabs", "-gcoff", "-gxcoff", "-gvms", "-gcodeview", "-gas-loc"].iter().any(|o| a.starts_with(o));
                    }
                    if let Some(d) = a.strip_prefix("-I") {
                        dirs.push(d.to_string());
                    }
                    how.push_str(&roots.hide(a));
                    how.push('\n');
                }
            }
        }
        let (src, out): (String, String) = (src?, out?);
        let ext = Path::new(&src).extension()?.to_str()?;
        if !md || !["c", "cc", "cp", "cxx", "cpp", "c++", "C", "CPP"].contains(&ext) {
            return None;
        }
        let text = std::fs::read(cwd.join(&src)).ok()?;
        if all.iter().any(|a| a.starts_with("-fmodule")) && has_modules(&text) {
            return None;
        }
        let m = std::fs::metadata(&who).ok()?;
        how.push_str(&format!("{FORM}\n{} {} {:?}\n{}\n{}\n", who.display(), m.len(), m.modified().ok()?, roots.hide(&slashed(&cwd)), roots.hide(&src)));
        for k in ["LANG", "LC_ALL", "LC_MESSAGES", "SOURCE_DATE_EPOCH", "GCC_COLORS", "TERM"] {
            how.push_str(&format!("{k}={:?}\n", std::env::var_os(k)));
        }
        how.push_str(&format!("{}\n", std::io::stderr().is_terminal()));
        let home = home()?;
        // Only what is in debug information is in the way of a move.
        let moves = !debug || (!old && roots.source.len() <= ROOM && roots.build.len() <= ROOM && knows_dwarf5(&home, tool, &hex(format!("{} {:?}", who.display(), m.modified().ok()?).as_bytes())));
        let key = hex(format!("{how}{moves}{}", hex(&text)).as_bytes());
        let dep = dep.unwrap_or_else(|| Path::new(&out).with_extension("d").to_string_lossy().into_owned());
        Some(Job {
            place: home.join(&key[..2]).join(&key[2..]),
            target: target.unwrap_or_else(|| out.clone()),
            tool: tool.into(),
            args: rest.to_vec(),
            all,
            src,
            out,
            dep,
            dirs,
            debug,
            roots,
            cwd,
            how: format!("{how}{moves}"),
            text,
            moves,
        })
    }

    /// What to add for the folders to be stand-ins.
    fn maps(&self) -> Vec<String> {
        if !self.debug || !self.moves {
            return Vec::new();
        }
        // GCC takes the last that fits, so the longer folder goes last.
        self.roots.pairs().iter().rev().flat_map(|(root, name)| maps(root, &stand(*name))).collect()
    }

    fn make(&self) -> (&'static str, i32) {
        let mut look = Look::default();
        let mut entries = self.entries();
        if let Some(e) = entries.iter().find(|e| self.fits(e, &mut look)) {
            if self.take(e).is_some() {
                return ("taken", 0);
            }
        }
        // Made in another folder, and the folder may be in it or have made it what it is.
        let mut asserts = None;
        for i in 0..entries.len() {
            let e = &entries[i];
            if e.from == self.roots.both() || !self.same_files(e, &mut look) {
                continue;
            }
            asserts = e.asserts.or(asserts).or_else(|| Some(self.only_asserts()));
            entries[i].asserts = asserts;
            let e = entries[i].clone();
            if asserts != Some(true) {
                continue;
            }
            if e.bound.is_none() && self.take(&e).is_some() {
                let _ = self.note(&entries);
                return ("taken", 0);
            }
            if let Some((new, raw)) = self.assemble(&e) {
                entries.insert(0, new);
                entries.truncate(ENTRIES);
                let _ = self.keep(&entries[0], &entries, &raw, None);
                return ("moved", 0);
            }
        }
        let start = SystemTime::now();
        let t0 = Instant::now();
        let head = Head::of(self);
        let mut with = None;
        if let Some((h, ok)) = head.as_ref().and_then(|h| Some((h, h.ready(self, &mut look)?))) {
            if let Some((code, said)) = self.run(&["-include".to_string(), slashed(&h.dir.join("pre.h"))]) {
                // It was the same as without for the last version of this source, so
                // an error is one of the source. Trouble with the file itself is not.
                if code == 0 || (code == 1 && !said.contains("pre.h")) {
                    with = Some((code, said, Some(ok)));
                }
            }
        }
        let (code, said, ok) = match with {
            Some(w) => w,
            None => match self.run(&[]) {
                Some((code, said)) => (code, said, None),
                None => return ("plain", plain(&self.tool, &self.args)),
            },
        };
        let _ = crate::out::stderr().write_all(said.as_bytes());
        // Taken away at once, whatever comes.
        let asm = std::fs::read(self.asm()).ok();
        let _ = std::fs::remove_file(self.asm());
        if code != 0 {
            return ("failed", code);
        }
        let headed = ok.is_some();
        let took = t0.elapsed();
        let Ok(raw) = std::fs::read(self.cwd.join(&self.out)) else { return ("built", 0) };
        // The stand-ins must not stay: this comes before all that may give up.
        if self.debug && self.moves {
            let real = settle(raw.clone(), &self.roots);
            if let Err(e) = std::fs::write(self.cwd.join(&self.out), real) {
                failf(format!("cmake: cannot write {}: {}", self.out, e));
                return ("failed", 1);
            }
        }
        let Some(mut deps) = std::fs::read_to_string(self.cwd.join(&self.dep)).ok().and_then(|t| read_deps(&t)) else { return ("built", 0) };
        if let Some(ok) = ok {
            // GCC lists the head, not what is in it.
            deps.retain(|d| !d.contains(".h.gch") && !d.ends_with("/pre.h"));
            let had: HashSet<String> = deps.iter().cloned().collect();
            deps.extend(ok.deps.iter().map(|d| self.roots.show(&d.0)).filter(|d| !had.contains(d)));
            if std::fs::write(self.cwd.join(&self.dep), write_deps(&self.target, &deps)).is_err() {
                return ("failed", 1);
            }
        }
        let bound = !self.moves || self.roots.within(&raw);
        let mut kept = self.entry(&deps, start, bound, &said, &raw);
        let asm = asm.and_then(|a| String::from_utf8(a).ok()).map(|a| self.roots.hide(&a)).filter(|a| self.debug && self.moves && a.contains("\u{1}") && plain_path(&self.roots));
        if let Some(e) = &mut kept {
            e.asserts = asserts;
            // One that is bound by its list of files too has no use for the text.
            if let (true, true, Some(a)) = (bound, e.text.is_some(), &asm) {
                e.text = Some(format!("{}.s", hex(a.as_bytes())));
            } else {
                e.text = None;
            }
        }
        if let Some(e) = &kept {
            entries.retain(|o| o.object != e.object);
            entries.insert(0, e.clone());
            entries.truncate(ENTRIES);
            let _ = self.keep(e, &entries, &raw, asm.as_deref());
        }
        if let (Some(h), Some(e), false) = (&head, &kept, headed) {
            h.seen(self, e, took);
        }
        (if headed { "headed" } else if kept.is_none() { "built" } else if bound { "bound" } else { "kept" }, 0)
    }

    /// The compile itself, and what it said. In the two steps GCC makes of it
    /// anyway, so that the text between them can be had.
    fn run(&self, more: &[String]) -> Option<(i32, String)> {
        let asm = self.between();
        let (mut args, mut out) = (Vec::new(), 0);
        let mut it = self.args.iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "-c" => args.push("-S".to_string()),
                "-o" => {
                    it.next()?;
                    out += 1;
                    args.extend(["-o".to_string(), asm.clone()]);
                }
                _ => args.push(a.clone()),
            }
        }
        if self.all.iter().any(|a| a.starts_with("-fdeps-format")) {
            // GCC makes these of the name of the object, and notes them in it.
            args.extend([format!("-fdeps-file={}", slashed(&Path::new(&self.out).with_extension("ddi"))), format!("-fdeps-target={}", self.out)]);
        }
        // Both may be in a response file.
        let two = out == 1 && self.args.iter().any(|a| a == "-c");
        let mut c = Command::new(&self.tool);
        c.args(if two { &args } else { &self.args }).args(self.maps()).args(more).stderr(Stdio::piped());
        if std::io::stderr().is_terminal() && !self.all.iter().any(|a| a.starts_with("-fdiagnostics-color") || a.starts_with("-fno-diagnostics-color")) {
            c.arg("-fdiagnostics-color=always");
        }
        let o = c.spawn().ok()?.wait_with_output().ok()?;
        let mut code = o.status.code().unwrap_or(1);
        let mut said = String::from_utf8_lossy(&o.stderr).into_owned();
        if two && code == 0 {
            let o = self.assembler(Path::new(&asm)).output().ok()?;
            code = o.status.code().unwrap_or(1);
            said.push_str(&String::from_utf8_lossy(&o.stderr));
        }
        for (root, name) in self.roots.pairs() {
            said = said.replace(&stand(name), root);
        }
        Some((code, said))
    }

    /// Where the text between the two steps is for a moment.
    fn asm(&self) -> PathBuf {
        self.cwd.join(self.between())
    }

    fn between(&self) -> String {
        format!("{}.aetox.s", self.out)
    }

    fn assembler(&self, asm: &Path) -> Command {
        let mut c = Command::new(&self.tool);
        c.args(self.all.iter().filter(|a| a.starts_with("-m") || *a == "-Wa,-mbig-obj")).arg("-c").arg(asm).arg("-o").arg(&self.out);
        c
    }

    /// The arguments without what names the files of this one compile.
    fn flags(&self) -> Vec<String> {
        let mut args = Vec::new();
        let mut it = self.all.iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "-o" | "-MF" | "-MT" | "-MQ" => drop(it.next()),
                "-c" | "-MD" => {}
                a if a == self.src || a.starts_with("-fdeps-") => {}
                a if a.starts_with("-fmodule-mapper=") => args.push(format!("-fmodule-mapper={}", slashed(&self.cwd.join(&a[16..])))),
                _ => args.push(a.clone()),
            }
        }
        args
    }

    /// Nothing in this source but `assert` uses the name of a file of the project.
    /// `assert` hands it to a function that prints it. Another use may count its
    /// letters, and then the program is another one in another folder, whether the
    /// name can be found in it or not.
    fn only_asserts(&self) -> bool {
        let Ok(o) = Command::new(&self.tool).args(self.flags()).args(["-E", &self.src]).stderr(Stdio::null()).output() else { return false };
        let text = String::from_utf8_lossy(&o.stdout);
        let roots: Vec<String> = self.roots.pairs().iter().flat_map(|(r, _)| [r.to_string(), r.replace('/', "\\\\")]).collect();
        o.status.success() && plain_path(&self.roots) && prints_only(&text, &roots)
    }

    /// Makes the object of another folder's text.
    fn assemble(&self, e: &Entry) -> Option<(Entry, Vec<u8>)> {
        let hidden = zstd::decode_all(&std::fs::read(self.place.parent()?.join(e.text.as_ref()?)).ok()?[..]).ok()?;
        let asm = self.asm();
        std::fs::write(&asm, self.roots.show(&String::from_utf8(hidden).ok()?)).ok()?;
        let done = self.assembler(&asm).stdin(Stdio::null()).output();
        let _ = std::fs::remove_file(&asm);
        let raw = std::fs::read(self.cwd.join(&self.out)).ok().filter(|_| done.is_ok_and(|o| o.status.success()))?;
        // A long string is cut in pieces, and a wide one spelled out.
        let (source, build) = e.bound.as_ref()?.split_once('|')?;
        if (Roots { source: source.into(), build: build.into() }).within(&raw) {
            return None;
        }
        let new = Entry { bound: Some(self.roots.both()), from: self.roots.both(), asserts: Some(true), object: format!("{}.o", hex(format!("{}{}", self.place.display(), hex(&raw)).as_bytes())), ..e.clone() };
        self.lay(&new, raw.clone())?;
        Some((new, raw))
    }

    fn entries(&self) -> Vec<Entry> {
        std::fs::read(&self.place).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn fits(&self, e: &Entry, look: &mut Look) -> bool {
        (e.from == self.roots.both() || (e.bound.is_none() && (!e.names || e.asserts == Some(true)))) && self.same_files(e, look)
    }

    fn same_files(&self, e: &Entry, look: &mut Look) -> bool {
        e.deps.iter().all(|(p, was)| look.stamp(self, &self.roots.show(p)).is_some_and(|is| is == *was))
            && self.near(e.deps.iter().map(|d| self.roots.show(&d.0)), &e.asks, look) == e.near
    }

    /// Lays a kept object where the compiler would have written it.
    fn take(&self, e: &Entry) -> Option<()> {
        let from = self.place.parent()?.join(&e.object);
        self.lay(e, zstd::decode_all(&std::fs::read(&from).ok()?[..]).ok()?)?;
        // Used now: `trim` lets the oldest go.
        for f in [Some(from), Some(self.place.clone()), e.text.as_ref().and_then(|t| Some(self.place.parent()?.join(t)))].into_iter().flatten() {
            let _ = std::fs::File::options().write(true).open(f).and_then(|f| f.set_modified(SystemTime::now()));
        }
        Some(())
    }

    fn lay(&self, e: &Entry, raw: Vec<u8>) -> Option<()> {
        let b = if self.debug && self.moves { settle(raw, &self.roots) } else { raw };
        let deps: Vec<String> = e.deps.iter().map(|d| self.roots.show(&d.0)).collect();
        std::fs::write(self.cwd.join(&self.dep), write_deps(&self.target, &deps)).ok()?;
        let out = self.cwd.join(&self.out);
        let _ = std::fs::remove_file(&out);
        std::fs::write(out, b).ok()?;
        let _ = crate::out::stderr().write_all(self.roots.show(&e.said).as_bytes());
        Some(())
    }

    /// What to remember of a compile. None where it cannot be told what it read.
    fn entry(&self, deps: &[String], start: SystemTime, bound: bool, said: &str, raw: &[u8]) -> Option<Entry> {
        let mut look = Look::default();
        let mut bound = bound;
        let (mut by_list, mut names) = (false, false);
        let real: Vec<String> = [&self.roots.source, &self.roots.build].iter().filter_map(|r| std::fs::canonicalize(r).ok()).map(|p| slashed(&p).trim_start_matches("//?/").to_lowercase()).collect();
        let mut asks = BTreeSet::new();
        let mut list = Vec::new();
        let mut places: HashMap<PathBuf, bool> = HashMap::new();
        for d in deps {
            let at = self.cwd.join(d);
            let dir = at.parent()?.to_path_buf();
            // Written while the compiler ran: it may have read the text before.
            if std::fs::metadata(&at).ok()?.modified().ok()? + TICK >= start {
                return None;
            }
            if look.list(&dir).contains(&fold(&format!("{}.gch", at.file_name()?.to_string_lossy()))) {
                return None; // GCC takes that, and lists nothing of what is in it
            }
            if self.is_mine(d) {
                let b = std::fs::read(&at).ok()?;
                // The clock is in it, or a file that GCC does not list.
                if [&b"__DATE__"[..], b"__TIME__", b"__TIMESTAMP__", b".incbin"].iter().any(|n| holds(&b, n)) {
                    return None;
                }
                asks.extend(asked(&b));
                names |= NAMES.iter().any(|n| holds(&b, n.as_bytes()));
            } else {
                // Theirs, but spelled so that another checkout would look here.
                let ours = |p: &Path| std::fs::canonicalize(p).is_ok_and(|p| real.iter().any(|r| slashed(&p).trim_start_matches("//?/").to_lowercase().starts_with(r.as_str())));
                let as_is = slashed(Path::new(d)).to_lowercase();
                by_list |= *places.entry(dir).or_insert_with_key(|d| ours(d)) || (std::fs::symlink_metadata(&at).ok()?.is_symlink() && ours(&at)) || self.roots.pairs().iter().any(|(r, _)| as_is.starts_with(&r.to_lowercase()));
            }
            list.push((self.roots.hide(d), look.stamp(self, d)?));
        }
        let asks: Vec<String> = asks.into_iter().collect();
        let near = self.near(deps.iter().cloned(), &asks, &mut look);
        bound |= by_list;
        let bound = bound.then(|| self.roots.both());
        let from = self.roots.both();
        let mut id = format!("{}{near}{bound:?}{}", self.place.display(), if names { &from } else { "" });
        id.extend(list.iter().map(|(p, s)| format!("{p} {s}\n")));
        id.push_str(&hex(raw));
        Some(Entry { deps: list, asks, near, bound, said: self.roots.hide(said), object: format!("{}.o", hex(id.as_bytes())), text: (!by_list).then(String::new), from, names, asserts: None })
    }

    fn keep(&self, e: &Entry, all: &[Entry], raw: &[u8], asm: Option<&str>) -> std::io::Result<()> {
        let dir = self.place.parent().ok_or(std::io::ErrorKind::NotFound)?;
        std::fs::create_dir_all(dir)?;
        put(&dir.join(&e.object), &zstd::encode_all(raw, 1)?)?;
        if let (Some(t), Some(a)) = (&e.text, asm) {
            put(&dir.join(t), &zstd::encode_all(a.as_bytes(), 1)?)?;
        }
        self.note(all)?;
        if let Some(home) = dir.parent() {
            trim(home, KEEP);
        }
        Ok(())
    }

    fn note(&self, all: &[Entry]) -> std::io::Result<()> {
        put(&self.place, &serde_json::to_vec(all)?)
    }

    /// A file of the project or its build folder, or one named from there.
    fn is_mine(&self, p: &str) -> bool {
        !Path::new(p).is_absolute() || self.roots.mine(p)
    }

    /// The names under which the files were included that exist in the folders
    /// of the project, as one digest.
    fn near(&self, deps: impl Iterator<Item = String>, asks: &[String], look: &mut Look) -> String {
        let dirs: Vec<String> = self.dirs.iter().map(|d| slashed(Path::new(d))).collect();
        let mut places: BTreeSet<String> = dirs.iter().filter(|d| self.is_mine(d)).cloned().collect();
        let mut names: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut add = |n: &str| {
            if !n.is_empty() && !n.split('/').any(|x| x == "..") {
                names.entry(n.split('/').next().unwrap_or(n).to_string()).or_default().insert(n.to_string());
            }
        };
        asks.iter().for_each(|a| add(a));
        for d in deps {
            let d = slashed(Path::new(&d));
            if self.is_mine(&d) {
                places.insert(d.rsplit_once('/').map_or(".", |x| x.0).to_string());
            }
            for i in &dirs {
                if let Some(n) = d.strip_prefix(i.as_str()).and_then(|n| n.strip_prefix('/')) {
                    add(n);
                }
            }
            // The compiler's own folders are not among the arguments. Of a path in
            // the project only what is the same in every checkout.
            let hidden = self.roots.hide(&d);
            let d = hidden.strip_prefix('\u{1}').unwrap_or(&hidden);
            let cuts: Vec<usize> = d.char_indices().rev().filter(|c| c.1 == '/').take(3).map(|c| c.0 + 1).collect();
            cuts.iter().for_each(|c| add(&d[*c..]));
        }
        let mut found = BTreeSet::new();
        for p in &places {
            let at = self.cwd.join(p);
            let there: Vec<&String> = {
                let list = look.list(&at);
                names.keys().filter(|n| list.contains(&fold(n))).collect()
            };
            for first in there {
                for n in &names[first] {
                    if n == first || at.join(n).is_file() {
                        found.insert(format!("{} {n}\n", self.roots.hide(p)));
                    }
                }
            }
        }
        hex(found.into_iter().collect::<String>().as_bytes())
    }
}

/// Reads each file and folder once.
#[derive(Default)]
struct Look {
    stamps: HashMap<String, Option<String>>,
    lists: HashMap<PathBuf, HashSet<String>>,
}

impl Look {
    /// What a file is now. A project's own by its text; one of the compiler or
    /// of an installed library by its size and time, as make goes by.
    fn stamp(&mut self, job: &Job, p: &str) -> Option<String> {
        if let Some(s) = self.stamps.get(p) {
            return s.clone();
        }
        let at = job.cwd.join(p);
        let s = if job.is_mine(p) {
            std::fs::read(at).ok().map(|b| hex(&b))
        } else {
            std::fs::metadata(at).ok().and_then(|m| Some(format!("{} {}", m.len(), m.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_nanos())))
        };
        self.stamps.insert(p.to_string(), s.clone());
        s
    }

    fn list(&mut self, dir: &Path) -> &HashSet<String> {
        self.lists.entry(dir.to_path_buf()).or_insert_with(|| std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| fold(&e.file_name().to_string_lossy())).collect())
    }
}

/// How a program gets the name of its source.
const NAMES: [&str; 4] = ["__FILE__", "__BASE_FILE__", "__builtin_FILE", "source_location"];

/// In the text behind the preprocessor `__FILE__` is a path. Every one below
/// these folders is what `assert` hands to its function, and nothing asks for a
/// path that the compiler fills in later.
fn prints_only(text: &str, roots: &[String]) -> bool {
    static CALL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"\b(_assert|__assert_fail|__assert)\s*\((\s*"([^"\\]|\\.)*")+\s*,\s*("|__builtin_FILE\s*\(\s*\)\s*,)$"#).unwrap());
    // GCC says in lines between where each part of a macro comes from.
    let code = text.lines().filter(|l| !l.starts_with('#')).collect::<Vec<_>>().join(" ");
    let handed = |end: usize| {
        // An assert with a longer text than this is not looked at.
        let from = (end.saturating_sub(3000)..=end).find(|f| code.is_char_boundary(*f)).unwrap_or(end);
        CALL.is_match(&code[from..end])
    };
    !code.contains("__builtin_source_location")
        && roots.iter().all(|r| code.match_indices(r.as_str()).all(|(i, _)| handed(i)))
        // glibc's assert asks for it this way.
        && code.match_indices("__builtin_FILE").all(|(i, _)| code[i..].find(',').is_some_and(|n| handed(i + n + 1)))
}

/// GCC writes both folders into a string of the assembler as they are.
fn plain_path(r: &Roots) -> bool {
    r.pairs().iter().all(|(p, _)| p.chars().all(|c| (' '..='~').contains(&c) && c != '"' && c != '\\'))
}

fn fold(n: &str) -> String {
    if cfg!(windows) { n.to_lowercase() } else { n.to_string() }
}

fn is_gcc(stem: &str) -> bool {
    // x86_64-w64-mingw32-g++, gcc-14, c++
    let s = stem.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-');
    ["gcc", "g++", "c++", "cc"].iter().any(|n| s == *n || s.ends_with(&format!("-{n}"))) && !s.contains("clang")
}

fn has_modules(text: &[u8]) -> bool {
    String::from_utf8_lossy(text).lines().map(str::trim_start).any(|l| ["import ", "import<", "export ", "module ", "module;"].iter().any(|k| l.starts_with(k)))
}

/// The headers that `__has_include` names.
fn asked(text: &[u8]) -> Vec<String> {
    if !holds(text, b"__has_include") {
        return Vec::new();
    }
    static ASK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"__has_include(?:_next)?\s*\(\s*[<"]([^>"]+)[>"]"#).unwrap());
    ASK.captures_iter(&String::from_utf8_lossy(text)).map(|c| c[1].to_string()).collect()
}

fn maps(root: &str, to: &str) -> Vec<String> {
    let mut v = vec![format!("-fdebug-prefix-map={root}={to}")];
    if cfg!(windows) {
        v.push(format!("-fdebug-prefix-map={}={to}", root.replace('/', "\\")));
    }
    v
}

/// The debug strings of this GCC and its assembler stand in a table of their
/// own, where one can be put in place of another. Asked once for a compiler.
fn knows_dwarf5(home: &Path, tool: &str, id: &str) -> bool {
    let note = home.join(format!("gcc-{id}"));
    if let Ok(s) = std::fs::read_to_string(&note) {
        return s == "5";
    }
    let dir = home.join(format!("ask-{}", std::process::id()));
    let yes = std::fs::create_dir_all(&dir).is_ok()
        && std::fs::write(dir.join("a.c"), "int a;\n").is_ok()
        && Command::new(tool).args(["-g", "-c", "a.c", "-o", "a.o"]).current_dir(&dir).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
        && std::fs::read(dir.join("a.o")).is_ok_and(|b| holds(&b, b".debug_line_str") && (holds(&b, slashed(&dir).as_bytes()) || holds(&b, dir.to_string_lossy().as_bytes())));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = put(&note, if yes { b"5" } else { b"no" });
    yes
}

/// A response file, as GCC reads it.
fn split(s: &str) -> Option<Vec<String>> {
    let (mut v, mut cur, mut any, mut quote) = (Vec::new(), String::new(), false, None);
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match (c, quote) {
            ('\\', _) => {
                cur.push(it.next()?);
                any = true;
            }
            (c, Some(q)) if c == q => quote = None,
            (c, Some(_)) => cur.push(c),
            ('"' | '\'', None) => {
                quote = Some(c);
                any = true;
            }
            (c, None) if c.is_whitespace() => {
                if any {
                    v.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            (c, None) => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        v.push(cur);
    }
    quote.is_none().then_some(v)
}

/// The files of a make rule, as GCC writes it.
fn read_deps(t: &str) -> Option<Vec<String>> {
    // The first `:` with a space behind it: `C:/x` has none.
    let i = t.find(": ").or_else(|| t.find(":\n"))?;
    let (mut v, mut cur) = (Vec::new(), String::new());
    let mut it = t[i + 1..].chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\\' => match it.peek() {
                Some('\n') | Some('\r') => {
                    while it.next_if(|c| *c == '\r' || *c == '\n').is_some() {}
                    if !cur.is_empty() {
                        v.push(std::mem::take(&mut cur));
                    }
                }
                Some(' ') | Some('#') => cur.push(it.next()?),
                _ => cur.push('\\'),
            },
            '$' if it.peek() == Some(&'$') => cur.push(it.next()?),
            c if c.is_whitespace() => {
                if !cur.is_empty() {
                    v.push(std::mem::take(&mut cur));
                }
                if c == '\n' {
                    break; // one rule: with -MP others follow, and that is not taken
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        v.push(cur);
    }
    let mut had = HashSet::new();
    v.retain(|x| had.insert(x.clone()));
    (!v.is_empty()).then_some(v)
}

fn write_deps(target: &str, deps: &[String]) -> String {
    let esc = |s: &str| s.replace('$', "$$").replace('#', "\\#").replace(' ', "\\ ");
    let mut s = format!("{}:", target.replace(' ', "\\ "));
    for d in deps {
        s.push_str(&format!(" \\\n {}", esc(d)));
    }
    s.push('\n');
    s
}

/// Writes a whole file or none: others read these at the same time.
fn put(to: &Path, b: &[u8]) -> std::io::Result<()> {
    let new = to.with_extension(format!("new{}", std::process::id()));
    std::fs::write(&new, b)?;
    std::fs::rename(&new, to).inspect_err(|_| {
        let _ = std::fs::remove_file(&new);
    })
}

fn hex(b: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, b).as_ref()[..16].iter().map(|b| format!("{b:02x}")).collect()
}

/// Lets the oldest go, once an hour at most: a build runs this for every file.
fn trim(home: &Path, most: u64) {
    let note = home.join("trimmed");
    if std::fs::metadata(&note).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e < Duration::from_secs(3600))) {
        return;
    }
    let _ = std::fs::write(&note, "");
    let mut all: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    for d in std::fs::read_dir(home).into_iter().flatten().flatten().filter(|d| d.file_name().len() == 2) {
        for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
            if let Ok(m) = f.metadata() {
                all.push((m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len(), f.path()));
            }
        }
    }
    let mut sum: u64 = all.iter().map(|x| x.1).sum();
    all.sort();
    for (_, size, p) in all {
        if sum <= most {
            break;
        }
        sum -= size;
        let _ = std::fs::remove_file(p);
    }
}

// ---- the head of a source ----

/// The `#include` lines at the beginning of a source, precompiled.
struct Head {
    dir: PathBuf,
    text: String,
}

/// What the background needs to know.
#[derive(Serialize, Deserialize)]
struct Order {
    tool: String,
    args: Vec<String>,
    maps: Vec<String>,
    src: String,
    cwd: String,
    src_is: String,
    roots: Roots,
    object: PathBuf,
    entry: Entry,
}

impl Head {
    fn of(job: &Job) -> Option<Head> {
        // GCC takes no precompiled header where modules are on, and a relative name
        // would be looked up from another folder.
        if job.all.iter().any(|a| a.starts_with("-fmodule")) || !job.moves || !Path::new(&job.src).is_absolute() || job.dirs.iter().any(|d| !Path::new(d).is_absolute()) {
            return None;
        }
        let text = head_of(&String::from_utf8_lossy(&job.text), Path::new(&job.src).parent()?)?;
        let id = hex(format!("{}{}{text}", job.how, job.roots.both()).as_bytes());
        Some(Head { dir: home()?.join("heads").join(id), text })
    }

    /// Made, proven, and none of its files has changed.
    fn ready(&self, job: &Job, look: &mut Look) -> Option<Entry> {
        let e: Entry = serde_json::from_slice(&std::fs::read(self.dir.join("ok")).ok()?).ok()?;
        if !job.fits(&e, look) {
            let _ = std::fs::remove_file(self.dir.join("ok"));
            return None;
        }
        let _ = std::fs::File::options().write(true).open(self.dir.join("ok")).and_then(|f| f.set_modified(SystemTime::now()));
        Some(e)
    }

    /// A source that comes a second time with another text and the same
    /// headers is being worked on: the next time its head will be there.
    fn seen(&self, job: &Job, e: &Entry, took: Duration) {
        let mut others = String::new();
        others.extend(e.deps.iter().filter(|d| job.roots.show(&d.0) != job.src).map(|(p, s)| format!("{p} {s}\n")));
        let (is, others) = (hex(&job.text), hex(others.as_bytes()));
        let note = self.dir.join("seen");
        let was = std::fs::read_to_string(&note).unwrap_or_default();
        if took < SLOW || std::fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        let _ = std::fs::write(&note, format!("{is} {others}"));
        if !was.split_once(' ').is_some_and(|(a, b)| a != is && b == others) {
            return;
        }
        let Some(object) = job.place.parent().map(|p| p.join(&e.object)) else { return };
        let order = Order { tool: job.tool.clone(), args: job.flags(), maps: job.maps(), src: job.src.clone(), cwd: slashed(&job.cwd), src_is: is, roots: job.roots.clone(), object, entry: e.clone() };
        let ready = std::fs::write(self.dir.join("pre.h"), &self.text).and_then(|_| std::fs::write(self.dir.join("order"), serde_json::to_vec(&order)?));
        if ready.is_ok() {
            leave(&[HEAD_VERB, &self.dir.to_string_lossy()], &self.dir);
        }
    }
}

/// The leading `#include` lines of a source, with nothing between them but
/// comments. A name that is found beside the source gets its whole path.
fn head_of(text: &str, dir: &Path) -> Option<String> {
    static LINE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"^\s*#\s*include\s*(<[^>]+>|"[^"]+")\s*(//.*|/\*[^*]*\*/\s*)?$"#).unwrap());
    let mut out = String::new();
    let mut comment = false;
    for l in text.trim_start_matches('\u{feff}').lines() {
        let t = l.trim();
        if comment {
            match t.find("*/") {
                Some(i) if t[i + 2..].trim().is_empty() => comment = false,
                Some(_) => break,
                None => {}
            }
            continue;
        }
        if t.is_empty() || (t.starts_with("//") && !t.ends_with('\\')) {
            continue;
        }
        if t.starts_with("/*") {
            match t.find("*/") {
                None => comment = true,
                Some(i) if t[i + 2..].trim().is_empty() => {}
                Some(_) => break,
            }
            continue;
        }
        let Some(c) = LINE.captures(l) else { break };
        let name = &c[1];
        let beside = name.strip_prefix('"').map(|n| dir.join(n.trim_end_matches('"'))).filter(|p| p.is_file());
        match beside {
            Some(p) => out.push_str(&format!("#include \"{}\"\n", slashed(&p))),
            None => out.push_str(&format!("#include {name}\n")),
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The body of the background process: precompiles, and proves that the source
/// comes out the same.
pub fn cmd_head(args: &[String]) -> i32 {
    let Some(dir) = args.first().map(PathBuf::from) else { return 2 };
    let Some(heads) = dir.parent().map(Path::to_path_buf) else { return 2 };
    // One at a time: it takes a core and half a gigabyte.
    let lock = heads.join("lock");
    if std::fs::metadata(&lock).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e > Duration::from_secs(300))) {
        let _ = std::fs::remove_file(&lock);
    }
    if std::fs::File::options().write(true).create_new(true).open(&lock).is_err() {
        return 0;
    }
    let done = head(&dir).is_some();
    if !done {
        let _ = std::fs::remove_file(dir.join("pre.h.gch"));
    }
    for f in ["order", "a.o", "a.d", "a.names", "pre.d"] {
        let _ = std::fs::remove_file(dir.join(f));
    }
    let mut all: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(&heads).into_iter().flatten().flatten().map(|e| e.path()).filter_map(|p| Some((std::fs::metadata(p.join("ok")).or_else(|_| std::fs::metadata(p.join("pre.h.gch"))).ok()?.modified().ok()?, p))).collect();
    all.sort();
    for (_, p) in all.iter().rev().skip(HEADS) {
        let _ = std::fs::remove_dir_all(p);
    }
    // Notes of sources that nobody has worked on for a month.
    for e in std::fs::read_dir(&heads).into_iter().flatten().flatten() {
        if std::fs::metadata(e.path().join("seen")).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e > Duration::from_secs(30 * 86400))) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    let _ = std::fs::remove_file(&lock);
    i32::from(!done)
}

fn head(dir: &Path) -> Option<()> {
    let _ = std::fs::remove_file(dir.join("ok"));
    let o: Order = serde_json::from_slice(&std::fs::read(dir.join("order")).ok()?).ok()?;
    // Not in the build folder: Windows would not let anyone delete it meanwhile.
    // So this folder stands for that one.
    let here = slashed(dir);
    let mut maps_ = o.maps.clone();
    if !maps_.is_empty() {
        let to = o.roots.pairs().iter().find_map(|(r, n)| o.cwd.strip_prefix(r).map(|rest| format!("{}{}", stand(*n), if cfg!(windows) { rest.replace('/', "\\") } else { rest.into() })))?;
        maps_.extend(maps(&here, &to));
    }
    let gcc = |more: &[&str]| {
        let r = Command::new(&o.tool).args(&o.args).args(&maps_).args(more).current_dir(dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).output().ok()?;
        r.status.success().then(|| String::from_utf8_lossy(&r.stderr).into_owned())
    };
    // A header that defines something else each time it is read may do so without
    // a trace in this version of the source, and the next one uses it.
    let names = |more: &[&str], to: &str| {
        gcc(&[more, &["-dM", "-E", &o.src, "-o", to]].concat())?;
        std::fs::read(dir.join(to)).ok()
    };
    let cpp = Path::new(&o.tool).file_stem()?.to_string_lossy().contains("++") || Path::new(&o.src).extension()? != "c";
    let pre = format!("{here}/pre.h");
    gcc(&["-MD", "-MF", "pre.d", "-x", if cpp { "c++-header" } else { "c-header" }, &pre, "-o", "pre.h.gch"])?;
    if names(&[], "a.names")? != names(&["-include", &pre], "a.names")? {
        return None;
    }
    let said = gcc(&["-include", &pre, "-MD", "-MF", "a.d", "-c", &o.src, "-o", "a.o"])?;
    let raw = zstd::decode_all(&std::fs::read(&o.object).ok()?[..]).ok()?;
    let mut said = said;
    for (root, name) in o.roots.pairs() {
        said = said.replace(&stand(name), root);
    }
    if std::fs::read(dir.join("a.o")).ok()? != raw || o.roots.hide(&said) != o.entry.said || hex(&std::fs::read(&o.src).ok()?) != o.src_is {
        return None;
    }
    // The files of the head are among those of the source, with their stamps from
    // the compile it is compared with; a change since then shows at the next use.
    let mut deps: HashSet<String> = read_deps(&std::fs::read_to_string(dir.join("pre.d")).ok()?)?.into_iter().collect();
    deps.remove(&pre);
    let mut e = o.entry;
    let src = o.roots.hide(&o.src);
    let rest = read_deps(&std::fs::read_to_string(dir.join("a.d")).ok()?)?;
    let all: HashSet<&String> = deps.iter().chain(&rest).collect();
    if !e.deps.iter().all(|d| all.contains(&o.roots.show(&d.0))) {
        return None;
    }
    e.deps.retain(|d| d.0 != src && deps.contains(&o.roots.show(&d.0)));
    if e.deps.len() != deps.len() {
        return None;
    }
    // `near` was made with the source's own files too: made again with these.
    let job = Job::bare(&o.roots, &o.args, &o.cwd)?;
    e.near = job.near(deps.iter().cloned(), &e.asks, &mut Look::default());
    put(&dir.join("ok"), &serde_json::to_vec(&e).ok()?).ok()
}

impl Job {
    /// Enough of one to look at folders with.
    fn bare(roots: &Roots, args: &[String], cwd: &str) -> Option<Job> {
        let mut dirs = Vec::new();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            if PAIRS.contains(&a.as_str()) {
                let v = it.next()?;
                if a.starts_with("-i") || a == "-I" {
                    dirs.push(v.clone());
                }
            } else if let Some(d) = a.strip_prefix("-I") {
                dirs.push(d.to_string());
            }
        }
        let none = String::new;
        Some(Job { tool: none(), args: vec![], all: vec![], src: none(), out: none(), dep: none(), target: none(), dirs, debug: true, roots: roots.clone(), cwd: cwd.into(), place: PathBuf::new(), how: none(), text: vec![], moves: true })
    }
}

/// Starts this binary on its own. Who started the build waits until nobody holds
/// the pipes it gave, so the new process must have none of them.
#[cfg(windows)]
fn leave(args: &[&str], cwd: &Path) {
    let Ok(me) = std::env::current_exe() else { return };
    let line: Vec<String> = std::iter::once(me.to_string_lossy().into_owned()).chain(args.iter().map(|a| a.to_string())).collect();
    super::sandbox_win::start_alone(&line, &cwd.to_string_lossy());
}

/// The same: here only the three that every program gets are passed on.
#[cfg(not(windows))]
fn leave(args: &[&str], cwd: &Path) {
    let Ok(me) = std::env::current_exe() else { return };
    let mut c = Command::new(me);
    c.args(args).current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    let _ = c.spawn();
}

// ---- the link ----

/// What to add for LLD to link this. None where another linker does: an
/// optimised build is what people ship, and who names a linker chose it.
fn lld(tool: &str, rest: &[String]) -> Option<Vec<String>> {
    let program = rest.iter().any(|a| a == "-o") && rest.iter().any(|a| a.ends_with(".o") || a.ends_with(".obj") || a.starts_with('@'));
    let other = |a: &String| ["-c", "-E", "-S", "-shared", "-r", "-s", "-static-pie"].contains(&a.as_str()) || ["-fuse-ld", "-flto", "-B", "-Wl,-T", "-T", "-Wl,--version-script", "-Wl,-plugin", "-specs", "-fsanitize", "--coverage", "-fprofile"].iter().any(|n| a.starts_with(n)) || (a.starts_with("-O") && a != "-O0" && a != "-Og");
    let who = std::fs::canonicalize(super::replay::look_path(tool)?).ok()?;
    if !program || rest.iter().any(other) || !is_gcc(&who.file_stem()?.to_string_lossy()) {
        return None;
    }
    let exe = if cfg!(windows) { "ld.lld.exe" } else { "ld.lld" };
    if super::replay::look_path("ld.lld").is_some() || who.parent()?.join(exe).is_file() {
        return Some(vec!["-fuse-ld=lld".into()]);
    }
    // The one that comes with their Rust.
    let rustup = std::env::var_os("RUSTUP_HOME").map(PathBuf::from).or_else(|| std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(|h| PathBuf::from(h).join(".rustup")))?;
    let mut found: Vec<PathBuf> = std::fs::read_dir(rustup.join("toolchains")).ok()?.flatten().flat_map(|t| std::fs::read_dir(t.path().join("lib").join("rustlib")).into_iter().flatten().flatten()).map(|h| h.path().join("bin").join("gcc-ld")).filter(|d| d.join(exe).is_file()).collect();
    found.sort();
    Some(vec![format!("-B{}", slashed(found.last()?)), "-fuse-ld=lld".into()])
}

/// Links with LLD; again as the person has it where that failed, and then only
/// their linker is heard.
fn linked(tool: &str, rest: &[String], with: &[String]) -> (&'static str, i32) {
    match Command::new(tool).args(rest).args(with).stdin(Stdio::null()).output() {
        Ok(o) if o.status.success() => {
            let _ = crate::out::stdout().write_all(&o.stdout);
            let _ = crate::out::stderr().write_all(&o.stderr);
            ("lld", 0)
        }
        _ => ("linked", plain(tool, rest)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roots(s: &str, b: &str) -> Roots {
        Roots { source: s.into(), build: b.into() }
    }

    #[test]
    fn a_folder_is_hidden_and_shown_as_another() {
        let (one, two) = (roots("/w/one", "/w/one/build"), roots("/v/second", "/tmp/b"));
        let s = "-I/w/one/include /w/one/build/gen.h /w/one2/x.h /w/one";
        assert_eq!(two.show(&one.hide(s)), "-I/v/second/include /tmp/b/gen.h /w/one2/x.h /v/second");
        assert!(one.mine("/w/one/a.c") && !one.mine("/w/one2/a.c"));
    }

    #[test]
    fn an_object_gets_the_folder_and_keeps_its_length() {
        let b = format!("x\0{}/src/a.c\0{}\0tail", stand('S'), stand('B')).into_bytes();
        let r = settle(b.clone(), &roots("/w/one", "/w/one/build"));
        assert_eq!(r.len(), b.len());
        assert!(holds(&r, b"x\0/w/one/src/a.c\0") && holds(&r, b"\0/w/one/build\0") && r.ends_with(b"\0tail") && !holds(&r, b"AETOX"));
        assert_eq!(next(&r, b"tail"), next(&b, b"tail"));
    }

    #[test]
    fn a_rule_is_read_as_it_is_written() {
        let d = vec!["C:/a b/x.h".to_string(), "/u/$y#.h".into(), "z.h".into()];
        assert_eq!(read_deps(&write_deps("CMakeFiles/a.obj", &d)).unwrap(), d);
        assert_eq!(read_deps("a.o: a.c \\\r\n b.h\r\n").unwrap(), ["a.c", "b.h"]);
    }

    #[test]
    fn the_head_ends_where_the_code_begins() {
        let h = |s: &str| head_of(s, Path::new("/nowhere"));
        assert_eq!(h("// a\n/* b\n c */\n#include <a.h> // why\n\n# include \"b.h\"\n#define X\n#include <c.h>\n").unwrap(), "#include <a.h>\n#include \"b.h\"\n");
        assert_eq!(h("#define X 1\n#include <a.h>\n"), None);
        assert_eq!(h("#include NAME\n"), None);
    }

    #[test]
    fn the_oldest_objects_go_and_nothing_else() {
        let home = std::env::temp_dir().join(format!("aetox-cc-trim-{}", std::process::id()));
        for (i, f) in ["ab/old.o", "ab/mid.o", "cd/new.o", "heads/x.gch", "gcc-1"].iter().enumerate() {
            let f = home.join(f);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, [0; 100]).unwrap();
            let t = SystemTime::now() - Duration::from_secs(1000 - i as u64 * 100);
            std::fs::File::options().write(true).open(&f).unwrap().set_modified(t).unwrap();
        }
        let left = || ["ab/old.o", "ab/mid.o", "cd/new.o", "heads/x.gch", "gcc-1"].map(|f| home.join(f).exists());
        trim(&home, 200);
        assert_eq!(left(), [false, true, true, true, true]);
        trim(&home, 0); // not again within the hour
        assert_eq!(left(), [false, true, true, true, true]);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn only_an_assert_may_print_the_path() {
        let ok = |s: &str| prints_only(s, &["/w/one".into()]);
        assert!(ok("# 1 \"/w/one/a.c\"\nint x;\n (void)((!!(x > 0)) || (_assert(\"x > \\\"0\\\"\",\"/w/one/a.c\",3),0));"));
        // As GCC 16 writes it with the headers of MinGW.
        assert!(ok("int c(int x) { \n# 2 \"/w/one/a.c\" 3\n (void)((!!(\n# 2 \"/w/one/a.c\"\n x > 0\n# 2 \"/w/one/a.c\" 3\n )) || (_assert(\n# 2 \"/w/one/a.c\"\n \"x > 0\"\n# 2 \"/w/one/a.c\" 3\n ,\"/w/one/a.c\",2),0))\n# 2 \"/w/one/a.c\"\n ; return x; }"));
        assert!(!ok("int n = sizeof(\n# 2 \"/w/one/a.c\"\n \"/w/one/a.c\"\n );"));
        assert!(ok("(static_cast<bool>(a) ? void(0) : __assert_fail (\"a\", \"/w/one/a.c\", 3, __extension__ __PRETTY_FUNCTION__))"));
        assert!(!ok("int n = sizeof(\"/w/one/a.c\");"));
        assert!(!ok("_assert(\"x\",\"/w/one/a.c\",3); log(\"/w/one/a.c\");"));
        assert!(!ok("_assert(\"x\", tail(\"/w/one/a.c\"), 3);"));
        assert!(!ok("const char *f = __builtin_FILE();"));
        assert!(ok("(static_cast <bool> (x) ? void (0) : __assert_fail (\n# 2 \"/w/one/a.c\"\n \"x\"\n# 2 \"/w/one/a.c\" 3 4\n , __builtin_FILE (), __builtin_LINE (), __extension__ __PRETTY_FUNCTION__))"));
        assert!(!ok("__assert_fail (\"x\", len(__builtin_FILE ()), 2); g(__builtin_FILE (), 3);"));
    }

    #[test]
    fn only_gcc_is_gcc() {
        assert!(["g++", "gcc-14", "x86_64-w64-mingw32-g++", "c++", "x86_64-linux-gnu-g++-13"].iter().all(|n| is_gcc(n)));
        assert!(!["clang++", "clang", "cl", "ccache", "x86_64-w64-mingw32-clang++", "nvcc", "tcc"].iter().any(|n| is_gcc(n)));
    }

    #[test]
    fn a_response_file_is_split() {
        assert_eq!(split("-IC:/a -D\"X=1 2\"\n-I\"C:/b c\"").unwrap(), ["-IC:/a", "-DX=1 2", "-IC:/b c"]);
    }
}
