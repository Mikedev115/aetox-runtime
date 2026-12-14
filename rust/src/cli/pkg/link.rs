//! Linking (internal/pkg/link.go): a lockfile into node_modules, every file a
//! hardlink to the content store's copy (a copy when the filesystem refuses),
//! the tree cleared first as `npm ci` clears it.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::Mutex;
use std::time::Instant;

use super::lock::{pkg_dir_name, LockPackage, Lockfile, LOCKFILE_VERSION};
use super::workspace::pjoin;
use crate::cli::{dir, join, report};

pub trait Fetch: Sync {
    fn ensure(&self, name: &str, version: &str, integrity: &str) -> Result<(String, bool), String>;
}

impl Fetch for crate::cli::npmfetch::Fetcher {
    fn ensure(&self, name: &str, version: &str, integrity: &str) -> Result<(String, bool), String> {
        crate::cli::npmfetch::Fetcher::ensure(self, name, version, integrity)
    }
}

#[derive(Clone, Default)]
pub struct Platform {
    pub os: String,
    pub cpu: String,
    pub libc: String,
}

pub fn current_platform() -> Platform {
    let os = match std::env::consts::OS {
        "windows" => "win32",
        "solaris" => "sunos",
        "ios" => "darwin",
        o => o,
    };
    let cpu = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "x86" => "ia32",
        "aarch64" => "arm64",
        "powerpc64" => "ppc64",
        a => a,
    };
    Platform {
        os: os.into(),
        cpu: cpu.into(),
        libc: if os == "linux" { "glibc".into() } else { String::new() },
    }
}

impl Platform {
    pub fn allows(&self, os: &Option<Vec<String>>, cpu: &Option<Vec<String>>, libc: &Option<Vec<String>>) -> bool {
        let e = Vec::new();
        let (os, cpu, libc) = (
            os.as_ref().unwrap_or(&e),
            cpu.as_ref().unwrap_or(&e),
            libc.as_ref().unwrap_or(&e),
        );
        if !self.os.is_empty() && !check_list(&self.os, os) {
            return false;
        }
        if !self.cpu.is_empty() && !check_list(&self.cpu, cpu) {
            return false;
        }
        if !self.libc.is_empty() && !libc.is_empty() && !check_list(&self.libc, libc) {
            return false;
        }
        true
    }
}

fn check_list(value: &str, list: &[String]) -> bool {
    if list.is_empty() {
        return true;
    }
    let mut negated = false;
    for entry in list {
        if entry == value {
            return true;
        }
        if *entry == format!("!{}", value) {
            return false;
        }
        if entry.is_empty() || !entry.starts_with('!') {
            negated = true;
        }
    }
    !negated
}

pub type Log<'a> = Option<&'a (dyn Fn(String) + Sync)>;

pub struct LinkOptions<'a> {
    pub root: String,
    pub platform: Platform,
    pub workers: usize,
    pub log: Log<'a>,
    pub skip_report: bool,
}

const DEFAULT_FETCH_WORKERS: usize = 8;

pub fn env_workers() -> usize {
    match std::env::var("AETOX_INSTALL_WORKERS").ok().and_then(|v| v.parse::<i64>().ok()) {
        Some(n) if (1..=256).contains(&n) => n as usize,
        _ => 0,
    }
}

impl LinkOptions<'_> {
    fn logf(&self, s: String) {
        if let Some(l) = self.log {
            l(s);
        }
    }
    fn workers(&self) -> usize {
        if self.workers > 0 {
            return self.workers;
        }
        let n = env_workers();
        if n > 0 {
            n
        } else {
            DEFAULT_FETCH_WORKERS
        }
    }
}

#[derive(Default, Clone, Copy)]
pub struct LinkStats {
    pub packages: usize,
    pub skipped: usize,
    pub files: usize,
    pub dirs: usize,
    pub hardlinks: usize,
    pub copies: usize,
    pub bytes: u64,
    pub bins: usize,
    pub links: usize,
    pub ms: i64,
}

impl LinkStats {
    fn add(&mut self, o: &LinkStats) {
        self.packages += o.packages;
        self.skipped += o.skipped;
        self.files += o.files;
        self.dirs += o.dirs;
        self.hardlinks += o.hardlinks;
        self.copies += o.copies;
        self.bytes += o.bytes;
        self.bins += o.bins;
        self.links += o.links;
    }
}

fn from_slash(s: &str) -> String {
    s.replace('/', std::path::MAIN_SEPARATOR_STR)
}

fn link_target_path(root: &str, lock_path: &str, resolved: &str) -> Result<String, String> {
    let rel = resolved.trim();
    let rel = rel.strip_prefix("file:").unwrap_or(rel);
    if rel.is_empty() {
        return Err("no directory to link to".into());
    }
    let mut base = root.to_string();
    if rel.starts_with('.') {
        let d = crate::cli::tar::clean_slash(lock_path);
        let d = match d.rfind('/') {
            Some(i) => d[..i].to_string(),
            None => ".".into(),
        };
        base = join(&[root, &from_slash(&d)]);
    }
    let target = if super::workspace::is_abs(rel) {
        rel.to_string()
    } else {
        join(&[&base, &from_slash(rel)])
    };
    if std::fs::metadata(join(&[&target, "package.json"])).is_err() {
        return Err(format!("{} holds no package.json", crate::cli::to_slash(rel)));
    }
    Ok(target)
}

fn link_bins(root: &str, pkg_path: &str, name: &str, target: &str, seen: &mut HashSet<String>) -> Result<usize, String> {
    let Ok(b) = std::fs::read(join(&[target, "package.json"])) else { return Ok(0) };
    #[derive(serde::Deserialize)]
    struct M {
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        bin: Option<Box<serde_json::value::RawValue>>,
    }
    let Ok(m) = serde_json::from_slice::<M>(&b) else { return Ok(0) };
    let Some(bin) = m.bin else { return Ok(0) };
    let n = m.name.filter(|s| !s.is_empty()).unwrap_or_else(|| name.to_string());
    let lp = LockPackage {
        bin: Some(bin),
        ..Default::default()
    };
    write_bins(root, pkg_path, &n, &lp, seen)
}

pub fn link(lf: &Lockfile, f: &dyn Fetch, opt: &LinkOptions) -> Result<LinkStats, String> {
    let start = Instant::now();
    let mut st = LinkStats::default();
    if opt.root.is_empty() {
        return Err("link: no project directory".into());
    }
    let abs = crate::cli::abs_string(&opt.root);
    if std::fs::metadata(join(&[&abs, "package.json"])).is_err() {
        return Err(format!("link: {} holds no package.json", abs));
    }
    let nm = join(&[&abs, "node_modules"]);
    remove_all(&nm).map_err(|e| format!("clear {}: {}", nm, e))?;
    std::fs::create_dir_all(&nm).map_err(|e| crate::cli::io_err_op("mkdir", Path::new(&nm), &e))?;

    let mut placed: BTreeMap<String, ()> = BTreeMap::new();
    let mut bins: HashSet<String> = HashSet::new();
    warm(lf, f, &opt.platform, opt.workers(), opt);
    let link_start = Instant::now();

    let paths = lf.paths();
    let mut jobs = Vec::new();
    for p in &paths {
        let pkg = &lf.packages[p];
        if !super::lock::install_path(p) || pkg.link {
            continue;
        }
        if !opt.platform.allows(&pkg.os, &pkg.cpu, &pkg.libc) {
            st.skipped += 1;
            continue;
        }
        let name = if pkg.name.is_empty() { pkg_dir_name(p) } else { pkg.name.clone() };
        jobs.push((p.clone(), pkg, name));
    }
    let (linked, fstats, err) = link_files(&jobs, &abs, f, opt);
    st.add(&fstats);
    if let Some(e) = err {
        return Err(e);
    }

    for p in &paths {
        let pkg = &lf.packages[p];
        if !super::lock::install_path(p) {
            continue;
        }
        let name = if pkg.name.is_empty() { pkg_dir_name(p) } else { pkg.name.clone() };
        if pkg.link {
            let target = link_target_path(&abs, p, &pkg.resolved).map_err(|e| format!("{}: {}", p, e))?;
            let dest = join(&[&abs, &from_slash(p)]);
            std::fs::create_dir_all(dir(&dest)).map_err(|e| e.to_string())?;
            make_dir_link(&target, &dest).map_err(|e| format!("{}: link to {}: {}", p, target, e))?;
            let n = link_bins(&abs, p, &name, &target, &mut bins).map_err(|e| format!("{}: {}", p, e))?;
            st.links += 1;
            st.bins += n;
            placed.insert(p.clone(), ());
            opt.logf(format!("linked {} -> {}", p, crate::cli::to_slash(&pkg.resolved)));
            continue;
        }
        if !linked.contains(p) {
            continue;
        }
        placed.insert(p.clone(), ());
        let n = write_bins(&abs, p, &name, pkg, &mut bins).map_err(|e| format!("{}: {}", p, e))?;
        st.bins += n;
    }
    write_hidden_lock(&abs, lf, &placed)?;
    let (files, dirs) = count_tree(Path::new(&nm)).map_err(|e| e.to_string())?;
    st.files = files;
    st.dirs = dirs;
    st.ms = start.elapsed().as_millis() as i64;
    report::set_link(link_start.elapsed(), st.files, st.hardlinks);
    if !opt.skip_report {
        report::write_if_enabled();
    }
    Ok(st)
}

type Job<'a> = (String, &'a LockPackage, String);

/// What one link worker hands back: its counts, the paths it linked, and the
/// failures it met by job index.
type WorkerResult = (LinkStats, Vec<String>, Vec<(usize, String)>);

fn link_files(jobs: &[Job], root: &str, f: &dyn Fetch, opt: &LinkOptions) -> (HashSet<String>, LinkStats, Option<String>) {
    let mut linked = HashSet::new();
    let mut st = LinkStats::default();
    if jobs.is_empty() {
        return (linked, st, None);
    }
    let workers = opt.workers().min(jobs.len());
    let next = Mutex::new(0usize);
    let results: Mutex<Vec<WorkerResult>> = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                let mut own = LinkStats::default();
                let mut placed = Vec::new();
                let mut fails = Vec::new();
                loop {
                    let k = {
                        let mut g = next.lock().unwrap();
                        let k = *g;
                        *g += 1;
                        k
                    };
                    if k >= jobs.len() {
                        break;
                    }
                    let (path, pkg, name) = &jobs[k];
                    let (src, cached) = match f.ensure(name, &pkg.version, &pkg.integrity) {
                        Ok(r) => r,
                        Err(e) => {
                            if pkg.optional {
                                own.skipped += 1;
                                opt.logf(format!("skip optional {}@{}: {}", name, pkg.version, e));
                            } else {
                                fails.push((k, format!("{}: {}", path, e)));
                            }
                            continue;
                        }
                    };
                    if !cached {
                        opt.logf(format!("fetched {}@{}", name, pkg.version));
                    }
                    let dest = join(&[root, &from_slash(path)]);
                    if let Err(e) = link_tree(Path::new(&src), Path::new(&dest), &mut own) {
                        fails.push((k, format!("{}: {}", path, e)));
                        continue;
                    }
                    own.packages += 1;
                    placed.push(path.clone());
                }
                results.lock().unwrap().push((own, placed, fails));
            });
        }
    });
    let mut first: Option<(usize, String)> = None;
    for (own, placed, fails) in results.into_inner().unwrap() {
        st.add(&own);
        linked.extend(placed);
        for f in fails {
            if first.as_ref().is_none_or(|x| f.0 < x.0) {
                first = Some(f);
            }
        }
    }
    (linked, st, first.map(|f| f.1))
}

fn warm(lf: &Lockfile, f: &dyn Fetch, plat: &Platform, workers: usize, opt: &LinkOptions) {
    let jobs: Vec<(String, &LockPackage)> = lf
        .paths()
        .into_iter()
        .filter_map(|p| {
            let pkg = &lf.packages[&p];
            if !super::lock::install_path(&p) || pkg.link || !plat.allows(&pkg.os, &pkg.cpu, &pkg.libc) {
                None
            } else {
                Some((p, pkg))
            }
        })
        .collect();
    let next = Mutex::new(0usize);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let k = {
                    let mut g = next.lock().unwrap();
                    let k = *g;
                    *g += 1;
                    k
                };
                if k >= jobs.len() {
                    break;
                }
                let (p, pkg) = &jobs[k];
                let name = if pkg.name.is_empty() { pkg_dir_name(p) } else { pkg.name.clone() };
                if let Err(e) = f.ensure(&name, &pkg.version, &pkg.integrity) {
                    opt.logf(format!("warm {}@{}: {}", name, pkg.version, e));
                }
            });
        }
    });
}

fn link_tree(src: &Path, dst: &Path, st: &mut LinkStats) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    st.dirs += 1;
    link_tree_inner(src, dst, st)
}

fn link_tree_inner(src: &Path, dst: &Path, st: &mut LinkStats) -> std::io::Result<()> {
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let ft = e.file_type()?;
        let target = dst.join(e.file_name());
        if ft.is_dir() {
            std::fs::create_dir_all(&target)?;
            st.dirs += 1;
            link_tree_inner(&e.path(), &target, st)?;
            continue;
        }
        if !ft.is_file() {
            continue;
        }
        let size = e.metadata()?.len();
        if std::fs::hard_link(e.path(), &target).is_ok() {
            st.hardlinks += 1;
        } else {
            std::fs::copy(e.path(), &target)?;
            st.copies += 1;
        }
        st.files += 1;
        st.bytes += size;
    }
    Ok(())
}

/// Delete a tree without ever walking into a directory link.
pub fn remove_all(d: &str) -> Result<(), String> {
    let md = match std::fs::symlink_metadata(d) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(crate::cli::io_err_op("lstat", Path::new(d), &e)),
    };
    if is_dir_link(d) || md.file_type().is_symlink() {
        return remove_link(d);
    }
    if !md.is_dir() {
        return std::fs::remove_file(d).map_err(|e| crate::cli::io_err_op("remove", Path::new(d), &e));
    }
    for e in std::fs::read_dir(d).map_err(|e| crate::cli::io_err_op("open", Path::new(d), &e))? {
        let e = e.map_err(|e| e.to_string())?;
        remove_all(&join(&[d, &e.file_name().to_string_lossy()]))?;
    }
    std::fs::remove_dir(d).map_err(|e| crate::cli::io_err_op("remove", Path::new(d), &e))
}

fn remove_link(d: &str) -> Result<(), String> {
    let r = std::fs::remove_file(d).or_else(|_| std::fs::remove_dir(d));
    r.map_err(|e| crate::cli::io_err_op("remove", Path::new(d), &e))
}

fn count_tree(d: &Path) -> std::io::Result<(usize, usize)> {
    let (mut files, mut dirs) = (0, 0);
    for e in std::fs::read_dir(d)? {
        let e = e?;
        if e.file_type()?.is_dir() {
            dirs += 1;
            let (f, d2) = count_tree(&e.path())?;
            files += f;
            dirs += d2;
        } else {
            files += 1;
        }
    }
    Ok((files, dirs))
}

fn node_modules_dir(p: &str) -> String {
    let suffix = format!("/{}", pkg_dir_name(p));
    p.strip_suffix(&suffix).unwrap_or(p).to_string()
}

fn valid_rel_script(p: &str) -> bool {
    !(p.is_empty() || p.starts_with('/') || p.starts_with("../") || p.contains("/../"))
}

pub fn write_bins(root: &str, pkg_path: &str, name: &str, pkg: &LockPackage, seen: &mut HashSet<String>) -> Result<usize, String> {
    let entries = pkg.bin_path(name);
    if entries.is_empty() {
        return Ok(0);
    }
    let nm_rel = node_modules_dir(pkg_path);
    let bin_dir_rel = pjoin(&[&nm_rel, ".bin"]);
    let bin_dir = join(&[root, &from_slash(&bin_dir_rel)]);
    std::fs::create_dir_all(&bin_dir).map_err(|e| crate::cli::io_err_op("mkdir", Path::new(&bin_dir), &e))?;
    let mut n = 0;
    for (bin_name, raw_script) in &entries {
        let script = crate::cli::tar::clean_slash(raw_script);
        if bin_name.is_empty() || bin_name.contains('/') || bin_name.contains('\\') || !valid_rel_script(&script) {
            return Err(format!(
                "bin {} -> {} is not a path inside the package",
                crate::cli::go_quote(bin_name),
                crate::cli::go_quote(raw_script)
            ));
        }
        let key = format!("{}/{}", bin_dir_rel, bin_name);
        if !seen.insert(key) {
            continue;
        }
        let inner = pkg_path.strip_prefix(&format!("{}/", nm_rel)).unwrap_or(pkg_path);
        let rel = pjoin(&["..", inner, &script]);
        n += write_shim(&bin_dir, bin_name, &rel).map_err(|e| e.to_string())?;
    }
    Ok(n)
}

fn write_shim(dir: &str, name: &str, rel: &str) -> std::io::Result<usize> {
    #[cfg(unix)]
    {
        let link = join(&[dir, name]);
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(rel, &link)?;
        Ok(1)
    }
    #[cfg(windows)]
    {
        let win_rel = rel.replace('/', "\\");
        let mut files = BTreeMap::new();
        files.insert(name.to_string(), sh_shim(rel));
        files.insert(format!("{}.cmd", name), cmd_shim(&win_rel));
        files.insert(format!("{}.ps1", name), ps1_shim(rel));
        for (f, body) in &files {
            let p = join(&[dir, f]);
            match std::fs::remove_file(&p) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
            std::fs::write(&p, body)?;
        }
        Ok(files.len())
    }
}

#[cfg(windows)]
pub fn sh_shim(rel: &str) -> String {
    format!(
        "#!/bin/sh\nbasedir=$(dirname \"$(echo \"$0\" | sed -e 's,\\\\,/,g')\")\n\ncase `uname` in\n    *CYGWIN*|*MINGW*|*MSYS*)\n        if command -v cygpath > /dev/null 2>&1; then\n            basedir=`cygpath -w \"$basedir\"`\n        fi\n    ;;\nesac\n\nif [ -x \"$basedir/node\" ]; then\n  exec \"$basedir/node\"  \"$basedir/{r}\" \"$@\"\nelse\n  exec node  \"$basedir/{r}\" \"$@\"\nfi\n",
        r = rel
    )
}

#[cfg(windows)]
pub fn cmd_shim(rel: &str) -> String {
    format!(
        "@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\nSETLOCAL\r\nCALL :find_dp0\r\n\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n) ELSE (\r\n  SET \"_prog=node\"\r\n  SET PATHEXT=%PATHEXT:;.JS;=;%\r\n)\r\n\r\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\{}\" %*\r\n",
        rel
    )
}

#[cfg(windows)]
pub fn ps1_shim(rel: &str) -> String {
    format!(
        "#!/usr/bin/env pwsh\n$basedir=Split-Path $MyInvocation.MyCommand.Definition -Parent\n\n$exe=\"\"\nif ($PSVersionTable.PSVersion -lt \"6.0\" -or $IsWindows) {{\n  # Fix case when both the Windows and Linux builds of Node\n  # are installed in the same directory\n  $exe=\".exe\"\n}}\n$ret=0\nif (Test-Path \"$basedir/node$exe\") {{\n  # Support pipeline input\n  if ($MyInvocation.ExpectingInput) {{\n    $input | & \"$basedir/node$exe\"  \"$basedir/{r}\" $args\n  }} else {{\n    & \"$basedir/node$exe\"  \"$basedir/{r}\" $args\n  }}\n  $ret=$LASTEXITCODE\n}} else {{\n  # Support pipeline input\n  if ($MyInvocation.ExpectingInput) {{\n    $input | & \"node$exe\"  \"$basedir/{r}\" $args\n  }} else {{\n    & \"node$exe\"  \"$basedir/{r}\" $args\n  }}\n  $ret=$LASTEXITCODE\n}}\nexit $ret\n",
        r = rel
    )
}

fn write_hidden_lock(root: &str, lf: &Lockfile, placed: &BTreeMap<String, ()>) -> Result<(), String> {
    let mut hidden = Lockfile {
        name: lf.name.clone(),
        version: lf.version.clone(),
        lockfile_version: LOCKFILE_VERSION,
        requires: true,
        packages: BTreeMap::new(),
    };
    for p in placed.keys() {
        hidden.packages.insert(p.clone(), lf.packages[p].clone());
    }
    let mut b = crate::cli::json_indent(&hidden).into_bytes();
    b.push(b'\n');
    crate::cli::npmfetch::write_atomic(&join(&[root, "node_modules", ".package-lock.json"]), &b, 0o644)
}

// ---- directory links ----

#[cfg(unix)]
pub fn make_dir_link(target: &str, dest: &str) -> Result<(), String> {
    let abs = crate::cli::abs_string(target);
    let rel = crate::cli::rel(&dir(dest), &abs)?;
    match std::fs::remove_file(dest) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => {
            let _ = std::fs::remove_dir(dest);
        }
    }
    std::os::unix::fs::symlink(&rel, dest).map_err(|e| format!("symlink {} {}: {}", rel, dest, crate::cli::os_err(&e)))
}

#[cfg(unix)]
pub fn is_dir_link(p: &str) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

#[cfg(windows)]
mod win {
    pub const GENERIC_WRITE: u32 = 0x4000_0000;
    pub const OPEN_EXISTING: u32 = 3;
    pub const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    pub const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    pub const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;
    pub const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    pub const INVALID: isize = -1;
    #[link(name = "kernel32")]
    extern "system" {
        pub fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            sa: *mut core::ffi::c_void,
            disp: u32,
            flags: u32,
            tmpl: isize,
        ) -> isize;
        pub fn DeviceIoControl(
            h: isize,
            code: u32,
            inb: *const core::ffi::c_void,
            inlen: u32,
            outb: *mut core::ffi::c_void,
            outlen: u32,
            ret: *mut u32,
            ov: *mut core::ffi::c_void,
        ) -> i32;
        pub fn CloseHandle(h: isize) -> i32;
        pub fn GetFileAttributesW(name: *const u16) -> u32;
    }
    pub fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
}

#[cfg(windows)]
pub fn make_dir_link(target: &str, dest: &str) -> Result<(), String> {
    let abs = crate::cli::abs_string(target);
    match std::fs::remove_dir(dest) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => {
            let _ = std::fs::remove_file(dest);
        }
    }
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    if let Err(e) = set_junction(dest, &abs) {
        let _ = std::fs::remove_dir(dest);
        return Err(e);
    }
    Ok(())
}

#[cfg(windows)]
fn set_junction(d: &str, target: &str) -> Result<(), String> {
    let sub: Vec<u16> = format!("\\??\\{}", target).encode_utf16().collect();
    let print: Vec<u16> = target.encode_utf16().collect();
    let sub_len = sub.len() * 2;
    let print_len = print.len() * 2;
    let path_len = sub_len + 2 + print_len + 2;
    let mut buf = vec![0u8; 16 + path_len];
    buf[0..4].copy_from_slice(&0xA000_0003u32.to_le_bytes());
    buf[4..6].copy_from_slice(&((8 + path_len) as u16).to_le_bytes());
    buf[10..12].copy_from_slice(&(sub_len as u16).to_le_bytes());
    buf[12..14].copy_from_slice(&((sub_len + 2) as u16).to_le_bytes());
    buf[14..16].copy_from_slice(&(print_len as u16).to_le_bytes());
    let mut at = 16;
    for u in &sub {
        buf[at..at + 2].copy_from_slice(&u.to_le_bytes());
        at += 2;
    }
    at += 2;
    for u in &print {
        buf[at..at + 2].copy_from_slice(&u.to_le_bytes());
        at += 2;
    }
    let name = win::wide(d);
    unsafe {
        let h = win::CreateFileW(
            name.as_ptr(),
            win::GENERIC_WRITE,
            0,
            std::ptr::null_mut(),
            win::OPEN_EXISTING,
            win::FILE_FLAG_BACKUP_SEMANTICS | win::FILE_FLAG_OPEN_REPARSE_POINT,
            0,
        );
        if h == win::INVALID {
            return Err(crate::cli::os_err(&std::io::Error::last_os_error()));
        }
        let mut ret = 0u32;
        let ok = win::DeviceIoControl(
            h,
            win::FSCTL_SET_REPARSE_POINT,
            buf.as_ptr() as *const _,
            buf.len() as u32,
            std::ptr::null_mut(),
            0,
            &mut ret,
            std::ptr::null_mut(),
        );
        let err = std::io::Error::last_os_error();
        win::CloseHandle(h);
        if ok == 0 {
            return Err(crate::cli::os_err(&err));
        }
    }
    Ok(())
}

#[cfg(windows)]
pub fn is_dir_link(p: &str) -> bool {
    let w = win::wide(p);
    let a = unsafe { win::GetFileAttributesW(w.as_ptr()) };
    a != u32::MAX && a & win::FILE_ATTRIBUTE_REPARSE_POINT != 0
}


#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn platform_lists() {
        let p = Platform {
            os: "linux".into(),
            cpu: "x64".into(),
            libc: "glibc".into(),
        };
        assert!(p.allows(&Some(vec!["linux".into()]), &None, &None));
        assert!(!p.allows(&Some(vec!["darwin".into()]), &None, &None));
        assert!(p.allows(&Some(vec!["!win32".into()]), &None, &None));
        assert!(!p.allows(&None, &None, &Some(vec!["musl".into()])));
        assert_eq!(node_modules_dir("node_modules/@a/b"), "node_modules");
        assert_eq!(node_modules_dir("node_modules/a/node_modules/b"), "node_modules/a/node_modules");
    }
}
