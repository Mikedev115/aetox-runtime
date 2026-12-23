//! The session's `--allow-*` flags as a ceiling: what one call may ask for, and
//! the refusal it gets when it asks for more (docs/A1-TOOL-CONTRACT.md §5).
//!
//! A call that names nothing runs with the session's grants. A call that names
//! something runs with that and no more, and every name has to sit under a
//! grant the session was started with.

use super::tools::Failure;
use crate::cli::bundle::is_abs;
use crate::cli::rtd::plain_path;
use crate::cli::{abs_string, clean, join};
use std::path::{Path, PathBuf};

/// One path as the filesystem knows it: absolute, and with the links of the
/// part that exists followed. A grant compared as typed is widened by a link or
/// a `..` inside the granted tree.
pub fn real(base: &str, p: &str) -> String {
    let full = if is_abs(p) { clean(p) } else { clean(&join(&[&abs_string(base), p])) };
    let mut have = PathBuf::from(&full);
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(r) = std::fs::canonicalize(&have) {
            let mut out = PathBuf::from(plain_path(&r.to_string_lossy()));
            out.extend(rest.iter().rev());
            return out.to_string_lossy().into_owned();
        }
        let Some(name) = have.file_name().map(|n| n.to_os_string()) else { return full };
        rest.push(name);
        if !have.pop() {
            return full;
        }
    }
}

/// `target` at or below `root`, both already `real`.
fn under(target: &str, root: &str) -> bool {
    if cfg!(windows) {
        return Path::new(&target.to_lowercase()).starts_with(Path::new(&root.to_lowercase()));
    }
    Path::new(target).starts_with(root)
}

/// The session's fs roots, fixed when it starts. A relative one means the
/// project root's, once: resolved per call it would follow the call's `cwd`,
/// which the call chooses.
pub fn fs_ceiling(root: &str, allow: &[String]) -> Vec<String> {
    allow.iter().map(|a| if a == "*" { a.clone() } else { real(root, a) }).collect()
}

/// Whether `target` (already `real`) sits under the ceiling.
pub fn covers_fs(target: &str, ceiling: &[String]) -> bool {
    ceiling.iter().any(|c| c == "*" || (target != "*" && under(target, c)))
}

fn covers_net(target: &str, ceiling: &[String]) -> bool {
    // `HOST` covers every port on it; `HOST:PORT` covers that one.
    let host = target
        .rsplit_once(':')
        .filter(|(h, p)| p.parse::<u16>().is_ok() && (!h.contains(':') || h.ends_with(']')))
        .map(|(h, _)| h);
    ceiling.iter().any(|c| c == "*" || c == target || Some(c.as_str()) == host)
}

fn covers_env(target: &str, ceiling: &[String]) -> bool {
    ceiling.iter().any(|c| c == "*" || c == target)
}

pub fn refusal(kind: &str, target: &str, ceiling: &[String]) -> Box<Failure> {
    let allowed = if ceiling.is_empty() { "none".to_string() } else { ceiling.join(", ") };
    Box::new(Failure {
        code: format!("denied: {kind} {target} (allowed: {allowed})"),
        message: format!("the session grants {kind} to {allowed}, and this call asked for {target}"),
        ..Default::default()
    })
}

/// The fs grant one call runs with. `base` is what a relative name in the call
/// is relative to: the call's working directory.
pub fn narrow_fs(call: &[String], ceiling: &[String], base: &str) -> Result<Vec<String>, Box<Failure>> {
    if call.is_empty() {
        return Ok(ceiling.to_vec());
    }
    let mut out = Vec::with_capacity(call.len());
    for c in call {
        let t = if c == "*" { c.clone() } else { real(base, c) };
        if !covers_fs(&t, ceiling) {
            return Err(refusal("fs", &t, ceiling));
        }
        out.push(t);
    }
    Ok(out)
}

pub fn narrow_net(call: &[String], ceiling: &[String]) -> Result<Vec<String>, Box<Failure>> {
    narrow_names("net", call, ceiling, covers_net)
}

pub fn narrow_env(call: &[String], ceiling: &[String]) -> Result<Vec<String>, Box<Failure>> {
    narrow_names("env", call, ceiling, covers_env)
}

fn narrow_names(
    kind: &str,
    call: &[String],
    ceiling: &[String],
    covers: fn(&str, &[String]) -> bool,
) -> Result<Vec<String>, Box<Failure>> {
    if call.is_empty() {
        return Ok(ceiling.to_vec());
    }
    match call.iter().find(|c| !covers(c, ceiling)) {
        Some(c) => Err(refusal(kind, c, ceiling)),
        None => Ok(call.to_vec()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_call_narrows_and_never_widens() {
        let none: Vec<String> = vec![];
        assert_eq!(narrow_env(&none, &v(&["A"])).unwrap(), v(&["A"]));
        assert_eq!(narrow_env(&v(&["A"]), &v(&["A", "B"])).unwrap(), v(&["A"]));
        assert_eq!(narrow_env(&v(&["C"]), &v(&["*"])).unwrap(), v(&["C"]));
        for (call, ceiling) in [(&["*"][..], &["A"][..]), (&["A", "B"], &["A"]), (&["A"], &[])] {
            let f = narrow_env(&v(call), &v(ceiling)).unwrap_err();
            assert!(f.code.starts_with("denied: env "), "{}", f.code);
        }
    }

    #[test]
    fn a_host_covers_its_ports_and_a_port_covers_itself() {
        let ok = |c: &str, s: &str| narrow_net(&v(&[c]), &v(&[s])).is_ok();
        assert!(ok("api.test:443", "api.test"));
        assert!(ok("api.test:443", "api.test:443"));
        assert!(ok("[::1]:80", "[::1]"));
        assert!(!ok("api.test", "api.test:443"));
        assert!(!ok("api.test:80", "api.test:443"));
        assert!(!ok("evil.api.test", "api.test"));
        assert!(!ok("*", "api.test"));
        assert!(!ok("::1", ":"));
    }

    #[test]
    fn fs_is_compared_as_the_filesystem_knows_it() {
        let tmp = real(&std::env::temp_dir().to_string_lossy(), &format!("aetox-grants-{}", std::process::id()));
        let inside = join(&[&tmp, "proj", "sub"]);
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(join(&[&tmp, "projector"])).unwrap();
        let root = join(&[&tmp, "proj"]);
        let ceiling = fs_ceiling(&root, &v(&["."]));
        assert_eq!(narrow_fs(&[], &ceiling, &inside).unwrap(), ceiling);
        assert!(narrow_fs(&v(&["."]), &ceiling, &inside).is_ok());
        assert!(narrow_fs(&v(&["not-made-yet/x"]), &ceiling, &root).is_ok());
        assert!(narrow_fs(&v(&["../.."]), &ceiling, &inside).is_err());
        assert!(narrow_fs(&v(&["../projector"]), &ceiling, &root).is_err());
        assert!(narrow_fs(&v(&["*"]), &ceiling, &root).is_err());
        assert!(narrow_fs(&v(&["*"]), &v(&["*"]), &root).is_ok());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(join(&[&tmp, "projector"]), join(&[&root, "link"])).unwrap();
            assert!(narrow_fs(&v(&["link"]), &ceiling, &root).is_err());
            assert!(narrow_fs(&v(&["link/new"]), &ceiling, &root).is_err());
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
