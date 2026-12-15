//! The boundary for what a job starts, per platform: Linux is bubblewrap with
//! a rebuilt root, its own pid and network namespaces, the system directories
//! read-only and only the named grants writable (a script's or a job's
//! child); Windows is an AppContainer for a script (`cli::sandbox_win`).
//! With no backend the caller says so in one line.

#[cfg(not(windows))]
use std::path::Path;
#[cfg(not(windows))]
use std::process::Command;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(windows, allow(dead_code))]
pub enum Backend {
    Bwrap,
    Unshare,
    #[cfg(windows)]
    AppContainer,
    None,
}

#[derive(Default, Clone)]
pub struct Options {
    pub write: Vec<String>,
    pub read: Vec<String>,
    pub net: bool,
    pub dir: String,
    pub env: Option<Vec<String>>,
}

#[cfg(not(windows))]
const SYSTEM_DIRS: [&str; 6] = ["/usr", "/lib", "/lib64", "/bin", "/sbin", "/etc"];

#[cfg(windows)]
pub fn available() -> (Backend, Option<String>) {
    match super::sandbox_win::available() {
        Ok(()) => (Backend::AppContainer, None),
        Err(e) => (Backend::None, Some(e)),
    }
}

#[cfg(not(windows))]
pub fn available() -> (Backend, Option<String>) {
    if std::env::consts::OS != "linux" {
        return (
            Backend::None,
            Some(format!(
                "no OS sandbox on {}: a grant is a guardrail, not a boundary (docs/ARENA.md §4, \"for a job\")",
                std::env::consts::OS
            )),
        );
    }
    let mut why = Vec::new();
    if super::replay::look_path("bwrap").is_none() {
        why.push("bwrap: not on PATH".to_string());
    } else {
        match probe_bwrap() {
            Ok(()) => return (Backend::Bwrap, None),
            Err(e) => why.push(format!("bwrap: {}", e)),
        }
    }
    if super::replay::look_path("unshare").is_none() {
        why.push("unshare: not on PATH".to_string());
    } else {
        match Command::new("unshare")
            .args(["--user", "--map-root-user", "--pid", "--fork", "--net", "--", "/bin/true"])
            .output()
        {
            Ok(o) if o.status.success() => return (Backend::Unshare, None),
            Ok(o) => why.push(format!(
                "unshare: {}",
                one_line(&[o.stdout, o.stderr].concat(), &super::rtd::exit_string(&o.status))
            )),
            Err(e) => why.push(format!("unshare: {}", e)),
        }
    }
    (Backend::None, Some(format!("no usable Linux backend: {}", why.join("; "))))
}

#[cfg(not(windows))]
fn probe_bwrap() -> Result<(), String> {
    let line = wrap_bwrap(
        &[
            "/bin/sh".into(),
            "-c".into(),
            "test -d /usr && test -d /etc && test -d /proc/self && test -d /dev".into(),
        ],
        &Options::default(),
    )?;
    match Command::new(&line[0]).args(&line[1..]).output() {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(one_line(&[o.stdout, o.stderr].concat(), &super::rtd::exit_string(&o.status))),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(not(windows))]
fn one_line(out: &[u8], err: &str) -> String {
    let s = String::from_utf8_lossy(out).split_whitespace().collect::<Vec<_>>().join(" ");
    if s.is_empty() {
        return err.to_string();
    }
    if s.len() > 200 {
        let mut cut = s.len() - 200;
        while !s.is_char_boundary(cut) {
            cut += 1;
        }
        return format!("…{}", &s[cut..]);
    }
    s
}

/// The command line `argv` runs under, and whether it was wrapped.
#[cfg(windows)]
pub fn wrap(argv: &[String], opts: &Options) -> Result<(Vec<String>, bool), String> {
    if argv.is_empty() {
        return Err("sandbox: no command to wrap".into());
    }
    super::sandbox_win::wrap(argv, opts)
}

/// The command line `argv` runs under, and whether it was wrapped.
#[cfg(not(windows))]
pub fn wrap(argv: &[String], opts: &Options) -> Result<(Vec<String>, bool), String> {
    if argv.is_empty() {
        return Err("sandbox: no command to wrap".into());
    }
    if std::env::consts::OS != "linux" {
        return Ok((argv.to_vec(), false));
    }
    wrap_bwrap(argv, opts).map(|l| (l, true))
}

/// The backend a job's child processes run under. `AETOX_SANDBOX_CHILDREN=0`
/// switches it off and names itself as the reason, the control a gate uses to
/// show that the boundary is what stopped the child.
#[cfg(not(windows))]
pub fn children_backend() -> (Backend, Option<String>) {
    if std::env::var("AETOX_SANDBOX_CHILDREN").as_deref() == Ok("0") {
        return (Backend::None, Some("AETOX_SANDBOX_CHILDREN=0".into()));
    }
    let (b, why) = available();
    if b == Backend::Unshare {
        return (
            Backend::None,
            Some("only unshare is available, which rebuilds no filesystem: a child would still read every file the caller can read".into()),
        );
    }
    (b, why)
}

#[cfg(not(windows))]
fn wrap_bwrap(argv: &[String], opts: &Options) -> Result<Vec<String>, String> {
    if argv.is_empty() {
        return Err("sandbox: no command to wrap".into());
    }
    let read = grants(&opts.read, "read")?;
    let write = grants(&opts.write, "write")?;
    let mut out: Vec<String> = ["bwrap", "--die-with-parent", "--unshare-pid", "--new-session"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    if !opts.net {
        out.push("--unshare-net".into());
    }
    out.extend(["--tmpfs".into(), "/".into()]);
    for d in SYSTEM_DIRS {
        if std::fs::metadata(d).is_ok_and(|m| m.is_dir()) {
            out.extend(["--ro-bind".into(), d.into(), d.into()]);
        }
    }
    for p in read {
        out.extend(["--ro-bind".into(), p.clone(), p]);
    }
    for p in write {
        out.extend(["--bind".into(), p.clone(), p]);
    }
    out.extend(["--dev".into(), "/dev".into(), "--proc".into(), "/proc".into()]);
    if !opts.dir.is_empty() {
        if !opts.dir.starts_with('/') {
            return Err(format!("sandbox: working directory {} is not absolute", super::go_quote(&opts.dir)));
        }
        out.extend(["--chdir".into(), opts.dir.clone()]);
    }
    if let Some(env) = &opts.env {
        out.push("--clearenv".into());
        for kv in env {
            match kv.split_once('=') {
                Some((k, v)) if !k.is_empty() => out.extend(["--setenv".into(), k.into(), v.into()]),
                _ => {
                    return Err(format!(
                        "sandbox: environment entry {} is not K=V",
                        super::go_quote(kv)
                    ))
                }
            }
        }
    }
    out.push("--".into());
    out.extend(argv.iter().cloned());
    Ok(out)
}

#[cfg(not(windows))]
fn grants(paths: &[String], kind: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for p in paths {
        if !p.starts_with('/') {
            return Err(format!("sandbox: {} grant {} is not absolute", kind, super::go_quote(p)));
        }
        let p = super::clean(p);
        if p == "/" {
            return Err(format!(
                "sandbox: {} grant / would bind the host root over the rebuilt root — that is not a boundary",
                kind
            ));
        }
        if let Err(e) = std::fs::symlink_metadata(&p) {
            return Err(format!(
                "sandbox: {} grant {}: {}",
                kind,
                super::go_quote(&p),
                super::io_err_op("lstat", Path::new(&p), &e)
            ));
        }
        if !out.contains(&p) {
            out.push(p);
        }
    }
    Ok(out)
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;
    #[test]
    fn line_shape() {
        if std::env::consts::OS != "linux" {
            return;
        }
        let l = wrap_bwrap(
            &["/bin/true".into()],
            &Options {
                dir: "/tmp".into(),
                env: Some(vec!["A=1".into()]),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(&l[..5], &["bwrap", "--die-with-parent", "--unshare-pid", "--new-session", "--unshare-net"]);
        assert!(l.windows(2).any(|w| w[0] == "--chdir" && w[1] == "/tmp"));
        assert_eq!(l.last().unwrap(), "/bin/true");
        assert!(grants(&["/".into()], "write").is_err());
    }
}
