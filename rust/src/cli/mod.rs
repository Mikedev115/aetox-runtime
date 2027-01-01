//! The verbs: everything `aetox-rt` does besides being a host and running one
//! file. Each verb parses Go's flag grammar (`flag.rs`) and prints the JSON
//! lines it always printed — stdout is JSON lines only, human text is stderr.

pub mod audit;
pub mod browser;
pub mod build;
pub mod bundle;
pub mod cargo;
pub mod cc;
pub mod check;
pub mod compile;
pub mod confine;
pub mod dev;
pub mod eval;
pub mod flag;
pub mod golang;
pub mod gotime;
pub mod http;
pub mod install;
pub mod mcp;
pub mod npmfetch;
pub mod pkg;
pub mod protocol;
pub mod py;
pub mod replay;
pub mod report;
pub mod rtd;
pub mod sandbox;
#[cfg(windows)]
pub mod sandbox_win;
pub mod run;
pub mod runner;
pub mod scripts;
pub mod semver;
pub mod tar;
pub mod test;
pub mod testsuite;
pub mod units;
pub mod watch;

use serde::Serialize;
use std::path::{Path, PathBuf};

pub const CLI_VERSION: &str = "0.4.6";
pub const PROTOCOL_V: i64 = 0;

/// The runtime and its version, on every result line.
pub fn runtime_tag() -> String {
    format!("aetox-rt {}", CLI_VERSION)
}

pub fn failf(msg: impl AsRef<str>) {
    eprintln!("aetox-rt: {}", msg.as_ref());
}

/// The verbs answered here, or None for one this binary does not have.
pub fn dispatch(args: &[String]) -> Option<i32> {
    let verb = args.first()?.as_str();
    let rest = &args[1..];
    let code = match verb {
        "run" => run::cmd_run(rest),
        "replay" => replay::cmd_replay(rest),
        "run-script" => scripts::cmd_run_script(rest),
        "x" | "bunx" => scripts::cmd_x(rest),
        "build" => build::cmd_build(rest),
        "check" => check::cmd_check(rest),
        "compile" => compile::cmd_compile(rest),
        "dev" => dev::cmd_dev(rest),
        "test" => test::cmd_test(rest),
        "fetch" => install::cmd_fetch(rest),
        "install" => install::cmd_install(rest),
        "mcp" => mcp::cmd_mcp(rest),
        "py" => py::cmd_py(rest),
        "go" => golang::cmd_go(rest),
        "cargo" => cargo::cmd_cargo(rest),
        "cmake" => cc::cmd_cmake(rest),
        "sandbox" => confine::cmd_sandbox(rest),
        golang::TOOL_VERB => golang::cmd_go_tool(rest),
        // The hidden body of sandbox_win::wrap: the command line runs from a
        // self-exec shim so the parent keeps one argv to start and to kill.
        #[cfg(windows)]
        "sandbox-exec" => sandbox_win::cmd_sandbox_exec(rest),
        "version" | "--version" | "-V" => cmd_version(),
        // Where the esbuild sidecar is, fetched into the user cache first when
        // it is nowhere yet: what packaging copies beside the binary.
        "--esbuild-path" => match bundle::sidecar::binary() {
            Ok(p) => {
                println!("{}", path_string(&p));
                0
            }
            Err(e) => {
                failf(e);
                1
            }
        },
        "help" | "-h" | "--help" => {
            print!("{}", USAGE);
            0
        }
        _ => {
            if eval::has_eval_flag(args) {
                eval::cmd_eval(args)
            } else {
                return None;
            }
        }
    };
    Some(code)
}

pub fn cmd_version() -> i32 {
    #[derive(Serialize)]
    struct L {
        name: &'static str,
        version: &'static str,
        protocol: i64,
    }
    println_line(&json_line(&L {
        name: "aetox-rt",
        version: CLI_VERSION,
        protocol: PROTOCOL_V,
    }));
    0
}

/// Unknown verb: the usage on stderr, status 2.
pub fn unknown(verb: &str) -> i32 {
    failf(format!("unknown command {:?}", verb));
    eprint!("{}", USAGE);
    2
}

// ---------------------------------------------------------------- output

/// One JSON line the way Go's encoding/json wrote it: struct fields in order,
/// and `<`, `>`, `&`, U+2028 and U+2029 escaped inside strings. Those bytes only
/// ever occur inside strings in JSON, so escaping them everywhere is exact.
pub fn json_line<T: Serialize + ?Sized>(v: &T) -> String {
    let s = serde_json::to_string(v).unwrap_or_else(|_| "null".into());
    go_escape(s)
}

pub fn go_escape(s: String) -> String {
    if !s.bytes().any(|b| b == b'<' || b == b'>' || b == b'&' || b == 0xE2) {
        return s;
    }
    let mut out = String::with_capacity(s.len() + 16);
    for c in s.chars() {
        match c {
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c => out.push(c),
        }
    }
    out
}

/// strconv.Quote: a Go-syntax double-quoted string.
pub fn go_quote(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            '\u{7}' => o.push_str("\\a"),
            '\u{8}' => o.push_str("\\b"),
            '\u{c}' => o.push_str("\\f"),
            '\u{b}' => o.push_str("\\v"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => o.push_str(&format!("\\x{:02x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// Go's json.MarshalIndent(v, "", "  ") with the same escaping.
pub fn json_indent<T: Serialize + ?Sized>(v: &T) -> String {
    let s = serde_json::to_string(v).unwrap_or_else(|_| "null".into());
    go_escape(go_indent(&s))
}

/// encoding/json.Indent(prefix "", indent "  "): whitespace outside strings is
/// dropped and re-laid, so a raw value inside is indented like the rest; an
/// empty object or array stays `{}` / `[]`.
pub fn go_indent(src: &str) -> String {
    let b = src.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len() * 2);
    let mut depth = 0usize;
    let mut in_str = false;
    let mut esc = false;
    let mut need_indent = false;
    let nl = |out: &mut Vec<u8>, d: usize| {
        out.push(b'\n');
        for _ in 0..d {
            out.extend_from_slice(b"  ");
        }
    };
    for &c in b {
        if in_str {
            out.push(c);
            if esc {
                esc = false;
            } else if c == b'\\' {
                esc = true;
            } else if c == b'"' {
                in_str = false;
            }
            continue;
        }
        if c == b' ' || c == b'\t' || c == b'\n' || c == b'\r' {
            continue;
        }
        if need_indent && c != b']' && c != b'}' {
            need_indent = false;
            depth += 1;
            nl(&mut out, depth);
        }
        match c {
            b'"' => {
                in_str = true;
                out.push(c);
            }
            b'{' | b'[' => {
                out.push(c);
                need_indent = true;
            }
            b',' => {
                out.push(c);
                nl(&mut out, depth);
            }
            b':' => {
                out.push(c);
                out.push(b' ');
            }
            b'}' | b']' => {
                if need_indent {
                    need_indent = false;
                } else {
                    depth = depth.saturating_sub(1);
                    nl(&mut out, depth);
                }
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    String::from_utf8(out).unwrap_or_default()
}

/// Writes one line to stdout and flushes it, ignoring a closed pipe the way
/// Go's fmt.Fprintln did.
pub fn println_line(s: &str) {
    use std::io::Write;
    let mut o = crate::out::stdout();
    let mut b = Vec::with_capacity(s.len() + 1);
    b.extend_from_slice(s.as_bytes());
    b.push(b'\n');
    let _ = o.write_all(&b);
    let _ = o.flush();
}

// ---------------------------------------------------------------- paths

pub fn getwd() -> String {
    std::env::current_dir()
        .map(|p| path_string(&p))
        .unwrap_or_default()
}

pub fn path_string(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

const SEP: char = std::path::MAIN_SEPARATOR;

fn is_sep(c: char) -> bool {
    c == '/' || (cfg!(windows) && c == '\\')
}

/// Go's filepath.Clean, for the separators of this OS.
pub fn clean(path: &str) -> String {
    if path.is_empty() {
        return ".".into();
    }
    // A Windows volume ("C:") is kept as is in front.
    let (vol, rest) = split_volume(path);
    let rooted = rest.chars().next().is_some_and(is_sep);
    let mut parts: Vec<&str> = Vec::new();
    for seg in rest.split(is_sep) {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|l| *l != "..") {
                    parts.pop();
                } else if !rooted {
                    parts.push("..");
                }
            }
            s => parts.push(s),
        }
    }
    let mut out = String::from(vol);
    if rooted {
        out.push(SEP);
    }
    out.push_str(&parts.join(&SEP.to_string()));
    if out.is_empty() || out == vol {
        if rooted {
            return format!("{}{}", vol, SEP);
        }
        out.push('.');
    }
    out
}

fn split_volume(path: &str) -> (&str, &str) {
    if cfg!(windows) {
        let b = path.as_bytes();
        if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
            return (&path[..2], &path[2..]);
        }
    }
    ("", path)
}

/// Go's filepath.Join: the non-empty elements joined and cleaned.
pub fn join(parts: &[&str]) -> String {
    let kept: Vec<&str> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
    if kept.is_empty() {
        return String::new();
    }
    clean(&kept.join(&SEP.to_string()))
}

/// Go's filepath.Abs: joined onto the working directory and cleaned.
pub fn abs(p: &str) -> PathBuf {
    let path = Path::new(p);
    if path.is_absolute() {
        return PathBuf::from(clean(p));
    }
    PathBuf::from(join(&[&getwd(), p]))
}

pub fn abs_string(p: &str) -> String {
    path_string(&abs(p))
}

/// Go's filepath.Dir.
pub fn dir(p: &str) -> String {
    let (vol, rest) = split_volume(p);
    let i = rest.rfind(is_sep).map(|i| i + 1).unwrap_or(0);
    let d = clean(&format!("{}{}", vol, &rest[..i]));
    d
}

/// Go's filepath.Base.
pub fn base(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let t = p.trim_end_matches(is_sep);
    if t.is_empty() {
        return SEP.to_string();
    }
    let (_, rest) = split_volume(t);
    match rest.rfind(is_sep) {
        Some(i) => rest[i + 1..].to_string(),
        None => rest.to_string(),
    }
}

/// Go's filepath.Ext.
pub fn ext(p: &str) -> String {
    let b = base(p);
    match b.rfind('.') {
        Some(i) => b[i..].to_string(),
        None => String::new(),
    }
}

/// Go's filepath.ToSlash.
pub fn to_slash(p: &str) -> String {
    if SEP == '/' {
        p.to_string()
    } else {
        p.replace(SEP, "/")
    }
}

/// Go's filepath.Rel, for two absolute (or two relative) cleaned paths.
pub fn rel(basepath: &str, targpath: &str) -> Result<String, String> {
    let b = clean(basepath);
    let t = clean(targpath);
    if b == t {
        return Ok(".".into());
    }
    let b = if b == "." { String::new() } else { b };
    let eq = |x: &str, y: &str| {
        if cfg!(windows) {
            x.eq_ignore_ascii_case(y)
        } else {
            x == y
        }
    };
    let ba: Vec<&str> = if b.is_empty() { vec![] } else { b.split(is_sep).collect() };
    let ta: Vec<&str> = t.split(is_sep).collect();
    if Path::new(&b).is_absolute() != Path::new(&t).is_absolute() {
        return Err(format!("Rel: can't make {} relative to {}", targpath, basepath));
    }
    let mut i = 0;
    while i < ba.len() && i < ta.len() && eq(ba[i], ta[i]) {
        i += 1;
    }
    let mut out: Vec<&str> = Vec::new();
    for s in &ba[i..] {
        if *s == ".." {
            return Err(format!("Rel: can't make {} relative to {}", targpath, basepath));
        }
        if !s.is_empty() {
            out.push("..");
        }
    }
    out.extend(ta[i..].iter().filter(|s| !s.is_empty()));
    if out.is_empty() {
        return Ok(".".into());
    }
    Ok(out.join(&SEP.to_string()))
}

// ---------------------------------------------------------------- errors

/// An OS error as Go words it: the text without Rust's " (os error N)" tail,
/// lowercase on Unix the way Go's errno table is.
pub fn os_err(e: &std::io::Error) -> String {
    let s = e.to_string();
    let s = match s.rfind(" (os error ") {
        Some(i) => s[..i].to_string(),
        None => s,
    };
    if cfg!(unix) {
        let mut c = s.chars();
        match c.next() {
            Some(f) => f.to_lowercase().collect::<String>() + c.as_str(),
            None => s,
        }
    } else {
        s
    }
}

/// Go's *PathError for an open: "open PATH: text".
pub fn io_err(p: &Path, e: std::io::Error) -> String {
    io_err_op("open", p, &e)
}

pub fn io_err_op(op: &str, p: &Path, e: &std::io::Error) -> String {
    format!("{} {}: {}", op, p.display(), os_err(e))
}

pub fn read_file(p: &str) -> Result<Vec<u8>, String> {
    std::fs::read(p).map_err(|e| io_err(Path::new(p), e))
}

pub fn is_file(p: &Path) -> bool {
    std::fs::metadata(p).map(|m| !m.is_dir()).unwrap_or(false)
}

/// os.MkdirTemp(dir, pattern): `*` in the pattern is replaced by a random
/// string; the directory is created.
pub fn mkdir_temp(dir: Option<&Path>, pattern: &str) -> Result<PathBuf, String> {
    let base = dir.map(Path::to_path_buf).unwrap_or_else(std::env::temp_dir);
    for _ in 0..100 {
        let name = if pattern.contains('*') {
            pattern.replacen('*', &rand_u32(), 1)
        } else {
            format!("{}{}", pattern, rand_u32())
        };
        let p = base.join(name);
        match std::fs::create_dir(&p) {
            Ok(()) => return Ok(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io_err_op("mkdir", &p, &e)),
        }
    }
    Err("mkdirtemp: too many attempts".into())
}

/// os.CreateTemp(dir, pattern).
pub fn create_temp(dir: &Path, pattern: &str) -> Result<(PathBuf, std::fs::File), String> {
    for _ in 0..100 {
        let name = if pattern.contains('*') {
            pattern.replacen('*', &rand_u32(), 1)
        } else {
            format!("{}{}", pattern, rand_u32())
        };
        let p = dir.join(name);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&p) {
            Ok(f) => return Ok((p, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io_err(&p, e)),
        }
    }
    Err("createtemp: too many attempts".into())
}

fn rand_u32() -> String {
    let mut b = [0u8; 4];
    let _ = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut b);
    u32::from_le_bytes(b).to_string()
}

/// A child's exit status as Go's ExitCode(): -1 for a signal.
pub fn exit_code(st: &std::process::ExitStatus) -> i32 {
    st.code().unwrap_or(-1)
}

pub const USAGE: &str = r#"aetox-rt — run JavaScript and TypeScript on the Aetox runtime

  aetox-rt run  [--deterministic] [--timeout=30s] [--max-heap=64MB] [--watch]
                [--audit=FILE] [--coverage[=DIR]]
                [--allow-fs=PATH]... [--allow-net=HOST[:PORT]]... [--allow-env=NAME]...
                [--allow-run=PROGRAM]... [--allow-native=PATH]...
                [--fallback=node] <entry> [args...]
                --fallback=node runs what this runtime cannot do on the system's
                Node, in an OS sandbox with the same grants, unless the program had
                printed or changed something before (AETOX_FALLBACK=node says the same)
                --watch re-runs the entry when its directory tree changes,
                until Ctrl+C; a run that fails does not stop it
                --coverage writes V8 precise coverage as lcov.info into DIR
                (default ./coverage) and one summary line per file on stderr
  aetox-rt [the same flags] -e <code> [args...]
  aetox-rt [the same flags] -p <expression> [args...]
                run code from the command line instead of a file: -e runs it,
                -p runs it and prints the value, node -p style; also
                --eval/--print. The code is a CommonJS file written next to
                the job and removed after it, so require('./x') resolves
                against the current directory as node -e does
  aetox-rt test [--workers=4] [--timeout=300s] [--max-heap=64MB] [--max-rss=0]
                [--deterministic] [--coverage[=DIR]]
                [--allow-fs=PATH]... [--allow-net=HOST[:PORT]]...
                [--allow-env=NAME]... [--allow-run=PROGRAM]... [--allow-native=PATH]...
                [--confirm] [--verbose] [--include=GLOB] [<file> | <dir>]...
                without a name: every test the vitest or vite config takes.
                Its alias, setupFiles, globals, environment and define are
                read, and resolveId hooks written in it; aetox.config.json,
                where there is one, is read instead
                --confirm runs the files that failed again with the project's own
                vitest, on node and outside every grant, and takes its word
                a test reads the current directory and the PATHs of --allow-fs
                (AETOX_TEST_GRANT=DIR[;DIR...] says the same); nothing else
  aetox-rt compile [-o FILE] [--minify] [--host=FILE] <entry>
                bundle the entry into the host binary and write FILE (default:
                <entry name>.exe): the result runs the program with no source
                beside it, exactly as "aetox-rt run <entry>" does
  aetox-rt build [--out=dist] [--minify] <dir>
                bundle every *.html at <dir> into <dir>/dist
  aetox-rt check [--project=tsconfig.json] [--timeout=300s] <dir>
                the project's own TypeScript compiler, run as a job
  aetox-rt dev [--addr=127.0.0.1:0] [--out=<dir>/.aetox-rt/dev] <dir>
                serve the project, rebuild on change, reload the page
  aetox-rt mcp [--cwd=DIR] [--audit=FILE] [--allow-fs=PATH]...
                [--allow-net=HOST[:PORT]]... [--allow-env=NAME]...
                [--sandbox] [--fallback=node|off]
                serve run_js, run_python and more to an MCP client over stdio (JSON-RPC 2.0, one
                JSON object per line); the result is docs/A1-TOOL-CONTRACT.md
  aetox-rt py   [--with=PACKAGE,...] [--preload=MODULE,...] [--timeout=30s]
                [--max-memory=1024MB] [--max-procs=1] [--allow-fs=DIR]...
                [--allow-env=NAME]... [--cwd=DIR] [--python=python]
                <file.py> | -c <code> | --session  [args...]
                run Python in a sandbox (Windows: AppContainer; Linux: bwrap):
                no network, no files but --allow-fs, a fresh process per job.
                --session reads job.start lines and keeps the next process
                ready with --preload already imported (docs/adr/0006)
  aetox-rt go [--cores=N] <go command and its arguments>
                the go on PATH with less CPU: its compiler, linker and vet get
                half the logical cores and a larger garbage limit, a test or a
                program gets neither. go test -count=N of one package and
                go run keep what they linked (docs/adr/0006)
  aetox-rt cargo <cargo command and its arguments>
                the cargo on PATH; a dependency that any project here has
                compiled is copied instead of compiled again
  aetox-rt go|cargo --sandbox [--allow-fs=DIR]... [--allow-read=DIR]...
                [--allow-env=NAME]... [--allow-net=*] <command>
                the same tool, and every test, build script and program it starts,
                in an OS sandbox: the project and these folders, no network. Each
                --allow flag turns it on too, and so does AETOX_SANDBOX=1
  aetox-rt sandbox forget <dir>
                takes the sandbox's right off a folder (Windows leaves it there)
  aetox-rt cmake <cmake arguments>
                the cmake on PATH, with GCC: an object that this computer has
                made is taken instead of compiled again, in another checkout
                too. Configure with it once; cmake --build and ninja go
                through it from then on (docs/adr/0006)
  aetox-rt replay <audit-file>:<job>
                run one job again from the record aetox-rt run --audit or
                aetox-rt mcp --audit wrote: same entry, argv, grants, limits and
                clock/seed. crypto.randomBytes, randomUUID and Math.random come
                from the job's seeded PRNG, so a deterministic job replays
                identically; a job that reads the OS directly (files, network,
                process.pid) may not
  aetox-rt fetch [--lock=aetox.lock.json] [--refresh]
  aetox-rt install [--frozen] [--lock=FILE] [--store=DIR] [--refresh] [--verbose]
                [--allow-scripts=NAME[,NAME...]|*] [--ignore-scripts]
                [--script-timeout=300s]
                install the dependencies package.json names, from the registry,
                without npm; --frozen installs exactly what the lockfile records;
                workspaces and file: directories are linked, not copied; no
                lifecycle script runs unless --allow-scripts names its package
  aetox-rt version

Without an allow flag nothing is granted. The host is found via $AETOX_RTD, else
beside aetox-rt, else in target/release. stdout is JSON lines only; human output
is stderr.
A bare --allow-net=HOST covers every port on that host; HOST:PORT covers one.
A host name is refused when it resolves only to a loopback, private or
link-local address unless the grant itself names such an address.
"#;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn go_paths() {
        if cfg!(unix) {
            assert_eq!(clean("./a//b/../c/"), "a/c");
            assert_eq!(clean("/../a"), "/a");
            assert_eq!(join(&["fixtures/esm/", "a.ts"]), "fixtures/esm/a.ts");
            assert_eq!(join(&["./x", "y"]), "x/y");
            assert_eq!(dir("a/b/c.ts"), "a/b");
            assert_eq!(dir("c.ts"), ".");
            assert_eq!(base("a/b/"), "b");
            assert_eq!(ext("a/b.test.ts"), ".ts");
            assert_eq!(rel("/a/b", "/a/c/d").unwrap(), "../c/d");
        }
    }
    #[test]
    fn go_json_escape() {
        assert_eq!(json_line(&"<a&b>"), r#""\u003ca\u0026b\u003e""#);
    }
}
