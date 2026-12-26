//! The file calls that are about names and not about bytes: links, copies,
//! times, modes. One native for all of them (`__aetox.fsOp`), because each is one
//! call of the system and what they share is the grant.
//!
//! A path is allowed by where it really is. A call that acts on a link itself
//! (`lstat`, `readlink`, `rmdir`, making one) is allowed by the folder the link is
//! in: what the link points at is not touched.

use crate::host::{job, js_str, throw_code, Job};
use crate::native::{fs_code, throw_fs};
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// `p` with the links of its folder followed and its own name left alone.
fn beside(p: &Path) -> Option<PathBuf> {
    match (p.parent(), p.file_name()) {
        (Some(d), Some(n)) => Some(crate::host::real_path_cached(d)?.join(n)),
        _ => crate::host::real_path_cached(p),
    }
}

fn plain(p: &Path) -> String {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => s.strip_prefix(r"\\?\").unwrap_or(&s).to_string(),
    }
}

fn ms(t: Result<SystemTime>) -> f64 {
    match t.map(|t| t.duration_since(UNIX_EPOCH)) {
        Ok(Ok(d)) => d.as_nanos() as f64 / 1e6,
        Ok(Err(e)) => -(e.duration().as_nanos() as f64 / 1e6),
        Err(_) => 0.0,
    }
}

fn time(ms: &str) -> SystemTime {
    let ms: f64 = ms.parse().unwrap_or(0.0);
    let d = Duration::from_secs_f64((ms.abs() / 1000.0).min(1e11));
    if ms < 0.0 { UNIX_EPOCH - d } else { UNIX_EPOCH + d }
}

fn facts(p: &Path, follow: bool, full: bool) -> Result<String> {
    let md = if follow { std::fs::metadata(p)? } else { std::fs::symlink_metadata(p)? };
    let t = md.file_type();
    // A junction is a link to node, and to std here since it is a reparse point
    // whose tag names another place.
    let kind = if t.is_symlink() { "link" } else if t.is_dir() { "dir" } else { "file" };
    #[cfg(unix)]
    let _ = full;
    #[cfg(unix)]
    let (ino, dev, nlink, uid, gid, mode) = {
        use std::os::unix::fs::MetadataExt;
        (md.ino(), md.dev(), md.nlink(), md.uid(), md.gid(), md.mode())
    };
    #[cfg(windows)]
    let (ino, dev, nlink, uid, gid, mode) = {
        // Two more calls, for what is seldom asked.
        let (ino, dev, nlink) = if full { identity(p, follow).unwrap_or((0, 0, 1)) } else { (0, 0, 1) };
        let rw: u32 = if md.permissions().readonly() { 0o444 } else { 0o666 };
        (ino, dev, nlink, 0, 0, rw)
    };
    Ok(serde_json::json!({
        "size": md.len(), "mode": mode, "mtime": ms(md.modified()), "atime": ms(md.accessed()),
        "birthtime": ms(md.created()), "type": kind, "ino": ino, "dev": dev, "nlink": nlink, "uid": uid, "gid": gid,
    })
    .to_string())
}

/// The file's number, its disk's and how many names it has.
#[cfg(windows)]
fn identity(p: &Path, follow: bool) -> Result<(u64, u64, u64)> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    let flags = BACKUP_SEMANTICS | if follow { 0 } else { OPEN_REPARSE_POINT };
    let f = std::fs::OpenOptions::new().access_mode(0).custom_flags(flags).open(p)?;
    let (disk, index, links) = crate::native::file_id(f.as_raw_handle()).ok_or_else(Error::last_os_error)?;
    Ok((index, disk as u64, links as u64))
}

#[cfg(windows)]
fn symlink(target: &str, at: &Path, kind: &str) -> Result<()> {
    let t = at.parent().unwrap_or(Path::new("")).join(target);
    match kind {
        // Needs no right that an ordinary account lacks, as the others do.
        "junction" => crate::cli::pkg::link::make_dir_link(&plain(&std::path::absolute(t)?), &plain(at)).map_err(|e| {
            if at.symlink_metadata().is_ok() { Error::from(ErrorKind::AlreadyExists) } else { Error::other(e) }
        }),
        "dir" => std::os::windows::fs::symlink_dir(target, at),
        "file" => std::os::windows::fs::symlink_file(target, at),
        _ if t.is_dir() => std::os::windows::fs::symlink_dir(target, at),
        _ => std::os::windows::fs::symlink_file(target, at),
    }
}

#[cfg(unix)]
fn symlink(target: &str, at: &Path, _kind: &str) -> Result<()> {
    std::os::unix::fs::symlink(target, at)
}

fn chmod(p: &Path, mode: u32) -> Result<()> {
    #[cfg(unix)]
    let perm = {
        use std::os::unix::fs::PermissionsExt;
        std::fs::Permissions::from_mode(mode)
    };
    // The one bit Windows keeps, as node has it: whether the owner may write.
    #[cfg(windows)]
    let perm = {
        let mut m = std::fs::metadata(p)?.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        m.set_readonly(mode & 0o200 == 0);
        m
    };
    std::fs::set_permissions(p, perm)
}

fn utimes(p: &Path, atime: &str, mtime: &str) -> Result<()> {
    let mut o = std::fs::OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Only the attributes, and folders too.
        o.access_mode(0x100).custom_flags(0x0200_0000);
    }
    #[cfg(unix)]
    o.read(true);
    let times = std::fs::FileTimes::new().set_accessed(time(atime)).set_modified(time(mtime));
    o.open(p)?.set_times(times)
}

fn copy(from: &Path, to: &Path, only_new: bool) -> Result<()> {
    if from.is_dir() {
        return Err(Error::from(ErrorKind::PermissionDenied));
    }
    if only_new {
        // Whoever makes the name has it; a look first would leave a gap.
        std::fs::OpenOptions::new().write(true).create_new(true).open(to)?;
        return std::fs::copy(from, to).map(|_| ()).inspect_err(|_| {
            let _ = std::fs::remove_file(to);
        });
    }
    std::fs::copy(from, to).map(|_| ())
}

#[cfg(windows)]
fn space(p: &Path) -> Result<[u64; 4]> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceW(root: *const u16, sectors: *mut u32, bytes: *mut u32, free: *mut u32, total: *mut u32) -> i32;
    }
    let root = p.ancestors().last().unwrap_or(p);
    let w: Vec<u16> = root.as_os_str().encode_wide().chain([0]).collect();
    let (mut s, mut b, mut f, mut t) = (0, 0, 0, 0);
    if unsafe { GetDiskFreeSpaceW(w.as_ptr(), &mut s, &mut b, &mut f, &mut t) } == 0 {
        return Err(Error::last_os_error());
    }
    Ok([s as u64 * b as u64, t as u64, f as u64, f as u64])
}

/// Which of its paths an operation reads or changes, and so what has to be allowed.
fn gate(j: &Job, op: &str, a: &str, b: &str) -> std::result::Result<(PathBuf, PathBuf), String> {
    let of = |s: &str, itself: bool| -> std::result::Result<PathBuf, String> {
        let p = j.resolve_path(s);
        let real = if itself { beside(&p) } else { crate::host::real_path_cached(&p) };
        match real {
            Some(r) if j.allow_real(&r) => Ok(p),
            _ => Err(j.denied("fs", &p.display().to_string())),
        }
    };
    let itself = matches!(op, "lstat" | "readlink" | "rmdir");
    match op {
        "link" | "copy" => Ok((of(a, false)?, of(b, false)?)),
        // Where a link points is only text; reading through it is asked again.
        "symlink" => Ok((PathBuf::from(a), of(b, true)?)),
        _ => Ok((of(a, itself)?, PathBuf::new())),
    }
}

pub fn cb_fs_op(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let s: Vec<String> = (0..4).map(|i| js_str(scope, args.get(i))).collect();
    let (op, a, b, c) = (s[0].as_str(), s[1].as_str(), s[2].as_str(), s[3].as_str());
    let j = job();
    let (p, q) = match gate(j, op, a, b) {
        Ok(x) => x,
        Err(why) => {
            // A look outside is a miss and anything else a refusal, as everywhere.
            let p = j.resolve_path(a);
            match op {
                "lstat" | "stat" | "realpath" | "readlink" => {
                    j.note_refused(&p);
                    throw_fs(scope, op, &p, &Error::from(ErrorKind::NotFound));
                }
                _ => throw_code(scope, &why, &why),
            }
            return;
        }
    };
    if !matches!(op, "lstat" | "stat" | "realpath" | "readlink" | "statfs") {
        crate::loader::fs_changed();
    }
    let done: Result<String> = match op {
        "stat" => facts(&p, true, b == "full"),
        "lstat" => facts(&p, false, b == "full"),
        "realpath" => std::fs::canonicalize(&p).map(|r| plain(&r)),
        "readlink" => std::fs::read_link(&p).map(|r| plain(&r)).map_err(|e| {
            if p.symlink_metadata().is_ok() { Error::from(ErrorKind::InvalidInput) } else { e }
        }),
        "symlink" => symlink(a, &q, c).map(|_| String::new()),
        "link" => std::fs::hard_link(&p, &q).map(|_| String::new()),
        "copy" => copy(&p, &q, c == "true").map(|_| String::new()),
        "rmdir" => std::fs::remove_dir(&p).map(|_| String::new()),
        "chmod" => chmod(&p, b.parse().unwrap_or(0o666)).map(|_| String::new()),
        "utimes" => utimes(&p, b, c).map(|_| String::new()),
        #[cfg(windows)]
        "statfs" => space(&p).map(|n| format!("{n:?}")),
        _ => Err(Error::from(ErrorKind::Unsupported)),
    };
    match done {
        Ok(text) => {
            if let Some(v) = v8::String::new(scope, &text) {
                rv.set(v.into());
            }
        }
        Err(e) => {
            let call = match op { "copy" => "copyfile", "utimes" => "utime", "statfs" => "statfs", o => o };
            // Which of two names was in the way is the second one.
            let about = if !q.as_os_str().is_empty() && fs_code(&e).0 == "EEXIST" { &q } else { &p };
            throw_fs(scope, call, about, &e);
        }
    }
}
