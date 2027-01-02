//! `aetox-rt go`: the Go lane (ADR 0006). The person's own `go` does the work,
//! with the same build cache; what changes is what the work costs.
//!
//! - The compiler, linker and vet run on half the logical cores and collect
//!   garbage less often. They finish as soon and use about a third less CPU:
//!   two threads of one core mostly wait for each other. The setting goes to
//!   these tools alone, never to the test or the program, whose own GOMAXPROCS
//!   and GOGC are part of what they do.
//! - `go test -count=N` of one package keeps its test binary. `go` links it
//!   again for every call, also when only `-run` changed. A small package gets
//!   one when it is run again with nothing edited, not for a single run.
//! - `go test -run X` of a big package compiles only the test files X needs,
//!   while `go vet` checks the types of all of them. What either finds wrong is
//!   said by an ordinary `go test`, so nothing is hidden and nothing is new.
//! - `go run` starts the program it built last time when nothing changed.
//!
//! Everything this file does not know is handed to `go` as it was written.

use super::{clean, failf, go_quote, join, path_string};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The hidden verb `go` calls instead of its own tool (`-toolexec`).
pub const TOOL_VERB: &str = "go-tool";

/// The garbage of a compiler that lives for seconds is cheaper to keep; the
/// limit takes over where that would cost real memory.
const GOGC: &str = "800";
const GOMEMLIMIT: &str = "1500MiB";

pub fn cmd_go(args: &[String]) -> i32 {
    let mut cores = std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2));
    let (allow, own, args) = match super::confine::Allow::take(args, "cores") {
        Ok(a) => a,
        Err(e) => {
            failf(format!("go: {}", e));
            return 2;
        }
    };
    if let Some(v) = own.last().map(|a| a.strip_prefix("--cores=").unwrap_or("")) {
        match v.parse() {
            Ok(n) if n > 0 => cores = n,
            _ => {
                failf(format!("go: --cores wants a number above zero, not {}", go_quote(v)));
                return 2;
            }
        }
    }
    let Some(go) = super::replay::look_path("go") else {
        failf("go: no go on PATH");
        return 2;
    };
    if allow.on {
        return super::confine::go::cmd(&go, &allow, args);
    }
    let lane = Lane { go, cores };
    let rest = args.get(1..).unwrap_or_default();
    match args.first().map(String::as_str) {
        // -toolexec starts this program once for every tool: in a small module that
        // is more than all it saves, 0.15 s of 0.44 for `go test ./...`.
        Some("test") => lane.test(rest).unwrap_or_else(|| {
            let root = std::env::current_dir().ok().and_then(|d| d.ancestors().find(|a| a.join("go.mod").is_file()).map(Path::to_path_buf));
            let small = root.is_some_and(|r| !r.join("go.work").is_file() && small_module(&r));
            lane.pass(args, if small { Reach::None } else { Reach::Tools })
        }),
        Some("run") => lane.run(rest).unwrap_or_else(|| lane.pass(args, Reach::Tools)),
        // These start nothing but the tools, so the environment is enough.
        Some("build" | "vet" | "install" | "list") => lane.pass(args, Reach::All),
        _ => lane.pass(args, Reach::None),
    }
}

/// The name `go` sees this program under. It puts a command line that is too
/// long for the system into a file only for the tools it knows by name, and what
/// it starts with `-toolexec` is not the tool but this.
const TOOL_NAME: &str = "compile";
/// Another version's program of that name goes when it was not used for so long.
const TOOL_KEEP: Duration = Duration::from_secs(7 * 24 * 3600);

/// `go-tool CORES TOOL ARGS`: the tool, with the setting of the lane.
pub fn cmd_go_tool(args: &[String]) -> i32 {
    let [cores, tool, rest @ ..] = args else {
        failf("go-tool: want CORES TOOL [ARGS]");
        return 2;
    };
    status(&mut tool_command(cores, tool, rest), tool)
}

fn tool_command(cores: &str, tool: &str, rest: &[String]) -> Command {
    let mut c = Command::new(tool);
    c.args(rest);
    let name = Path::new(tool).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if matches!(name.as_str(), "compile" | "link" | "vet" | "asm" | "cgo") {
        tune(&mut c, cores);
    }
    c
}

/// The same line, that `go` put into a file because it is long. None where this
/// is not one: then the arguments are for somebody else.
pub fn long_go_tool(argv: &[String]) -> Option<i32> {
    let [me, file] = argv else { return None };
    if Path::new(me).file_stem()? != TOOL_NAME {
        return None;
    }
    let text = std::fs::read_to_string(file.strip_prefix('@')?).ok()?;
    let mut left = text.as_str();
    if next_arg(&mut left)? != TOOL_VERB {
        return None;
    }
    let (cores, tool) = (next_arg(&mut left)?, next_arg(&mut left)?);
    let own = left;
    let rest: Vec<String> = std::iter::from_fn(|| next_arg(&mut left)).collect();
    // As it is where the system takes it, for a tool that reads no such file.
    if let Ok(s) = tool_command(&cores, &tool, &rest).status() {
        return Some(s.code().unwrap_or(1));
    }
    // What `go` wrote, less our own words: each version of it has its own way to
    // write an argument, and the tool that comes with it reads that.
    let short = super::create_temp(&std::env::temp_dir(), "aetox-rt-go-*.args").and_then(|(p, mut f)| {
        std::io::Write::write_all(&mut f, own.as_bytes()).map_err(|e| e.to_string())?;
        Ok(p)
    });
    let short = match short {
        Ok(p) => p,
        Err(e) => {
            failf(format!("go: cannot write the arguments of {}: {}", tool, e));
            return Some(2);
        }
    };
    let code = status(&mut tool_command(&cores, &tool, &[format!("@{}", short.display())]), &tool);
    let _ = std::fs::remove_file(short);
    Some(code)
}

/// The next argument of such a file. One a line, `\\` for a backslash and `\n` for
/// a new line; from go1.27 one with a space or the like in it is in quotes, where
/// a new line is itself.
fn next_arg(left: &mut &str) -> Option<String> {
    let quoted = left.starts_with('"');
    let mut chars = left.char_indices().skip(usize::from(quoted));
    let (mut arg, mut open) = (String::new(), quoted);
    let mut end = left.len();
    if left.is_empty() {
        return None;
    }
    while let Some((i, c)) = chars.next() {
        match c {
            '"' if open => open = false,
            '\n' if !open => {
                end = i + 1;
                break;
            }
            '\\' => match chars.next()?.1 {
                'n' if !quoted => arg.push('\n'),
                c => arg.push(c),
            },
            c => arg.push(c),
        }
    }
    *left = &left[end..];
    Some(arg)
}

/// This program under the name TOOL_NAME: a link to it, or a copy where there can
/// be none. None where neither can be made.
fn tool_name() -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    let m = std::fs::metadata(&me).ok()?;
    let d = ring::digest::digest(&ring::digest::SHA256, format!("{}|{}|{:?}", me.display(), m.len(), m.modified().ok()).as_bytes());
    let id: String = d.as_ref()[..8].iter().map(|b| format!("{:02x}", b)).collect();
    let all = PathBuf::from(join(&[&super::scripts::user_cache_dir().ok()?, "aetox-rt", "go-tool"]));
    let dir = all.join(id);
    let exe = dir.join(format!("{}{}", TOOL_NAME, std::env::consts::EXE_SUFFIX));
    if !std::fs::metadata(&exe).is_ok_and(|x| x.len() == m.len()) {
        std::fs::create_dir_all(&dir).ok()?;
        // Whole or not at all: another call may be starting it.
        let new = dir.join(format!("{}.new", std::process::id()));
        let _ = std::fs::remove_file(&new);
        let made = link(&me, &new).or_else(|_| std::fs::copy(&me, &new).map(|_| ())).and_then(|()| std::fs::rename(&new, &exe));
        let _ = std::fs::remove_file(&new);
        // Of two calls that make it at once one may fail, and then it is there.
        if made.is_err() && !exe.is_file() {
            return None;
        }
        for e in std::fs::read_dir(&all).into_iter().flatten().flatten() {
            let used = std::fs::metadata(e.path().join("used")).and_then(|m| m.modified());
            if e.path() != dir && used.is_ok_and(|t| t.elapsed().is_ok_and(|t| t > TOOL_KEEP)) {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    let _ = std::fs::write(dir.join("used"), "");
    Some(exe)
}

#[cfg(unix)]
fn link(from: &Path, to: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(from, to)
}

#[cfg(not(unix))]
fn link(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::hard_link(from, to)
}

const SLICER: &str = include_str!("../go/slice.go");
/// Debug data is for a debugger; traces do not need it, and linking is quicker
/// without. Not on Windows: Defender takes a second to look at a new program
/// that has none, and 0.2 s at the same one with it.
const LEAN: &[&str] = if cfg!(windows) { &[] } else { &["-ldflags=-w"] };
/// Source below this is compiled as fast as it is cut.
const BIG: u64 = 1 << 20;

/// What the person set themself stays.
fn tune(c: &mut Command, cores: &str) {
    for (k, v) in [("GOGC", GOGC), ("GOMEMLIMIT", GOMEMLIMIT), ("GOMAXPROCS", cores)] {
        if std::env::var_os(k).is_none() {
            c.env(k, v);
        }
    }
}

fn status(c: &mut Command, what: &str) -> i32 {
    match c.status() {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            failf(format!("go: cannot start {}: {}", what, e));
            2
        }
    }
}

enum Reach {
    /// The setting is in the environment of `go` and all it starts.
    All,
    /// Only the tools get it, because `go` also starts a program or a test.
    Tools,
    None,
}

struct Lane {
    go: PathBuf,
    cores: usize,
}

/// A `go test` or `go run` line, taken apart. None where a flag is not known.
#[derive(Default, Debug, PartialEq)]
struct Line {
    build: Vec<String>,
    test: Vec<String>,
    verbose: bool,
    counted: bool,
    timeout: Option<String>,
    rest: Vec<String>,
}

/// Flags of the build that take a value, and those that do not.
const BUILD_VALUE: [&str; 9] = ["tags", "vet", "overlay", "gcflags", "ldflags", "asmflags", "mod", "modfile", "p"];
const BUILD_BOOL: [&str; 4] = ["race", "trimpath", "msan", "asan"];
const TEST_VALUE: [&str; 8] = ["run", "skip", "count", "timeout", "parallel", "cpu", "shuffle", "benchtime"];
const TEST_BOOL: [&str; 4] = ["v", "short", "failfast", "benchmem"];

fn take_apart(args: &[String], test: bool) -> Option<Line> {
    let mut l = Line::default();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        i += 1;
        if !a.starts_with('-') || a == "-" {
            l.rest.push(a.clone());
            if test {
                continue;
            }
            // `go run`: what follows the program belongs to it.
            l.rest.extend_from_slice(&args[i..]);
            break;
        }
        let bare = a.strip_prefix("--").or_else(|| a.strip_prefix('-')).unwrap_or(a);
        let (name, inline) = match bare.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (bare, None),
        };
        let name = if test { name.strip_prefix("test.").unwrap_or(name) } else { name };
        let is = |list: &[&str]| list.contains(&name);
        let takes = is(&BUILD_VALUE) || (test && is(&TEST_VALUE));
        let flag = is(&BUILD_BOOL) || (test && is(&TEST_BOOL));
        if !takes && !flag {
            return None;
        }
        let value = match inline {
            Some(v) => v,
            None if flag => "true".into(),
            None => {
                i += 1;
                args.get(i - 1)?.clone()
            }
        };
        if is(&BUILD_VALUE) || is(&BUILD_BOOL) {
            l.build.push(format!("-{}={}", name, value));
            continue;
        }
        match name {
            "v" => l.verbose = value != "false",
            "count" => l.counted = true,
            "timeout" => {
                l.timeout = Some(value);
                continue;
            }
            _ => {}
        }
        l.test.push(format!("-test.{}={}", name, value));
    }
    Some(l)
}

/// Bytes of Go in a folder, and of each test file.
fn source_size(dir: &Path) -> (u64, std::collections::HashMap<String, u64>) {
    let (mut all, mut tests) = (0, std::collections::HashMap::new());
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(n) = name.ends_with(".go").then(|| e.metadata().map_or(0, |m| m.len())) else { continue };
        all += n;
        if name.ends_with("_test.go") {
            tests.insert(name, n);
        }
    }
    (all, tests)
}

/// Whether all the Go of a module is less than one big package. A tree that takes
/// long to look through is not small.
fn small_module(root: &Path) -> bool {
    let (mut left, mut seen, mut bytes) = (vec![root.to_path_buf()], 0, 0);
    while let Some(dir) = left.pop() {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            seen += 1;
            if seen > 4000 {
                return false;
            }
            let (name, Ok(kind)) = (e.file_name().to_string_lossy().into_owned(), e.file_type()) else { continue };
            // Folders go does not look into, and those of other tools.
            if kind.is_dir() && !name.starts_with(['.', '_']) && !matches!(name.as_str(), "node_modules" | "testdata" | "vendor") {
                left.push(e.path());
            } else if kind.is_file() && name.ends_with(".go") {
                bytes += e.metadata().map_or(0, |m| m.len());
                if bytes >= BIG {
                    return false;
                }
            }
        }
    }
    true
}

/// Name, size and time of each file of a package folder.
fn stamp(dir: &Path) -> String {
    let mut all: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.file_name(), e.metadata().ok().filter(|m| m.is_file())?)))
        .map(|(n, m)| format!("{:?} {} {:?}", n, m.len(), m.modified().ok()))
        .collect();
    all.sort();
    let d = ring::digest::digest(&ring::digest::SHA256, all.join("\n").as_bytes());
    d.as_ref()[..8].iter().map(|b| format!("{:02x}", b)).collect()
}

/// From the note of the last call and the stamp of now: whether to keep the
/// binary, and the next note. A call with nothing edited since the last is one
/// that a kept binary serves; the edit after such a call keeps it too.
fn again(last: &str, stamp: &str) -> (bool, String) {
    let (was, used) = last.split_once(' ').unwrap_or((last, ""));
    let same = was == stamp;
    (same || used == "used", if same { format!("{} used", stamp) } else { stamp.to_string() })
}

/// The import path of a package folder: the module of the nearest go.mod and
/// the way down from it. None inside a workspace's or a module's odd corners.
fn import_path(dir: &Path) -> Option<String> {
    let root = dir.ancestors().find(|d| d.join("go.mod").is_file())?;
    let text = std::fs::read_to_string(root.join("go.mod")).ok()?;
    let module = text.lines().find_map(|l| l.trim().strip_prefix("module "))?.split("//").next()?.trim().trim_matches('"').to_string();
    let below = path_string(dir.strip_prefix(root).ok()?).replace('\\', "/");
    Some(if below.is_empty() { module } else { format!("{}/{}", module, below) })
}

impl Lane {
    fn toolexec(&self) -> Option<String> {
        let me = path_string(&tool_name()?);
        // go splits the value at spaces and knows quotes, but no escapes.
        if me.contains('\'') {
            return None;
        }
        Some(format!("-toolexec='{}' {} {}", me, TOOL_VERB, self.cores))
    }

    fn pass(&self, args: &[String], reach: Reach) -> i32 {
        let mut c = Command::new(&self.go);
        let own = args.iter().any(|a| a.trim_start_matches('-').starts_with("toolexec"))
            || std::env::var("GOFLAGS").is_ok_and(|f| f.contains("toolexec"));
        let with = if matches!(reach, Reach::Tools) && !own { self.toolexec() } else { None };
        match with {
            Some(t) => c.arg(&args[0]).arg(t).args(&args[1..]),
            None => c.args(args),
        };
        if matches!(reach, Reach::All) {
            tune(&mut c, &self.cores.to_string());
        }
        status(&mut c, "go")
    }

    /// Where the binary of `key` is kept, and a lock on it. A second call for
    /// the same one at the same time goes the ordinary way.
    fn kept(&self, key: &str, name: &str) -> Option<(PathBuf, std::fs::File)> {
        let dir = self.kept_dir(key)?;
        let lock = std::fs::File::create(dir.join("lock")).ok()?;
        lock.try_lock().ok()?;
        Some((dir.join(format!("{}{}", name, std::env::consts::EXE_SUFFIX)), lock))
    }

    fn kept_dir(&self, key: &str) -> Option<PathBuf> {
        let d = ring::digest::digest(&ring::digest::SHA256, format!("{}|{}", self.go.display(), key).as_bytes());
        let id: String = d.as_ref()[..8].iter().map(|b| format!("{:02x}", b)).collect();
        let dir = join(&[&super::scripts::user_cache_dir().ok()?, "aetox-rt", "go", &id]);
        std::fs::create_dir_all(&dir).ok()?;
        Some(PathBuf::from(dir))
    }

    /// `go build -o` and `go test -c -o` leave a file alone that is what they
    /// would make, and that is all the bookkeeping there is here.
    fn build(&self, verb: &[&str], flags: &[String], out: &Path, target: &[String]) -> std::io::Result<std::process::Output> {
        let mut c = Command::new(&self.go);
        c.args(verb).args(flags);
        if !flags.iter().any(|f| f.starts_with("-ldflags=")) {
            c.args(LEAN);
        }
        c.arg("-o").arg(out).args(target).stdin(Stdio::null()).stderr(Stdio::piped()).stdout(Stdio::piped());
        tune(&mut c, &self.cores.to_string());
        c.output()
    }

    /// The tool that cuts, built once for this go.
    fn slicer(&self) -> Option<PathBuf> {
        let stamp = std::fs::metadata(&self.go).and_then(|m| m.modified()).ok()?;
        let key = format!("slicer|{:?}|{}", stamp, SLICER);
        let (exe, _lock) = self.kept(&key, "slice")?;
        if !exe.is_file() {
            let src = exe.with_file_name("slice.go");
            std::fs::write(&src, SLICER).ok()?;
            let mut c = Command::new(&self.go);
            c.args(["build", "-o"]).arg(&exe).arg("slice.go").current_dir(src.parent()?);
            c.env("GOOS", "").env("GOARCH", "").env("GO111MODULE", "off").env("GOWORK", "off");
            if !c.output().ok()?.status.success() {
                return None;
            }
        }
        Some(exe)
    }

    /// The -overlay that leaves out what `-run` does not need, and the marks of
    /// it. None where the whole package is to be compiled.
    fn cut(&self, dir: &Path, l: &Line) -> Option<PathBuf> {
        let pattern = l.test.iter().find_map(|t| t.strip_prefix("-test.run="))?;
        if l.build.iter().any(|b| ["-overlay=", "-vet=", "-mod=", "-modfile="].iter().any(|n| b.starts_with(n))) {
            return None;
        }
        let (all, size) = source_size(dir);
        let tests: u64 = size.values().sum();
        if all < BIG || tests * 4 < all {
            return None;
        }
        #[derive(serde::Deserialize)]
        struct Cut {
            keep: Vec<String>,
            drop: Vec<String>,
        }
        let exe = self.slicer()?;
        let ask = |last: &[&str]| -> Option<Cut> {
            let o = Command::new(&exe).arg(dir).arg(pattern).args(last).stdin(Stdio::null()).output().ok()?;
            let c: Cut = serde_json::from_slice(&o.stdout).ok()?;
            let gone: u64 = c.drop.iter().filter_map(|f| size.get(f)).sum();
            (gone * 4 >= all).then_some(c)
        };
        // What the last call needed stays in while that is still a gain, so
        // that going to and fro between two tests compiles once.
        let home = self.kept_dir(&format!("cut|{}|{}", dir.display(), l.build.join("|")))?;
        let note = home.join("last");
        let last = std::fs::read_to_string(&note).unwrap_or_default();
        let last: Vec<&str> = last.lines().collect();
        let cut = (!last.is_empty()).then(|| ask(&last)).flatten().or_else(|| ask(&[]))?;
        let map: std::collections::BTreeMap<String, &str> = cut.drop.iter().map(|f| (path_string(&dir.join(f)), "")).collect();
        let text = serde_json::json!({ "Replace": map }).to_string();
        let d = ring::digest::digest(&ring::digest::SHA256, text.as_bytes());
        let id: String = d.as_ref()[..8].iter().map(|b| format!("{:02x}", b)).collect();
        let file = home.join(format!("{}.json", id));
        if !file.is_file() {
            // Whole or not at all: another call may be reading it.
            let new = home.join(format!("{}.{}", id, std::process::id()));
            std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, &file)).ok()?;
        }
        let _ = std::fs::write(&note, cut.keep.join("\n"));
        Some(file)
    }

    /// The checks `go test` has vet make, read from go's own source.
    fn vet_flags(&self) -> Option<Vec<String>> {
        let go = std::fs::canonicalize(&self.go).ok()?;
        let src = go.parent()?.parent()?.join("src/cmd/go/internal/test/test.go");
        let text = std::fs::read_to_string(src).ok()?;
        let list = text.split_once("defaultVetFlags = []string{")?.1.split_once("\n}")?.0;
        let flags: Vec<String> = list.lines().filter_map(|l| l.trim().strip_prefix('"')?.split_once('"').map(|x| x.0.to_string())).collect();
        (!flags.is_empty()).then_some(flags)
    }

    /// Compiles the cut package and checks the whole one, side by side. False:
    /// one of them found something, and an ordinary `go test` has to say it.
    fn cut_is_sound(&self, l: &Line, pkg: &str, cut: &Path, out: Option<&Path>) -> bool {
        let Some(checks) = self.vet_flags() else { return false };
        let mut vet = Command::new(&self.go);
        vet.arg("vet").args(checks).args(&l.build).arg(pkg);
        let mut make = Command::new(&self.go);
        match out {
            Some(exe) => make.args(["test", "-c", "-vet=off"]).args(LEAN).arg("-o").arg(exe),
            None => make.args(["list", "-test", "-export", "-f", ""]),
        };
        make.args(&l.build).arg(format!("-overlay={}", cut.display())).arg(pkg);
        let start = |c: &mut Command| {
            tune(c, &self.cores.to_string());
            c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
        };
        let (Ok(mut a), Ok(mut b)) = (start(&mut vet), start(&mut make)) else { return false };
        let (a, b) = (a.wait(), b.wait());
        a.is_ok_and(|s| s.success()) && b.is_ok_and(|s| s.success())
    }

    /// Whether the binary of a small package is worth keeping: a kept one costs
    /// more than one `go` throws away, and only a call with nothing edited in
    /// between gets that back. This decides the way and never the result: what a
    /// kept binary is made of is for `go` to compare.
    fn worth_keeping(&self, dir: &Path, l: &Line) -> bool {
        let Some(home) = self.kept_dir(&format!("used|{}|{}", dir.display(), l.build.join("|"))) else { return false };
        let note = home.join("last");
        let (keep, now) = again(&std::fs::read_to_string(&note).unwrap_or_default(), &stamp(dir));
        let _ = std::fs::write(&note, now);
        keep
    }

    fn test(&self, args: &[String]) -> Option<i32> {
        let l = take_apart(args, true)?;
        let [pkg] = l.rest.as_slice() else { return None };
        if pkg.contains("...") || !(pkg == "." || pkg.starts_with("./") || pkg.starts_with("../") || pkg.starts_with(".\\")) {
            return None;
        }
        if std::env::var("GOFLAGS").is_ok_and(|f| !f.trim().is_empty()) {
            return None;
        }
        let limit = match &l.timeout {
            None => Duration::from_secs(600),
            Some(t) => super::units::parse_go_duration(t)?,
        };
        let dir = PathBuf::from(clean(&join(&[&super::getwd(), pkg])));
        if !dir.is_dir() {
            return None;
        }
        let cut = self.cut(&dir, &l);
        // Without -count the result may be in go's cache, which only go reads.
        if !l.counted {
            // -toolexec starts this program for every tool, 0.1 s in all: more
            // than there is to save in one small package.
            if cut.is_none() && source_size(&dir).0 < BIG {
                let whole: Vec<String> = std::iter::once("test".to_string()).chain(args.iter().cloned()).collect();
                return Some(self.pass(&whole, Reach::None));
            }
            let cut = cut.filter(|c| self.cut_is_sound(&l, pkg, c, None))?;
            let mut a = vec!["test".to_string(), format!("-overlay={}", cut.display()), "-vet=off".into()];
            a.extend_from_slice(args);
            return Some(self.pass(&a, Reach::Tools));
        }
        if cut.is_none() && source_size(&dir).0 < BIG && !self.worth_keeping(&dir, &l) {
            let whole: Vec<String> = std::iter::once("test".to_string()).chain(args.iter().cloned()).collect();
            return Some(self.pass(&whole, Reach::None));
        }
        let path = import_path(&dir)?;
        let name = format!("{}.test", path.rsplit('/').next()?);
        let (exe, _lock) = self.kept(&format!("test|{}|{}", dir.display(), l.build.join("|")), &name)?;
        if let Some(cut) = &cut {
            let name = path.rsplit('/').next().map(|n| format!("{}.test", n))?;
            if let Some((exe, _lock)) = self.kept(&format!("cut test|{}|{}", dir.display(), l.build.join("|")), &name) {
                if self.cut_is_sound(&l, pkg, cut, Some(&exe)) {
                    return Some(self.run_test(&exe, &dir, &path, &l, limit));
                }
            }
        }
        let made = self.build(&["test", "-c"], &l.build, &exe, std::slice::from_ref(pkg)).ok()?;
        let said = String::from_utf8_lossy(&made.stdout).into_owned();
        if said.contains("[no test files]") {
            print!("{}", said);
            return Some(0);
        }
        if !made.status.success() {
            eprint!("{}", String::from_utf8_lossy(&made.stderr));
            if said.contains("FAIL\t") {
                print!("{}", said);
            } else {
                println!("{}FAIL\t{} [build failed]\nFAIL", said, path);
            }
            return Some(1);
        }
        Some(self.run_test(&exe, &dir, &path, &l, limit))
    }

    fn run_test(&self, exe: &Path, dir: &Path, path: &str, l: &Line, limit: Duration) -> i32 {
        use std::io::{Read, Write};
        let mut c = Command::new(exe);
        c.arg("-test.paniconexit0").arg(format!("-test.timeout={}", super::units::go_duration_string(limit))).args(&l.test);
        c.current_dir(dir).env("PWD", dir).stdin(Stdio::null());
        // go puts its own bin folder first, so that a test's `go` is this one.
        if let Some(bin) = std::fs::canonicalize(&self.go).ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
            let bin = PathBuf::from(path_string(&bin).trim_start_matches(r"\\?\"));
            let old = std::env::var_os("PATH").unwrap_or_default();
            if let Ok(p) = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&old))) {
                c.env("PATH", p);
            }
        }
        // One stream, as go gives the test: the order of what it says counts.
        let Ok((mut r, w)) = std::io::pipe() else { return 2 };
        let Ok(w2) = w.try_clone() else { return 2 };
        c.stdout(w).stderr(w2);
        let t0 = Instant::now();
        let mut child = match c.spawn() {
            Ok(c) => c,
            Err(e) => {
                println!("{}\nFAIL\t{}\t0.000s\nFAIL", e, path);
                return 1;
            }
        };
        drop(c); // its ends of the pipe
        let show = l.verbose;
        let reader = std::thread::spawn(move || {
            let (mut all, mut buf) = (Vec::new(), [0u8; 32 * 1024]);
            let mut o = crate::out::stdout();
            while let Ok(n @ 1..) = r.read(&mut buf) {
                if show {
                    let _ = o.write_all(&buf[..n]).and_then(|()| o.flush());
                }
                all.extend_from_slice(&buf[..n]);
            }
            all
        });
        // The test stops itself at its timeout and says where it was. This is
        // for one that cannot, a minute later, as go does it.
        let mut nap = Duration::from_millis(1);
        let mut late = false;
        let st = loop {
            match child.try_wait() {
                Ok(Some(s)) => break Some(s),
                Ok(None) if !limit.is_zero() && t0.elapsed() > limit + Duration::from_secs(60) => {
                    late = true;
                    super::rtd::kill_pid(child.id());
                    break child.wait().ok();
                }
                Ok(None) => std::thread::sleep(nap),
                Err(_) => break None,
            }
            nap = (nap * 2).min(Duration::from_millis(15));
        };
        let out = reader.join().unwrap_or_default();
        let took = format!("{:.3}s", t0.elapsed().as_secs_f64());
        let ok = st.is_some_and(|s| s.success());
        let mut o = std::io::BufWriter::new(crate::out::stdout());
        if ok {
            let none = if String::from_utf8_lossy(&out).contains("testing: warning: no tests to run") { " [no tests to run]" } else { "" };
            let _ = writeln!(o, "ok  \t{}\t{}{}", path, took, none);
            return 0;
        }
        if !show {
            let _ = o.write_all(&out);
        }
        if !out.is_empty() && !out.ends_with(b"\n") {
            let _ = writeln!(o);
        }
        if late {
            let _ = writeln!(o, "*** Test killed: ran too long ({}).", super::units::go_duration_string(limit + Duration::from_secs(60)));
        }
        // go names the exit only of a test that said nothing itself.
        if out.is_empty() {
            let _ = writeln!(o, "{}", st.map_or("unknown".into(), |s| exit_status(&s)));
        }
        let _ = writeln!(o, "FAIL\t{}\t{}\nFAIL", path, took);
        1
    }

    fn run(&self, args: &[String]) -> Option<i32> {
        let l = take_apart(args, false)?;
        if std::env::var("GOFLAGS").is_ok_and(|f| !f.trim().is_empty()) {
            return None;
        }
        // Files up to the first that is none, or one package.
        let files = l.rest.iter().take_while(|a| a.ends_with(".go")).count();
        let (target, argv) = l.rest.split_at(files.max(1).min(l.rest.len()));
        let first = target.first()?;
        if first.contains('@') || first.contains("...") {
            return None;
        }
        let name = Path::new(first).file_stem().map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.is_empty() && s != "." && s != "..");
        let name = name.or_else(|| Path::new(&super::getwd()).file_name().map(|s| s.to_string_lossy().into_owned()))?;
        let (exe, lock) = self.kept(&format!("run|{}|{}|{}", super::getwd(), l.build.join("|"), target.join("|")), &name)?;
        let made = self.build(&["build"], &l.build, &exe, target).ok()?;
        // A package that is no program builds to an archive. go says it best.
        if made.status.success() && std::fs::File::open(&exe).is_ok_and(|mut f| {
            let mut head = [0u8; 7];
            std::io::Read::read_exact(&mut f, &mut head).is_ok() && &head == b"!<arch>"
        }) {
            let _ = std::fs::remove_file(&exe);
            return None;
        }
        eprint!("{}{}", String::from_utf8_lossy(&made.stdout), String::from_utf8_lossy(&made.stderr));
        if !made.status.success() {
            return Some(1);
        }
        let mut c = Command::new(&exe);
        c.args(argv);
        let child = c.spawn();
        // The program may run for hours; go moves a running file out of the
        // way when it has to build the next one.
        drop(lock);
        match child.and_then(|mut c| c.wait()) {
            Ok(s) if s.success() => Some(0),
            Ok(s) => {
                eprintln!("{}", exit_status(&s));
                Some(1)
            }
            Err(e) => {
                failf(format!("go run: {}", e));
                Some(1)
            }
        }
    }
}

/// An exit the way Go words it.
fn exit_status(s: &std::process::ExitStatus) -> String {
    match s.code() {
        Some(c) if cfg!(windows) && (c as u32) >= 1 << 16 => format!("exit status 0x{:x}", c as u32),
        Some(c) => format!("exit status {}", c),
        None => super::rtd::exit_string(s),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn a_module_is_small_by_the_go_in_it() {
        let d = std::env::temp_dir().join(format!("aetox-small-{}", std::process::id()));
        for p in ["a/b", "node_modules/x", "testdata"] {
            std::fs::create_dir_all(d.join(p)).unwrap();
        }
        let big = vec![b' '; BIG as usize];
        std::fs::write(d.join("a/b/x.go"), "package b").unwrap();
        // Not go's, and not looked into.
        std::fs::write(d.join("node_modules/x/x.go"), &big).unwrap();
        std::fs::write(d.join("testdata/x.go"), &big).unwrap();
        std::fs::write(d.join("a/data.bin"), &big).unwrap();
        assert!(small_module(&d));
        std::fs::write(d.join("a/y.go"), &big).unwrap();
        assert!(!small_module(&d));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_binary_is_kept_for_who_runs_again() {
        // The stamp of each call, and whether that call keeps the binary.
        let calls = [("a", false), ("b", false), ("b", true), ("b", true), ("c", true), ("d", false), ("d", true)];
        let mut note = String::new();
        for (n, (stamp, want)) in calls.into_iter().enumerate() {
            let (keep, next) = again(&note, stamp);
            assert_eq!(keep, want, "call {n}");
            note = next;
        }
    }

    #[test]
    fn the_arguments_of_a_file_are_read_as_go_writes_them() {
        let all = |mut s: &str| std::iter::from_fn(|| next_arg(&mut s)).collect::<Vec<_>>();
        // Up to go1.26, and from go1.27 on.
        assert_eq!(all("go-tool\n8\nC:\\\\Program Files\\\\Go\\\\compile.exe\n-D\n\na\\nb\n"), ["go-tool", "8", r"C:\Program Files\Go\compile.exe", "-D", "", "a\nb"]);
        assert_eq!(all("go-tool\n\"C:\\\\Program Files\\\\compile.exe\"\n\"\"\n\"a\nb \\\"c\\\" \\$d\"\n./é.go\n"), ["go-tool", r"C:\Program Files\compile.exe", "", "a\nb \"c\" $d", "./é.go"]);
        assert!(all("").is_empty());
    }

    #[test]
    fn a_line_that_is_not_ours_is_left_alone() {
        let f = std::env::temp_dir().join(format!("aetox-go-args-{}", std::process::id()));
        std::fs::write(&f, "build\n").unwrap();
        let at = format!("@{}", f.display());
        for argv in [vec!["compile", at.as_str()], vec!["aetox-rt", at.as_str()], vec!["compile", "@no-such-file"], vec!["compile"], vec!["compile", "x"]] {
            assert_eq!(long_go_tool(&argv.iter().map(|s| s.to_string()).collect::<Vec<_>>()), None, "{argv:?}");
        }
        std::fs::remove_file(f).unwrap();
    }

    #[test]
    fn a_test_line_is_taken_apart() {
        let l = take_apart(&v("-count=1 ./a -run TestX -v -race --timeout 30s -tags=x"), true).unwrap();
        assert_eq!(l.rest, v("./a"));
        assert_eq!(l.build, v("-race=true -tags=x"));
        assert_eq!(l.test, v("-test.count=1 -test.run=TestX -test.v=true"));
        assert!(l.verbose && l.counted);
        assert_eq!(l.timeout.as_deref(), Some("30s"));
    }

    #[test]
    fn a_flag_that_is_not_known_goes_to_go() {
        for s in ["-cover ./a", "-json ./a", "-c ./a", "-bench=. ./a", "./a -args x", "-run"] {
            assert_eq!(take_apart(&v(s), true), None, "{s}");
        }
        assert_eq!(take_apart(&v("-exec x ."), false), None);
    }

    #[test]
    fn what_follows_a_program_is_its_own() {
        let l = take_apart(&v("-tags a . -v --x"), false).unwrap();
        assert_eq!((l.build, l.rest), (v("-tags=a"), v(". -v --x")));
    }
}
