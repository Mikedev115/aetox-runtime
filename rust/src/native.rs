//! The `globalThis.__aetox` native bridge. Every function here enforces the
//! job's permissions; nothing reaches the OS before a grant is checked.

use crate::host::{
    job, js_str, throw_code, Job, NetState, SockCmd, SockEntry,
};
use crate::tls;
// `v8.serialize`: V8's own `ValueSerializer`/`ValueDeserializer`, and the two
// helper traits `writeHeader`, the `write*` calls and `readHeader` live on.
use v8::{ValueDeserializerHelper, ValueSerializerHelper};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

pub(crate) fn arg(scope: &v8::PinScope, a: &v8::FunctionCallbackArguments, i: i32) -> String {
    js_str(scope, a.get(i))
}

/// The bytes a JS string already carries. Binary data crosses the bridge as a
/// latin1 string (`prelude.js` `latin1()`), one byte per code unit, so the
/// inverse is one byte per character — `js_str` + `as_bytes()` re-encodes
/// 0x80–0xFF as UTF-8 and writes 384 bytes where Node writes 256.
pub(crate) fn raw_bytes(scope: &v8::PinScope, v: v8::Local<v8::Value>) -> Vec<u8> {
    let s = v
        .to_string(scope)
        .map(|s| s.to_rust_string_lossy(scope))
        .unwrap_or_default();
    s.chars().map(|c| c as u32 as u8).collect()
}

fn deny(scope: &mut v8::PinScope, code: &str) {
    throw_code(scope, code, code);
}

// ---- output --------------------------------------------------------------

fn cb_print(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let s = arg(scope, &a, 0);
    job().out_lines(&s);
}

fn cb_eprint(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let s = arg(scope, &a, 0);
    job().err_lines(&s);
}

// ---- clock / prng --------------------------------------------------------

fn cb_now(
    _scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let n = job().now_ms().floor();
    rv.set(v8::Number::new(_scope, n).into());
}

fn cb_perf(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    rv.set(v8::Number::new(scope, job().perf_ms()).into());
}

fn cb_rand(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    rv.set(v8::Number::new(scope, job().next_f64()).into());
}

fn cb_rand_bytes(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let n = js_str(scope, a.get(0)).parse::<usize>().unwrap_or(0).min(1 << 24);
    let j = job();
    let mut buf = vec![0u8; n];
    for chunk in buf.chunks_mut(4) {
        let r = j.next_u32().to_le_bytes();
        chunk.copy_from_slice(&r[..chunk.len()]);
    }
    let store = v8::ArrayBuffer::new_backing_store_from_vec(buf).make_shared();
    let ab = v8::ArrayBuffer::with_backing_store(scope, &store);
    rv.set(ab.into());
}

fn cb_heap(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let st = job().iso().get_heap_statistics();
    let obj = v8::Object::new(scope);
    set_num(scope, obj, "used", st.used_heap_size() as f64);
    set_num(scope, obj, "total", st.total_heap_size() as f64);
    set_num(scope, obj, "limit", st.heap_size_limit() as f64);
    rv.set(obj.into());
}

/// `rss()` — the process's resident set, which is what Node's
/// `process.memoryUsage().rss` reports. V8's heap statistics are the
/// JavaScript heap alone: a 100 MB body held as a typed array appears in
/// neither `used_heap_size` nor `total_heap_size`, so the one number a
/// streaming claim is measured by has to come from the operating system.
#[cfg(windows)]
fn cb_rss(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    /// `PROCESS_MEMORY_COUNTERS` from psapi.h, in its own order and widths.
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        cb: u32,
        page_faults: u32,
        peak_working_set: usize,
        working_set: usize,
        quota_peak_paged: usize,
        quota_paged: usize,
        quota_peak_nonpaged: usize,
        quota_nonpaged: usize,
        pagefile: usize,
        peak_pagefile: usize,
    }
    #[link(name = "psapi")]
    extern "system" {
        fn GetProcessMemoryInfo(h: *mut std::ffi::c_void, c: *mut Counters, cb: u32) -> i32;
    }
    // `cb` is the size of the struct the call fills; the rest starts zeroed.
    let mut c = Counters {
        cb: std::mem::size_of::<Counters>() as u32,
        ..Counters::default()
    };
    // `GetCurrentProcess()` is a macro for the constant -1, not an export.
    let me = -1isize as *mut std::ffi::c_void;
    let ok = unsafe { GetProcessMemoryInfo(me, &mut c, c.cb) };
    let bytes = if ok != 0 { c.working_set as f64 } else { 0.0 };
    rv.set(v8::Number::new(scope, bytes).into());
}

#[cfg(unix)]
fn cb_rss(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let bytes = std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|s| {
            s.split_whitespace()
                .nth(1)
                .and_then(|f| f.parse::<f64>().ok())
        })
        .map(|pages| pages * 4096.0)
        .unwrap_or(0.0);
    rv.set(v8::Number::new(scope, bytes).into());
}

fn set_num(scope: &mut v8::PinScope, obj: v8::Local<v8::Object>, k: &str, v: f64) {
    if let Some(key) = v8::String::new(scope, k) {
        let val = v8::Number::new(scope, v);
        let _ = obj.set(scope, key.into(), val.into());
    }
}

// ---- process -------------------------------------------------------------

fn cb_exit(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let code: i32 = js_str(scope, a.get(0)).parse().unwrap_or(0);
    job().exit_code.set(Some(code));
    // The status the process ends with, next to the signal that stops it: raw
    // mode exits with this (`process.exit(7)` is status 7, Node's answer).
    PROCESS_EXIT.store(code, std::sync::atomic::Ordering::SeqCst);
    throw_code(scope, "internal", "process.exit");
}

fn cb_argv(
    _scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let s = serde_json::to_string(&job().argv).unwrap_or_else(|_| "[]".into());
    rv.set(v8::String::new(_scope, &s).unwrap().into());
}

fn cb_env_keys(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    // A wildcard grants every name the host holds, so the object process.env
    // builds from this list has the values a test would look for.
    // The wildcard travels to the prelude as a trailing "*" entry: the proxy
    // there needs to know that a name it was not given is still allowed (it
    // answers undefined, as Node does), rather than denied.
    let wild = j.allow_env.iter().any(|e| e == "*");
    let mut names: Vec<&str> = if wild {
        j.env.keys().map(|k| k.as_str()).collect()
    } else {
        j.allow_env.iter().map(|k| k.as_str()).collect()
    };
    if wild {
        names.push("*");
    }
    let arr = v8::Array::new(scope, names.len() as i32);
    for (i, k) in names.iter().enumerate() {
        if let Some(s) = v8::String::new(scope, k) {
            let _ = arr.set_index(scope, i as u32, s.into());
        }
    }
    rv.set(arr.into());
}

fn cb_env_get(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let k = arg(scope, &a, 0);
    let j = job();
    if !j.allow_env_key(&k) {
        deny(scope, &j.denied("env", &k));
        return;
    }
    match j.env.get(&k) {
        Some(v) => {
            if let Some(s) = v8::String::new(scope, v) {
                rv.set(s.into());
            }
        }
        None => rv.set(v8::undefined(scope).into()),
    }
}

fn cb_cwd(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let s = job().cwd.to_string_lossy().to_string();
    if let Some(v) = v8::String::new(scope, &s) {
        rv.set(v.into());
    }
}

/// `process.execPath` — the image this job is running. It is a call and not a
/// value read at load because the startup snapshot is built by one copy of the
/// binary and the job runs another: a path frozen into the snapshot would name
/// the build's file, not the job's.
fn cb_exec_path(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let s = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    if let Some(v) = v8::String::new(scope, &s) {
        rv.set(v.into());
    }
}

// Node names the platform win32 on Windows; a runtime that answers "windows"
// would make every `process.platform === 'win32'` check in the wild fail.
#[cfg(windows)]
pub(crate) const PLATFORM: &str = "win32";
#[cfg(not(windows))]
pub(crate) const PLATFORM: &str = "linux";

/// The Node API level this runtime answers as: `process.version` says it, and
/// `process.report.getReport().header.nodejsVersion` has to say the same thing,
/// because a package comparing the two is asking about one runtime.
pub(crate) const NODE_VERSION: &str = "22.22.1";

fn cb_platform(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    rv.set(v8::String::new(scope, PLATFORM).unwrap().into());
}

fn cb_versions(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let v8v = v8::V8::get_version();
    let s = format!(
        "{{\"node\":\"{}\",\"aetox\":\"0.1.0\",\"v8\":\"{}\"}}",
        NODE_VERSION, v8v
    );
    rv.set(v8::String::new(scope, &s).unwrap().into());
}

// ---- fs ------------------------------------------------------------------

/// An fs failure carrying the fields Node's carry: `code` ('ENOENT'), `errno`,
/// `syscall` and `path`. A caller that tries a path and falls through — Vite
/// probes `src/tsconfig.json`, `x.js`, `x.ts` for every import — decides on
/// `e.code === 'ENOENT'`, so a generic 'error' turns a normal miss into a fatal
/// one. The sentence is Node's too: `ENOENT: no such file or directory, stat '…'`.
/// The code, errno and phrase Node prints for an `io::Error`. One table, so a
/// thrown error and an error that arrives on the io queue cannot disagree about
/// what went wrong.
pub fn fs_code(e: &std::io::Error) -> (&'static str, i32, &'static str) {
    use std::io::ErrorKind::*;
    if e.raw_os_error() == Some(BAD_FD) {
        return ("EBADF", -4083, "bad file descriptor");
    }
    match e.kind() {
        // ERROR_ACCESS_DENIED, which libuv calls this and not EACCES.
        PermissionDenied if cfg!(windows) && e.raw_os_error() == Some(5) => ("EPERM", -4048, "operation not permitted"),
        DirectoryNotEmpty => ("ENOTEMPTY", -4051, "directory not empty"),
        CrossesDevices => ("EXDEV", -4037, "cross-device link not permitted"),
        NotFound => ("ENOENT", -4058, "no such file or directory"),
        PermissionDenied => ("EACCES", -4092, "permission denied"),
        AlreadyExists => ("EEXIST", -4075, "file already exists"),
        InvalidInput => ("EINVAL", -4071, "invalid argument"),
        IsADirectory => ("EISDIR", -4068, "illegal operation on a directory"),
        NotADirectory => ("ENOTDIR", -4059, "not a directory"),
        _ => ("EIO", -4094, "i/o error"),
    }
}

pub fn throw_fs(
    scope: &mut v8::PinScope,
    syscall: &str,
    p: &std::path::Path,
    e: &std::io::Error,
) {
    let (code, errno, what) = fs_code(e);
    let msg = format!("{}: {}, {} '{}'", code, what, syscall, p.display());
    throw_fs_as(scope, syscall, p, code, errno, &msg);
}

/// The fields of a Node fs error on an error whose sentence is already made.
fn throw_fs_as(
    scope: &mut v8::PinScope,
    syscall: &str,
    p: &std::path::Path,
    code: &str,
    errno: i32,
    msg: &str,
) {
    let Some(m) = v8::String::new(scope, msg) else { return };
    let err = v8::Exception::error(scope, m);
    if let Ok(obj) = v8::Local::<v8::Object>::try_from(err) {
        let pairs: [(&str, v8::Local<v8::Value>); 4] = [
            ("code", v8::String::new(scope, code).unwrap().into()),
            ("errno", v8::Number::new(scope, errno as f64).into()),
            ("syscall", v8::String::new(scope, syscall).unwrap().into()),
            (
                "path",
                v8::String::new(scope, &p.display().to_string()).unwrap().into(),
            ),
        ];
        for (k, v) in pairs {
            if let Some(key) = v8::String::new(scope, k) {
                let _ = obj.set(scope, key.into(), v);
            }
        }
    }
    scope.throw_exception(err);
}

/// The path as typed (for messages) and its real form (for the decision).
/// The grant is checked on the real form; the opener then proves the handle
/// is that same file, so a link swapped in between is refused, not followed.
fn fs_path(
    scope: &mut v8::PinScope,
    a: &v8::FunctionCallbackArguments,
) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    let j = job();
    let raw = arg(scope, a, 0);
    let disp = j.resolve_path(&raw);
    let Some(real) = crate::host::real_path_cached(&disp) else {
        let msg = j.denied("fs", &disp.display().to_string());
        throw_code(scope, &msg, &msg);
        return None;
    };
    if !j.allow_real(&real) {
        let msg = j.denied("fs", &disp.display().to_string());
        throw_code(scope, &msg, &msg);
        return None;
    }
    Some((disp, real))
}

/// The same gate, for a call that only *looks*: `stat`, `lstat`, `readdir`.
///
/// A path outside the grant answers the way Node answers a path that is not
/// there — `ENOENT`, a normal miss — instead of the named refusal a read gets.
/// The difference is not cosmetic: every package that walks *up* from a file to
/// find a config (Vite's tsconfig lookup, and so every build of a project with
/// a `vite.config.ts`) probes `D:\tsconfig.json` and treats ENOENT as "keep
/// walking", while it treats any other error as fatal. The refusal still names
/// itself where it must: `readFile`, `writeFile`, `open`, `rename`, `rm` and
/// `mkdir` outside the grant are denials, not misses.
fn fs_path_probe(
    scope: &mut v8::PinScope,
    a: &v8::FunctionCallbackArguments,
) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    let j = job();
    let raw = arg(scope, a, 0);
    let disp = j.resolve_path(&raw);
    let real = crate::host::real_path_cached(&disp);
    match real {
        Some(real) if j.allow_real(&real) => Some((disp, real)),
        _ => {
            j.note_refused(&disp);
            throw_code(
                scope,
                "ENOENT",
                &format!("ENOENT: no such file or directory, stat '{}'", disp.display()),
            );
            None
        }
    }
}

#[cfg(unix)]
fn same_file(f: &std::fs::File, real: &std::path::Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (f.metadata(), std::fs::metadata(real)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

#[cfg(windows)]
fn same_file(f: &std::fs::File, real: &std::path::Path) -> bool {
    use std::os::windows::io::AsRawHandle;
    let Ok(other) = std::fs::File::open(real) else {
        return false;
    };
    match (file_id(f.as_raw_handle()), file_id(other.as_raw_handle())) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// Whether the handle we opened is the file the grant was checked against.
///
/// This started as "open the real path a second time and compare file ids",
/// which made every read two opens (measured: `readFileSync` 818 ms against
/// node's 420 ms for 5992 files). The handle already knows its own final path,
/// so ask it: one query, no open. The id comparison stays as the fallback for
/// the cases the kernel will not answer in a 512-unit buffer.
#[cfg(windows)]
fn opened_is(f: &std::fs::File, real: &std::path::Path) -> bool {
    use std::os::windows::io::AsRawHandle;
    extern "system" {
        fn GetFinalPathNameByHandleW(
            h: *mut std::ffi::c_void,
            buf: *mut u16,
            len: u32,
            flags: u32,
        ) -> u32;
    }
    let mut buf = [0u16; 512];
    let n = unsafe {
        GetFinalPathNameByHandleW(f.as_raw_handle(), buf.as_mut_ptr(), buf.len() as u32, 0)
    } as usize;
    if n == 0 || n >= buf.len() {
        return same_file(f, real);
    }
    // Both sides come from the kernel, but one is `\\?\D:\…` and the other is
    // canonicalize's `\\?\D:\…`: strip the verbatim prefix and fold case, no
    // more. A mismatch is the refusal this check exists for.
    fn bare(p: &str) -> &str {
        for prefix in ["\\\\?\\UNC\\", "\\\\?\\"] {
            if let Some(rest) = p.strip_prefix(prefix) {
                return rest;
            }
        }
        p
    }
    let got = String::from_utf16_lossy(&buf[..n]);
    let want = real.to_string_lossy();
    bare(&got).eq_ignore_ascii_case(bare(&want))
}

#[cfg(unix)]
fn opened_is(f: &std::fs::File, real: &std::path::Path) -> bool {
    // `fstat` plus one `stat` on a system where both are ~1 µs: the second open
    // was the expensive part on Windows, and there is none here to remove.
    same_file(f, real)
}

/// (volume serial, file index, number of names) of an open handle. std exposes these only
/// behind the unstable `windows_by_handle` feature, so ask the kernel.
#[cfg(windows)]
pub fn file_id(handle: *mut std::ffi::c_void) -> Option<(u32, u64, u32)> {
    #[repr(C)]
    struct Info {
        attributes: u32,
        creation: [u32; 2],
        access: [u32; 2],
        write: [u32; 2],
        volume: u32,
        size_high: u32,
        size_low: u32,
        links: u32,
        index_high: u32,
        index_low: u32,
    }
    extern "system" {
        fn GetFileInformationByHandle(h: *mut std::ffi::c_void, out: *mut Info) -> i32;
    }
    let mut out = std::mem::MaybeUninit::<Info>::uninit();
    let ok = unsafe { GetFileInformationByHandle(handle, out.as_mut_ptr()) };
    if ok == 0 {
        return None;
    }
    let o = unsafe { out.assume_init() };
    Some((o.volume, ((o.index_high as u64) << 32) | o.index_low as u64, o.links))
}

fn cb_read_file(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let disp = j.resolve_path(&arg(scope, &a, 0));
    // Open the *resolved* path. The typed one may be a link, and following it
    // at the open would be a second resolution after the grant was checked;
    // opening the target directly is both the safe answer and the fast one
    // (the after-open proof this replaces cost 18 µs per read).
    let Some(real) = crate::host::real_for_read(&disp) else {
        let msg = j.denied("fs", &disp.display().to_string());
        throw_code(scope, &msg, &msg);
        return;
    };
    if !j.allow_real(&real) {
        let msg = j.denied("fs", &disp.display().to_string());
        throw_code(scope, &msg, &msg);
        return;
    }
    let mut f = match std::fs::File::open(&real) {
        Ok(f) => f,
        // Windows calls a folder that is opened as a file a denied access.
        Err(_) if real.is_dir() => {
            throw_fs(scope, "read", &disp, &std::io::Error::from(std::io::ErrorKind::IsADirectory));
            return;
        }
        Err(e) => {
            throw_fs(scope, "open", &disp, &e);
            return;
        }
    };
    let mut bytes = Vec::new();
    if let Err(e) = f.read_to_end(&mut bytes) {
        throw_fs(scope, "read", &disp, &e);
        return;
    }
    let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
    let ab = v8::ArrayBuffer::with_backing_store(scope, &store);
    rv.set(ab.into());
}

/// The bytes of a buffer handed over as `(arrayBuffer, byteOffset, byteLength)`,
/// decoded as UTF-8 with U+FFFD where the input is not valid — which is what
/// Node's `Buffer.toString('utf8')` does.
///
/// The JS decoder this replaces built its answer one `+=` per code point (a
/// 18 MB file made an 18 M-piece rope) and threw `RangeError: Invalid code
/// point` on the first byte sequence that was not UTF-8: three binary assets in
/// the harness frontend. `from_utf8_lossy` is both the correct answer and one
/// call.
fn cb_decode_utf8(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let bytes = bytes_arg(scope, &a);
    let s = String::from_utf8_lossy(&bytes);
    if let Some(v) = v8::String::new(scope, &s) {
        rv.set(v.into());
    }
}

fn bytes_arg(scope: &mut v8::PinScope, a: &v8::FunctionCallbackArguments) -> Vec<u8> {
    if let Ok(ab) = v8::Local::<v8::ArrayBuffer>::try_from(a.get(0)) {
        let off = a.get(1).uint32_value(scope).unwrap_or(0) as usize;
        let len = a.get(2).uint32_value(scope).unwrap_or(0) as usize;
        let store = ab.get_backing_store();
        let total = store.len();
        if total == 0 {
            return Vec::new();
        }
        if let Some(data) = store.data() {
            let end = off.saturating_add(len).min(total);
            if off < end {
                // The store is alive for as long as `ab` is, and `ab` is a local
                // of the callback: no copy escapes past this read.
                let all = unsafe { std::slice::from_raw_parts(data.as_ptr() as *const u8, total) };
                return all[off..end].to_vec();
            }
        }
        return Vec::new();
    }
    raw_bytes(scope, a.get(0))
}

/// `writeFile` and `appendFile`: the whole file in one call, opened the way the
/// caller's `flag` says. The two differ only in the flag that stands when none
/// was given, and `prelude.js` fills that in.
///
/// Emptying the file is not left to the open: the handle first proves it is the
/// file the grant was checked on, so a link swapped in between costs nobody
/// their contents.
fn cb_write_file(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let Some((disp, real)) = fs_path(scope, &a) else { return };
    // Any write can move what a specifier resolves to, so the resolve cache's
    // generation advances before the write happens, not after it.
    crate::loader::fs_changed();
    let data = raw_bytes(scope, a.get(1));
    let opened = match open_flags(&arg(scope, &a, 2)) {
        Some(mut how) => {
            how.opts.truncate(false);
            how.opts.open(&real).map(|f| (f, how.truncate))
        }
        None => Err(std::io::ErrorKind::InvalidInput.into()),
    };
    let (mut f, truncate) = match opened {
        Ok(o) => o,
        Err(e) => {
            throw_fs(scope, "open", &disp, &e);
            return;
        }
    };
    if !opened_is(&f, &real) {
        let msg = j.denied("fs", &disp.display().to_string());
        throw_code(scope, &msg, &msg);
        return;
    }
    let emptied = if truncate { f.set_len(0) } else { Ok(()) };
    if let Err(e) = emptied.and_then(|_| f.write_all(&data)).map_err(write_err) {
        throw_fs(scope, "write", &disp, &e);
    }
}

fn cb_exists(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let p = j.resolve_path(&arg(scope, &a, 0));
    // `Path::exists()` was a second syscall on a path the gate had already
    // resolved, and it was `metadata` — the open-the-file one. One attribute
    // query answers both questions: is it allowed, and is it there.
    let ok = match crate::host::real_path_and_attr(&p) {
        (Some(real), attr) => {
            j.allow_real(&real)
                && attr.or_else(|| crate::host::attr_of(&p)).is_some()
        }
        _ => false,
    };
    rv.set(v8::Boolean::new(scope, ok).into());
}

/// `readdir` with the type of each entry, as a flat `[name, kind, …]` — the
/// directory enumeration already carries it (`DirEntry::file_type` on Windows
/// reads the data `FindNextFile` returned), while the old shape made the caller
/// stat every entry: one syscall per file for a walk that already had the
/// answer.
fn cb_readdir_types(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let Some((p, _)) = fs_path_probe(scope, &a) else { return };
    match std::fs::read_dir(&p) {
        Ok(rd) => {
            let mut flat: Vec<(String, &str)> = Vec::new();
            for e in rd.flatten() {
                let kind = match e.file_type() {
                    Ok(t) if t.is_dir() => "dir",
                    Ok(t) if t.is_symlink() => "link",
                    Ok(_) => "file",
                    Err(_) => "other",
                };
                flat.push((e.file_name().to_string_lossy().to_string(), kind));
            }
            flat.sort_by(|x, y| x.0.cmp(&y.0));
            let mut s = String::with_capacity(flat.len() * 16 + 2);
            s.push('[');
            for (i, (name, kind)) in flat.iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                s.push_str(&serde_json::to_string(name).unwrap_or_else(|_| "\"\"".into()));
                s.push_str(",\"");
                s.push_str(kind);
                s.push('"');
            }
            s.push(']');
            rv.set(v8::String::new(scope, &s).unwrap().into());
        }
        Err(e) => throw_fs(scope, "scandir", &p, &e),
    }
}

fn cb_readdir(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let Some((p, _)) = fs_path_probe(scope, &a) else { return };
    match std::fs::read_dir(&p) {
        Ok(rd) => {
            let mut names: Vec<String> = Vec::new();
            for e in rd.flatten() {
                names.push(e.file_name().to_string_lossy().to_string());
            }
            names.sort();
            let s = serde_json::to_string(&names).unwrap_or_else(|_| "[]".into());
            rv.set(v8::String::new(scope, &s).unwrap().into());
        }
        Err(e) => throw_fs(scope, "scandir", &p, &e),
    }
}

fn cb_stat(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let p = j.resolve_path(&arg(scope, &a, 0));
    // Resolving the real path and reading the file's state are one syscall
    // when the directory is already known: see `host::real_path_and_attr`.
    let (real, attr) = crate::host::real_path_and_attr(&p);
    let allowed = match &real {
        Some(real) => j.allow_real(real),
        None => false,
    };
    // Outside the grant answers like a missing file, which is what a resolver
    // walking up from a module expects (see `fs_path_probe`).
    let md = if allowed {
        attr.or_else(|| crate::host::attr_of(&p))
    } else {
        None
    };
    let Some(md) = md else {
        throw_code(
            scope,
            "ENOENT",
            &format!("ENOENT: no such file or directory, stat '{}'", p.display()),
        );
        return;
    };
    let s = format!(
        "{{\"size\":{},\"mode\":{},\"mtime\":{},\"type\":\"{}\"}}",
        md.len,
        md.mode,
        md.mtime_ms,
        if md.dir { "dir" } else { "file" }
    );
    rv.set(v8::String::new(scope, &s).unwrap().into());
}

fn mode_of(md: &std::fs::Metadata) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        md.permissions().mode()
    }
    #[cfg(not(unix))]
    {
        let _ = md;
        0o644
    }
}

fn cb_mkdir(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let Some((p, _)) = fs_path(scope, &a) else { return };
    crate::loader::fs_changed();
    let recursive = js_str(scope, a.get(1)) == "true";
    let r = if recursive {
        std::fs::create_dir_all(&p)
    } else {
        std::fs::create_dir(&p)
    };
    if let Err(e) = r {
        throw_fs(scope, "mkdir", &p, &e);
    }
}

fn cb_rm(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let Some((p, _)) = fs_path(scope, &a) else { return };
    crate::loader::fs_changed();
    let recursive = js_str(scope, a.get(1)) == "true";
    let force = js_str(scope, a.get(2)) == "true";
    let r = if p.is_dir() {
        if recursive {
            std::fs::remove_dir_all(&p)
        } else {
            std::fs::remove_dir(&p)
        }
    } else {
        std::fs::remove_file(&p)
    };
    if let Err(e) = r {
        if !(force && e.kind() == std::io::ErrorKind::NotFound) {
            throw_fs(scope, "unlink", &p, &e);
        }
    }
}

fn cb_rename(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let Some((from, _)) = fs_path(scope, &a) else { return };
    crate::loader::fs_changed();
    let j = job();
    let to = j.resolve_path(&arg(scope, &a, 1));
    if !j.allow_path(&to) {
        let msg = j.denied("fs", &to.display().to_string());
        throw_code(scope, &msg, &msg);
        return;
    }
    if let Err(e) = std::fs::rename(&from, &to) {
        throw_fs(scope, "rename", &from, &e);
    }
}

// ---- file descriptors ----------------------------------------------------
//
// `fs.open` and its companions. Node runs these on libuv's thread pool; here
// each call is a thread that does the blocking work and posts its answer on the
// io queue (`host.rs` `IoState`, drained in `module.rs` `pump`), so the job's
// thread is never held for the length of a read or a write. The `*Sync` form is
// the same code on the caller's own thread, which is what its name promises.
//
// The grant is checked once, at open, on the real path — and again on the real
// path of what was actually opened, because a link can be swapped in between
// the resolve and the open. An fd is a capability after that: every later
// operation on it stays inside the file the grant admitted. Deno and Bun draw
// the boundary in the same place; the alternative is re-resolving a path on
// every read, with a window between the check and the use.
//
// The table is keyed by job id, so a number one job holds means nothing to
// another — two jobs in one process (the `--host` loop, a worker) do not share
// a namespace, and `close_job_fds` empties one without touching the rest.

use crate::host::FdEntry;

struct FdTable {
    next: u32,
    by_job: std::collections::HashMap<u64, std::collections::HashMap<u32, Arc<FdEntry>>>,
}

fn fd_table() -> &'static std::sync::Mutex<FdTable> {
    static T: std::sync::OnceLock<std::sync::Mutex<FdTable>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        std::sync::Mutex::new(FdTable {
            // Node hands 0, 1 and 2 to the stdio streams; nothing here can
            // reach them, and `fs.fstatSync(1)` is a caller asking about stdout
            // rather than about a file this job opened.
            next: 3,
            by_job: std::collections::HashMap::new(),
        })
    })
}

fn fd_add(job_id: u64, e: Arc<FdEntry>) -> u32 {
    let mut t = fd_table().lock().unwrap_or_else(|x| x.into_inner());
    let n = t.next;
    t.next = t.next.wrapping_add(1).max(3);
    t.by_job.entry(job_id).or_default().insert(n, e);
    n
}

fn fd_get(job_id: u64, fd: u32) -> Option<Arc<FdEntry>> {
    let t = fd_table().lock().ok()?;
    t.by_job.get(&job_id).and_then(|m| m.get(&fd)).cloned()
}

fn fd_take(job_id: u64, fd: u32) -> Option<Arc<FdEntry>> {
    let mut t = fd_table().lock().ok()?;
    t.by_job.get_mut(&job_id).and_then(|m| m.remove(&fd))
}

/// Job end. Every descriptor this job left open closes with it: the next job in
/// this process starts empty, and a write still sitting in a handle is flushed
/// when that handle drops.
pub fn close_job_fds(job_id: u64) {
    if let Ok(mut t) = fd_table().lock() {
        t.by_job.remove(&job_id);
    }
}

/// One error, in the four fields `__aetoxIoEvent` rebuilds a Node-shaped error
/// from. The queue carries bytes, and NUL is the one byte a path and a message
/// cannot contain.
fn fs_err_data(code: &str, syscall: &str, path: &str, msg: &str) -> Vec<u8> {
    format!("{}\0{}\0{}\0{}", code, syscall, path, msg).into_bytes()
}

fn fs_err_of(syscall: &str, p: &std::path::Path, e: &std::io::Error) -> Vec<u8> {
    let (code, _, what) = fs_code(e);
    let msg = format!("{}: {}, {} '{}'", code, what, syscall, p.display());
    fs_err_data(code, syscall, &p.display().to_string(), &msg)
}

/// What a flag asks of an open: the options themselves, and the three facts a
/// caller needs that `OpenOptions` does not give back.
struct OpenFlags {
    opts: std::fs::OpenOptions,
    writable: bool,
    append: bool,
    truncate: bool,
}

/// The `O_*` bits of this system, the numbers `fs.constants` gives a script
/// (`prelude.js`) and so the ones that come back as a numeric flag.
#[cfg(windows)]
mod oflag {
    pub const CREAT: i32 = 0x100;
    pub const EXCL: i32 = 0x400;
    pub const TRUNC: i32 = 0x200;
    pub const APPEND: i32 = 0x8;
}
#[cfg(target_os = "macos")]
mod oflag {
    pub const CREAT: i32 = 0x200;
    pub const EXCL: i32 = 0x800;
    pub const TRUNC: i32 = 0x400;
    pub const APPEND: i32 = 0x8;
}
#[cfg(not(any(windows, target_os = "macos")))]
mod oflag {
    pub const CREAT: i32 = 0o100;
    pub const EXCL: i32 = 0o200;
    pub const TRUNC: i32 = 0o1000;
    pub const APPEND: i32 = 0o2000;
}

/// A Node flag, by name (`wx`) or as the number `O_CREAT | O_EXCL | O_WRONLY`
/// makes. The names are exactly the ones `fs.open` documents; anything else is
/// `EINVAL`.
fn open_flags(flags: &str) -> Option<OpenFlags> {
    use oflag::*;
    const RDONLY: i32 = 0;
    const WRONLY: i32 = 1;
    const RDWR: i32 = 2;
    let bits = match flags {
        "r" | "rs" | "sr" => RDONLY,
        "r+" | "rs+" | "sr+" => RDWR,
        "w" => WRONLY | CREAT | TRUNC,
        "wx" | "xw" => WRONLY | CREAT | TRUNC | EXCL,
        "w+" => RDWR | CREAT | TRUNC,
        "wx+" | "xw+" => RDWR | CREAT | TRUNC | EXCL,
        "a" | "as" | "sa" => WRONLY | CREAT | APPEND,
        "ax" | "xa" => WRONLY | CREAT | APPEND | EXCL,
        "a+" | "as+" | "sa+" => RDWR | CREAT | APPEND,
        "ax+" | "xa+" => RDWR | CREAT | APPEND | EXCL,
        n => n.parse().ok().filter(|b| *b >= 0)?,
    };
    let access = bits & 3;
    let writable = access == WRONLY || access == RDWR;
    let append = writable && bits & APPEND != 0;
    let truncate = bits & TRUNC != 0;
    let mut opts = std::fs::OpenOptions::new();
    opts.read(access == RDONLY || access == RDWR)
        .write(writable && !append)
        .append(append)
        .truncate(truncate)
        .create(bits & CREAT != 0)
        // O_EXCL says something only beside O_CREAT.
        .create_new(bits & CREAT != 0 && bits & EXCL != 0);
    Some(OpenFlags {
        opts,
        writable,
        append,
        truncate,
    })
}

/// A write on a handle that was opened to read. Windows calls it "access
/// denied", the words it also has for a file the user may not touch; libuv
/// answers EBADF there, as every other system does by itself.
fn write_err(e: std::io::Error) -> std::io::Error {
    #[cfg(windows)]
    if e.raw_os_error() == Some(5) {
        return std::io::Error::from_raw_os_error(BAD_FD);
    }
    e
}

/// ERROR_INVALID_HANDLE on Windows, EBADF elsewhere.
const BAD_FD: i32 = if cfg!(windows) { 6 } else { 9 };

/// What an `open` is for, decided on the job's thread before any work starts: a
/// path that exists (and its real form, for the after-open proof), or one about
/// to be created — whose grant is the directory it lands in.
enum OpenTarget {
    Existing(std::path::PathBuf, std::path::PathBuf),
    Create(std::path::PathBuf),
}

fn open_resolve(raw: &str) -> Result<OpenTarget, String> {
    let j = job();
    let disp = j.resolve_path(raw);
    match crate::host::real_path_cached(&disp) {
        Some(real) => {
            if j.allow_real(&real) {
                Ok(OpenTarget::Existing(disp, real))
            } else {
                Err(j.denied("fs", &disp.display().to_string()))
            }
        }
        None => {
            // Not there yet: `create` is what makes a job able to write a file
            // that does not exist, and the directory it lands in is the grant.
            let parent = disp.parent().unwrap_or(&disp);
            match crate::host::real_path_cached(parent) {
                Some(rp) => {
                    let target = match disp.file_name() {
                        Some(n) => rp.join(n),
                        None => rp.clone(),
                    };
                    if j.allow_real(&target) {
                        Ok(OpenTarget::Create(disp))
                    } else {
                        Err(j.denied("fs", &disp.display().to_string()))
                    }
                }
                None => Err(j.denied("fs", &disp.display().to_string())),
            }
        }
    }
}

fn under(roots: &[std::path::PathBuf], p: &std::path::Path) -> bool {
    roots.iter().any(|a| p == a || p.starts_with(a))
}

/// The code, the errno and the sentence of an `open` that failed.
type FdErr = (&'static str, i32, String);

/// Open one descriptor, on whichever thread called this: it reaches for the job
/// only through `gate`, which the caller has already done on the job's own
/// thread (a thread doing IO must not touch `job()`).
fn fd_open_at(
    target: OpenTarget,
    flags: &str,
    job_id: u64,
    roots: &[std::path::PathBuf],
) -> Result<u32, FdErr> {
    let (disp, real) = match target {
        OpenTarget::Existing(d, r) => (d, Some(r)),
        OpenTarget::Create(d) => (d, None),
    };
    let Some(how) = open_flags(flags) else {
        let msg = format!("EINVAL: invalid argument, open '{}'", disp.display());
        return Err(("EINVAL", -4071, msg));
    };
    // The resolved path, not the typed one: see `cb_read_file`.
    let at = real.as_deref().unwrap_or(&disp);
    let f = match how.opts.open(at) {
        Ok(f) => f,
        Err(e) => {
            let (code, errno, what) = fs_code(&e);
            let msg = format!("{}: {}, open '{}'", code, what, disp.display());
            return Err((code, errno, msg));
        }
    };
    // Only a write can move what a specifier resolves to. This used to fire on
    // every open, read or write, and each one dropped the whole real-path
    // cache: `fs.openSync` measured 294 µs against node's 43 µs because of it.
    if how.writable {
        crate::loader::fs_changed();
    }
    match real {
        Some(real) => {
            if how.writable && !same_file(&f, &real) {
                let msg = format!(
                    "denied: fs {} (the path is a link to a file outside the grant)",
                    disp.display()
                );
                return Err(("EACCES", -4092, msg));
            }
        }
        None => {
            // Just created: what is really there now must still be inside the
            // grant. This is the link-swapped-in case caught after the fact.
            let after = crate::host::real_path(&disp);
            let ok = match after {
                Some(a) if under(roots, &a) => true,
                _ => {
                    let _ = std::fs::remove_file(&disp);
                    false
                }
            };
            if !ok {
                let msg = format!(
                    "denied: fs {} (the path led outside the grant)",
                    disp.display()
                );
                return Err(("EACCES", -4092, msg));
            }
        }
    }
    let fd = fd_add(
        job_id,
        Arc::new(FdEntry {
            file: f,
            pos: std::sync::Mutex::new(0),
            path: disp,
            append: how.append,
        }),
    );
    Ok(fd)
}

/// One positional read. `pos < 0` means "where this descriptor is", which is
/// the cursor kept in `FdEntry`; every access is positional, so two reads in
/// flight never move each other's offset.
fn fd_read(e: &FdEntry, len: usize, pos: i64) -> std::io::Result<Vec<u8>> {
    let mut buf = vec![0u8; len.max(1)];
    let at = if pos < 0 {
        *e.pos.lock().unwrap_or_else(|x| x.into_inner())
    } else {
        pos as u64
    };
    let n = pread(&e.file, &mut buf, at)?;
    buf.truncate(n);
    if pos < 0 {
        if let Ok(mut p) = e.pos.lock() {
            *p = at + n as u64;
        }
    }
    Ok(buf)
}

/// One write, which may take several calls: a positional write on Windows may
/// move fewer bytes than it was given. An 'a' handle appends whatever position
/// the caller gave, which is what Node's append flag means.
fn fd_write(e: &FdEntry, data: &[u8], pos: i64) -> std::io::Result<usize> {
    if e.append {
        use std::io::Write;
        let mut f = &e.file;
        f.write_all(data)?;
        if let Ok(mut p) = e.pos.lock() {
            *p = p.saturating_add(data.len() as u64);
        }
        return Ok(data.len());
    }
    let at = if pos < 0 {
        *e.pos.lock().unwrap_or_else(|x| x.into_inner())
    } else {
        pos as u64
    };
    let mut done = 0usize;
    while done < data.len() {
        match pwrite(&e.file, &data[done..], at + done as u64) {
            Ok(0) => break,
            Ok(n) => done += n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    if pos < 0 {
        if let Ok(mut p) = e.pos.lock() {
            *p = at + done as u64;
        }
    }
    Ok(done)
}

#[cfg(unix)]
fn pread(f: &std::fs::File, buf: &mut [u8], at: u64) -> std::io::Result<usize> {
    use std::os::unix::fs::FileExt;
    f.read_at(buf, at)
}

#[cfg(windows)]
fn pread(f: &std::fs::File, buf: &mut [u8], at: u64) -> std::io::Result<usize> {
    use std::os::windows::fs::FileExt;
    f.seek_read(buf, at)
}

#[cfg(unix)]
fn pwrite(f: &std::fs::File, buf: &[u8], at: u64) -> std::io::Result<usize> {
    use std::os::unix::fs::FileExt;
    f.write_at(buf, at)
}

#[cfg(windows)]
fn pwrite(f: &std::fs::File, buf: &[u8], at: u64) -> std::io::Result<usize> {
    use std::os::windows::fs::FileExt;
    f.seek_write(buf, at)
}

/// The shape `fs.stat` already answers with, from a descriptor.
fn fd_stat_json(e: &FdEntry) -> std::io::Result<String> {
    let md = e.file.metadata()?;
    let kind = if md.is_dir() { "dir" } else { "file" };
    let mtime = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0);
    Ok(format!(
        "{{\"size\":{},\"mode\":{},\"mtime\":{},\"type\":\"{}\"}}",
        md.len(),
        mode_of(&md),
        mtime,
        kind
    ))
}

fn int_arg(scope: &v8::PinScope, a: &v8::FunctionCallbackArguments, i: i32) -> i64 {
    js_str(scope, a.get(i)).trim().parse::<i64>().unwrap_or(-1)
}

// ---- the sync half -------------------------------------------------------

fn cb_fs_open_sync(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let job_id = j.id;
    let roots = j.allow_fs.clone();
    let raw = arg(scope, &a, 0);
    let mut flags = arg(scope, &a, 1);
    if flags.is_empty() {
        flags = "r".to_string();
    }
    let target = match open_resolve(&raw) {
        Ok(t) => t,
        Err(msg) => {
            throw_code(scope, "EACCES", &msg);
            return;
        }
    };
    match fd_open_at(target, &flags, job_id, &roots) {
        Ok(fd) => rv.set(v8::Number::new(scope, fd as f64).into()),
        Err((code, errno, msg)) => throw_fs_as(scope, "open", &j.resolve_path(&raw), code, errno, &msg),
    }
}

/// `fsync`/`fdatasync`: `sync_all` flushes the file, `sync_data` the bytes
/// alone. One callback for both because the difference is one flag.
fn cb_fs_fdatasync_sync(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let fd = int_arg(scope, &a, 0) as u32;
    let full = a.get(1).boolean_value(scope);
    let Some(e) = fd_get(j.id, fd) else {
        throw_code(scope, "EBADF", "EBADF: bad file descriptor, fsync");
        return;
    };
    let r = if full { e.file.sync_all() } else { e.file.sync_data() };
    if let Err(err) = r {
        throw_fs(scope, "fsync", &e.path, &err);
    }
}

fn cb_fs_ftruncate_sync(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let fd = int_arg(scope, &a, 0) as u32;
    let len = int_arg(scope, &a, 1).max(0) as u64;
    let Some(e) = fd_get(j.id, fd) else {
        throw_code(scope, "EBADF", "EBADF: bad file descriptor, ftruncate");
        return;
    };
    if let Err(err) = e.file.set_len(len) {
        throw_fs(scope, "ftruncate", &e.path, &err);
    }
}

/// `fchmod`. On Windows Node's own fchmod does nothing (a file's mode is not a
/// concept the filesystem keeps), so this one does nothing there too; on unix it
/// is the descriptor's `set_permissions`.
fn cb_fs_fchmod_sync(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let fd = int_arg(scope, &a, 0) as u32;
    let mode = int_arg(scope, &a, 1) as u32;
    let Some(e) = fd_get(j.id, fd) else {
        throw_code(scope, "EBADF", "EBADF: bad file descriptor, fchmod");
        return;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(err) = e.file.set_permissions(std::fs::Permissions::from_mode(mode)) {
            throw_fs(scope, "fchmod", &e.path, &err);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (mode, &e);
    }
}

fn cb_fs_read_sync(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let fd = int_arg(scope, &a, 0) as u32;
    let len = int_arg(scope, &a, 1).clamp(1, 64 * 1024 * 1024) as usize;
    let pos = int_arg(scope, &a, 2);
    let Some(e) = fd_get(j.id, fd) else {
        throw_code(scope, "EBADF", "EBADF: bad file descriptor, read");
        return;
    };
    match fd_read(&e, len, pos) {
        Ok(v) => rv.set(ab_of(scope, v).into()),
        Err(err) => throw_fs(scope, "read", &e.path, &err),
    }
}

fn cb_fs_write_sync(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let fd = int_arg(scope, &a, 0) as u32;
    let data = raw_bytes(scope, a.get(1));
    let pos = int_arg(scope, &a, 2);
    let Some(e) = fd_get(j.id, fd) else {
        throw_code(scope, "EBADF", "EBADF: bad file descriptor, write");
        return;
    };
    match fd_write(&e, &data, pos).map_err(write_err) {
        Ok(n) => rv.set(v8::Number::new(scope, n as f64).into()),
        Err(err) => throw_fs(scope, "write", &e.path, &err),
    }
}

fn cb_fs_close_sync(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let fd = int_arg(scope, &a, 0) as u32;
    if fd_take(j.id, fd).is_none() {
        throw_code(scope, "EBADF", "EBADF: bad file descriptor, close");
    }
}

fn cb_fs_fstat_sync(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let fd = int_arg(scope, &a, 0) as u32;
    let Some(e) = fd_get(j.id, fd) else {
        throw_code(scope, "EBADF", "EBADF: bad file descriptor, fstat");
        return;
    };
    match fd_stat_json(&e) {
        Ok(s) => rv.set(v8::String::new(scope, &s).unwrap().into()),
        Err(err) => throw_fs(scope, "fstat", &e.path, &err),
    }
}

// ---- the asynchronous half ----------------------------------------------
//
// Each of these returns the operation's id at once and answers later on the io
// queue. One event per operation, and the kind is the shape: `open` carries the
// fd, `data` the bytes, `write` the count, `close` nothing, `stat` the JSON
// `fs.stat` returns, `error` the four fields of an fs error.

fn cb_fs_open_async(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let st = j.io.clone();
    let id = st.new_id();
    rv.set(v8::Number::new(scope, id as f64).into());
    let job_id = j.id;
    let roots = j.allow_fs.clone();
    let raw = arg(scope, &a, 0);
    let mut flags = arg(scope, &a, 1);
    if flags.is_empty() {
        flags = "r".to_string();
    }
    let disp = j.resolve_path(&raw);
    let target = match open_resolve(&raw) {
        Ok(t) => t,
        Err(msg) => {
            st.push(id, "error", fs_err_data("EACCES", "open", &disp.display().to_string(), &msg));
            return;
        }
    };
    st.opened();
    let st2 = st.clone();
    std::thread::spawn(move || {
        match fd_open_at(target, &flags, job_id, &roots) {
            Ok(fd) => st2.push(id, "open", fd.to_string().into_bytes()),
            Err((code, _, msg)) => {
                let path = disp.display().to_string();
                st2.push(id, "error", fs_err_data(code, "open", &path, &msg));
            }
        }
        st2.closed();
    });
}

fn cb_fs_read_async(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let st = j.io.clone();
    let id = st.new_id();
    rv.set(v8::Number::new(scope, id as f64).into());
    let fd = int_arg(scope, &a, 0) as u32;
    let len = int_arg(scope, &a, 1).clamp(1, 64 * 1024 * 1024) as usize;
    let pos = int_arg(scope, &a, 2);
    let Some(e) = fd_get(j.id, fd) else {
        st.push(id, "error", fs_err_data("EBADF", "read", "", "EBADF: bad file descriptor, read"));
        return;
    };
    st.opened();
    let st2 = st.clone();
    std::thread::spawn(move || {
        match fd_read(&e, len, pos) {
            Ok(v) => st2.push(id, "data", v),
            Err(err) => st2.push(id, "error", fs_err_of("read", &e.path, &err)),
        }
        st2.closed();
    });
}

fn cb_fs_write_async(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let st = j.io.clone();
    let id = st.new_id();
    rv.set(v8::Number::new(scope, id as f64).into());
    let fd = int_arg(scope, &a, 0) as u32;
    let data = raw_bytes(scope, a.get(1));
    let pos = int_arg(scope, &a, 2);
    let Some(e) = fd_get(j.id, fd) else {
        st.push(id, "error", fs_err_data("EBADF", "write", "", "EBADF: bad file descriptor, write"));
        return;
    };
    st.opened();
    let st2 = st.clone();
    std::thread::spawn(move || {
        match fd_write(&e, &data, pos).map_err(write_err) {
            Ok(n) => st2.push(id, "write", n.to_string().into_bytes()),
            Err(err) => st2.push(id, "error", fs_err_of("write", &e.path, &err)),
        }
        st2.closed();
    });
}

fn cb_fs_close_async(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let st = j.io.clone();
    let id = st.new_id();
    rv.set(v8::Number::new(scope, id as f64).into());
    let fd = int_arg(scope, &a, 0) as u32;
    // Closing is a table removal rather than a syscall: the handle itself closes
    // when the last reference drops, which is when this entry leaves the map.
    if fd_take(j.id, fd).is_some() {
        st.push(id, "close", Vec::new());
    } else {
        st.push(id, "error", fs_err_data("EBADF", "close", "", "EBADF: bad file descriptor, close"));
    }
}

fn cb_fs_fstat_async(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let st = j.io.clone();
    let id = st.new_id();
    rv.set(v8::Number::new(scope, id as f64).into());
    let fd = int_arg(scope, &a, 0) as u32;
    let Some(e) = fd_get(j.id, fd) else {
        st.push(id, "error", fs_err_data("EBADF", "fstat", "", "EBADF: bad file descriptor, fstat"));
        return;
    };
    st.opened();
    let st2 = st.clone();
    std::thread::spawn(move || {
        match fd_stat_json(&e) {
            Ok(s) => st2.push(id, "stat", s.into_bytes()),
            Err(err) => st2.push(id, "error", fs_err_of("fstat", &e.path, &err)),
        }
        st2.closed();
    });
}

// ---- hashes --------------------------------------------------------------
//
// `crypto.createHash` and `crypto.hash` — the one-shot form Node 20 added, and
// the one Vite calls for every filename hash it makes (`getHash` in
// vite/dist/node). The SHA family comes from `ring`, which rustls already links
// (`ring` is named in Cargo.toml for exactly this), and MD5 — which `ring`
// deliberately does not ship, for signing reasons rather than soundness ones —
// is `mod md5` below: the one algorithm here that is written out.
//
// An algorithm that is neither is refused *when the hasher is made*, with
// Node's own code (`ERR_OSSL_EVP_UNSUPPORTED`), because rollup's hash fallback
// is a try/catch chain (md4 → sha256) and a caller that probes `getHashes()`
// must get the truth. Refusing later, on the first update, would leave that
// chain with a half-made object instead of a throw it can catch.

fn hash_algo(name: &str) -> Option<&'static ring::digest::Algorithm> {
    let n = name.to_ascii_lowercase().replace(['-', '_'], "");
    Some(match n.as_str() {
        "sha1" => &ring::digest::SHA1_FOR_LEGACY_USE_ONLY,
        "sha256" => &ring::digest::SHA256,
        "sha384" => &ring::digest::SHA384,
        "sha512" => &ring::digest::SHA512,
        "sha512256" => &ring::digest::SHA512_256,
        _ => return None,
    })
}

enum Hasher {
    Ring(ring::digest::Context),
    Md5(md5::Md5),
}

impl Hasher {
    fn update(&mut self, d: &[u8]) {
        match self {
            Hasher::Ring(c) => c.update(d),
            Hasher::Md5(m) => m.update(d),
        }
    }
    fn finish(self) -> Vec<u8> {
        match self {
            Hasher::Ring(c) => c.finish().as_ref().to_vec(),
            Hasher::Md5(m) => m.finish().to_vec(),
        }
    }
}

fn hashers() -> &'static std::sync::Mutex<std::collections::HashMap<u32, Hasher>> {
    static H: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<u32, Hasher>>> =
        std::sync::OnceLock::new();
    H.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

static HASH_NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

fn ab_of<'s>(scope: &mut v8::PinScope<'s, '_>, bytes: Vec<u8>) -> v8::Local<'s, v8::ArrayBuffer> {
    let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
    v8::ArrayBuffer::with_backing_store(scope, &store)
}

/// `hashNew(algorithm)` → a handle, or 0 for an algorithm this runtime has not.
fn cb_hash_new(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let name = arg(scope, &a, 0);
    let h = if let Some(alg) = hash_algo(&name) {
        Hasher::Ring(ring::digest::Context::new(alg))
    } else if name.eq_ignore_ascii_case("md5") {
        Hasher::Md5(md5::Md5::new())
    } else {
        rv.set(v8::Number::new(scope, 0.0).into());
        return;
    };
    let id = HASH_NEXT.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut m) = hashers().lock() {
        m.insert(id, h);
    }
    rv.set(v8::Number::new(scope, id as f64).into());
}

/// `hashUpdate(id, latin1Bytes)` — the bytes already the caller's, one per
/// character, as every other binary crossing on this bridge is.
fn cb_hash_update(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = js_str(scope, a.get(0)).parse::<u32>().unwrap_or(0);
    let data = raw_bytes(scope, a.get(1));
    if let Ok(mut m) = hashers().lock() {
        if let Some(h) = m.get_mut(&id) {
            h.update(&data);
        }
    }
}

/// `hashDigest(id)` → the digest bytes, and the handle is spent: Node's `digest`
/// may be called once and a second call throws, so the entry goes here rather
/// than being left to be called twice into the same context.
fn cb_hash_digest(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = js_str(scope, a.get(0)).parse::<u32>().unwrap_or(0);
    let h = hashers().lock().ok().and_then(|mut m| m.remove(&id));
    let out = match h {
        Some(h) => h.finish(),
        None => Vec::new(),
    };
    rv.set(ab_of(scope, out).into());
}

/// `hashCopy(id)` — the state so far, copied. `hash.copy()` in Node exists so a
/// caller can try a suffix and throw it away; without it a hasher is a
/// single-use handle and a package that probes one breaks for a reason that has
/// nothing to do with the digest.
fn cb_hash_copy(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = js_str(scope, a.get(0)).parse::<u32>().unwrap_or(0);
    let new_id = HASH_NEXT.fetch_add(1, Ordering::SeqCst);
    let mut ok = false;
    if let Ok(mut m) = hashers().lock() {
        let copy = m.get(&id).map(|h| match h {
            Hasher::Ring(c) => Hasher::Ring(c.clone()),
            Hasher::Md5(m) => Hasher::Md5(m.clone()),
        });
        if let Some(c) = copy {
            m.insert(new_id, c);
            ok = true;
        }
    }
    rv.set(v8::Number::new(scope, if ok { new_id as f64 } else { 0.0 }).into());
}

/// MD5 (RFC 1321). Written out because `ring` ships no unkeyed MD5: it exists
/// here for the same reason Node keeps it, that a package asks for it, and the
/// prelude's `getHashes()` lists it so a caller can see it is there.
mod md5 {
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];

    #[derive(Clone)]
    pub struct Md5 {
        state: [u32; 4],
        len: u64,
        buf: [u8; 64],
        fill: usize,
    }

    impl Md5 {
        pub fn new() -> Md5 {
            Md5 {
                state: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476],
                len: 0,
                buf: [0; 64],
                fill: 0,
            }
        }

        fn block(&mut self, b: &[u8; 64]) {
            let mut m = [0u32; 16];
            for i in 0..16 {
                m[i] = u32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]);
            }
            let (mut a, mut bb, mut c, mut d) =
                (self.state[0], self.state[1], self.state[2], self.state[3]);
            for i in 0..64 {
                let (f, g) = match i / 16 {
                    0 => ((bb & c) | (!bb & d), i),
                    1 => ((d & bb) | (!d & c), (5 * i + 1) % 16),
                    2 => (bb ^ c ^ d, (3 * i + 5) % 16),
                    _ => (c ^ (bb | !d), (7 * i) % 16),
                };
                let tmp = d;
                d = c;
                c = bb;
                let sum = a
                    .wrapping_add(f)
                    .wrapping_add(K[i])
                    .wrapping_add(m[g]);
                bb = bb.wrapping_add(sum.rotate_left(S[i]));
                a = tmp;
            }
            self.state[0] = self.state[0].wrapping_add(a);
            self.state[1] = self.state[1].wrapping_add(bb);
            self.state[2] = self.state[2].wrapping_add(c);
            self.state[3] = self.state[3].wrapping_add(d);
        }

        pub fn update(&mut self, data: &[u8]) {
            let mut data = data;
            self.len = self.len.wrapping_add(data.len() as u64);
            if self.fill > 0 {
                let take = (64 - self.fill).min(data.len());
                self.buf[self.fill..self.fill + take].copy_from_slice(&data[..take]);
                self.fill += take;
                data = &data[take..];
                if self.fill == 64 {
                    let b = self.buf;
                    self.block(&b);
                    self.fill = 0;
                }
            }
            while data.len() >= 64 {
                let mut b = [0u8; 64];
                b.copy_from_slice(&data[..64]);
                self.block(&b);
                data = &data[64..];
            }
            if !data.is_empty() {
                self.buf[..data.len()].copy_from_slice(data);
                self.fill = data.len();
            }
        }

        pub fn finish(mut self) -> [u8; 16] {
            let bits = self.len.wrapping_mul(8);
            self.update(&[0x80]);
            while self.fill != 56 {
                self.update(&[0]);
            }
            self.update(&bits.to_le_bytes());
            let mut out = [0u8; 16];
            for (i, w) in self.state.iter().enumerate() {
                out[4 * i..4 * i + 4].copy_from_slice(&w.to_le_bytes());
            }
            out
        }
    }
}

// ---- zlib ----------------------------------------------------------------
//
// `zlib.gzip` and its siblings. Vite reports every chunk's gzipped size with
// `zlib.gzip` and treats a failure there as a failed build, so a runtime with
// no deflate cannot finish a `vite build` even when the bundle is already on
// disk. The codec is `miniz_oxide`; the gzip container (header, CRC-32 and
// ISIZE) is the twenty lines below, because that is the part Node's `zlib`
// adds around the same deflate stream.

// ---- hmac, kdf, ciphers, keys, certificates ------------------------------
//
// The rest of `node:crypto`: what a package does with a secret. `ring` is the
// primitive layer wherever it has the primitive (HMAC, PBKDF2, AES-GCM, ECDSA
// key generation, every signature check); the crates Cargo.toml names supply
// the four it does not, and the reason for each is written beside it there.
//
// A running HMAC or cipher crosses the bridge as one integer the JS object
// owns, the way a hasher already does, so neither side keeps the other's state.

enum Slot {
    Hmac(ring::hmac::Context),
    Cipher(Cipher),
    /// A cipher that has finished keeps only the tag `getAuthTag` still has to
    /// answer with; everything else it buffered is dropped here.
    Spent(Vec<u8>),
}

fn slots() -> &'static std::sync::Mutex<std::collections::HashMap<u32, Slot>> {
    static S: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<u32, Slot>>> =
        std::sync::OnceLock::new();
    S.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

static SLOT_NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

fn slot_put(s: Slot) -> f64 {
    let id = SLOT_NEXT.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut m) = slots().lock() {
        m.insert(id, s);
    }
    id as f64
}

fn slot_id(scope: &v8::PinScope, a: &v8::FunctionCallbackArguments) -> u32 {
    js_str(scope, a.get(0)).trim().parse::<u32>().unwrap_or(0)
}

fn num_arg(scope: &v8::PinScope, a: &v8::FunctionCallbackArguments, i: i32) -> u64 {
    js_str(scope, a.get(i)).trim().parse::<u64>().unwrap_or(0)
}

fn flag_arg(scope: &v8::PinScope, a: &v8::FunctionCallbackArguments, i: i32) -> bool {
    js_str(scope, a.get(i)) == "1"
}

fn set_ab(scope: &mut v8::PinScope, rv: &mut v8::ReturnValue<v8::Value>, bytes: Vec<u8>) {
    rv.set(ab_of(scope, bytes).into());
}

// ---- HMAC ----------------------------------------------------------------

/// PBKDF2's algorithm type is its own in `ring`; the names are the same set.
fn pbkdf2_algo(name: &str) -> Option<ring::pbkdf2::Algorithm> {
    let n = name.to_ascii_lowercase().replace(['-', '_'], "");
    Some(match n.as_str() {
        "sha1" => ring::pbkdf2::PBKDF2_HMAC_SHA1,
        "sha256" => ring::pbkdf2::PBKDF2_HMAC_SHA256,
        "sha384" => ring::pbkdf2::PBKDF2_HMAC_SHA384,
        "sha512" => ring::pbkdf2::PBKDF2_HMAC_SHA512,
        _ => return None,
    })
}

fn hmac_algo(name: &str) -> Option<ring::hmac::Algorithm> {
    let n = name.to_ascii_lowercase().replace(['-', '_'], "");
    Some(match n.as_str() {
        "sha1" => ring::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
        "sha256" => ring::hmac::HMAC_SHA256,
        "sha384" => ring::hmac::HMAC_SHA384,
        "sha512" => ring::hmac::HMAC_SHA512,
        _ => return None,
    })
}

/// `hmacNew(algorithm, key)` → a handle, or 0 for a digest this runtime has not.
fn cb_hmac_new(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let name = arg(scope, &a, 0);
    let key = raw_bytes(scope, a.get(1));
    let id = match hmac_algo(&name) {
        Some(alg) => {
            let k = ring::hmac::Key::new(alg, &key);
            slot_put(Slot::Hmac(ring::hmac::Context::with_key(&k)))
        }
        None => 0.0,
    };
    rv.set(v8::Number::new(scope, id).into());
}

fn cb_hmac_update(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = slot_id(scope, &a);
    let data = raw_bytes(scope, a.get(1));
    if let Ok(mut m) = slots().lock() {
        if let Some(Slot::Hmac(c)) = m.get_mut(&id) {
            c.update(&data);
        }
    }
}

fn cb_hmac_digest(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = slot_id(scope, &a);
    let ctx = slots().lock().ok().and_then(|mut m| m.remove(&id));
    let out = match ctx {
        Some(Slot::Hmac(c)) => c.sign().as_ref().to_vec(),
        Some(other) => {
            if let Ok(mut m) = slots().lock() {
                m.insert(id, other);
            }
            Vec::new()
        }
        None => Vec::new(),
    };
    set_ab(scope, &mut rv, out);
}

fn cb_hmac_copy(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = slot_id(scope, &a);
    let copy = slots()
        .lock()
        .ok()
        .and_then(|m| match m.get(&id) {
            Some(Slot::Hmac(c)) => Some(c.clone()),
            _ => None,
        });
    let out = match copy {
        Some(c) => slot_put(Slot::Hmac(c)),
        None => 0.0,
    };
    rv.set(v8::Number::new(scope, out).into());
}

// ---- key derivation ------------------------------------------------------

fn cb_pbkdf2(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let name = arg(scope, &a, 0);
    let pass = raw_bytes(scope, a.get(1));
    let salt = raw_bytes(scope, a.get(2));
    let iterations = num_arg(scope, &a, 3);
    let len = num_arg(scope, &a, 4).min(1 << 20) as usize;
    let Some(alg) = pbkdf2_algo(&name) else {
        throw_code(scope, "ERR_CRYPTO_INVALID_DIGEST", &format!("Invalid digest: {name}"));
        return;
    };
    let Some(rounds) = std::num::NonZeroU32::new(iterations.min(u32::MAX as u64) as u32) else {
        throw_code(scope, "ERR_OUT_OF_RANGE", "iterations must be a positive integer");
        return;
    };
    let mut out = vec![0u8; len];
    ring::pbkdf2::derive(alg, rounds, &salt, &pass, &mut out);
    set_ab(scope, &mut rv, out);
}

fn cb_scrypt(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let pass = raw_bytes(scope, a.get(0));
    let salt = raw_bytes(scope, a.get(1));
    let n = num_arg(scope, &a, 2);
    let r = num_arg(scope, &a, 3).clamp(1, 1024) as u32;
    let p = num_arg(scope, &a, 4).clamp(1, 1024) as u32;
    let len = num_arg(scope, &a, 5).min(1 << 20) as usize;
    let maxmem = num_arg(scope, &a, 6) as u128;
    if n < 2 || !n.is_power_of_two() {
        throw_code(scope, "ERR_CRYPTO_INVALID_SCRYPT_PARAMS", "N must be a power of two greater than 1");
        return;
    }
    // Node's own limit, in the same units: OpenSSL refuses a parameter set whose
    // working set is larger than maxmem rather than trying and failing.
    let need = 128u128 * r as u128 * n as u128 + 128u128 * r as u128 * p as u128;
    if maxmem != 0 && need > maxmem {
        throw_code(scope, "ERR_CRYPTO_INVALID_SCRYPT_PARAMS", "Invalid scrypt params: memory limit exceeded");
        return;
    }
    let log_n = n.trailing_zeros() as u8;
    let params = match scrypt::Params::new(log_n, r, p, len.clamp(10, 64)) {
        Ok(v) => v,
        Err(e) => {
            throw_code(scope, "ERR_CRYPTO_INVALID_SCRYPT_PARAMS", &format!("Invalid scrypt params: {e}"));
            return;
        }
    };
    let mut out = vec![0u8; len];
    match scrypt::scrypt(&pass, &salt, &params, &mut out) {
        Ok(()) => set_ab(scope, &mut rv, out),
        Err(e) => throw_code(scope, "ERR_CRYPTO_INVALID_SCRYPT_PARAMS", &format!("Invalid scrypt params: {e}")),
    }
}

// ---- ciphers -------------------------------------------------------------
//
// `ring` ships AEAD constructions and no mode that encrypts one block on its
// own, so GCM goes through `ring::aead` and CBC through the `aes` block cipher
// with the chaining and the PKCS#7 padding written here. Both buffer what
// `update` is handed and produce the whole result at `final`: Node's streaming
// output is an optimisation, and a caller concatenates what it gets the same
// way either side of this.

#[derive(PartialEq)]
enum Mode {
    Gcm,
    Cbc,
}

struct Cipher {
    mode: Mode,
    key: Vec<u8>,
    iv: Vec<u8>,
    encrypt: bool,
    auto_padding: bool,
    buf: Vec<u8>,
    aad: Vec<u8>,
    tag: Option<Vec<u8>>,
}

/// `aes-<bits>-<mode>`, the names Node accepts for what this runtime has.
fn cipher_spec(name: &str) -> Option<(Mode, usize)> {
    let n = name.to_ascii_lowercase().replace(['_', '-'], "");
    let bits = if n.starts_with("aes128") {
        16
    } else if n.starts_with("aes192") {
        24
    } else if n.starts_with("aes256") {
        32
    } else {
        return None;
    };
    if n.ends_with("gcm") {
        Some((Mode::Gcm, bits))
    } else if n.ends_with("cbc") {
        Some((Mode::Cbc, bits))
    } else {
        None
    }
}

fn cb_cipher_new(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let name = arg(scope, &a, 0);
    let key = raw_bytes(scope, a.get(1));
    let iv = raw_bytes(scope, a.get(2));
    let encrypt = flag_arg(scope, &a, 3);
    let Some((mode, klen)) = cipher_spec(&name) else {
        rv.set(v8::Number::new(scope, 0.0).into());
        return;
    };
    if key.len() != klen {
        throw_code(scope, "ERR_CRYPTO_INVALID_KEYLEN", &format!("Invalid key length for {name}: {}", key.len()));
        return;
    }
    // 96-bit GCM nonces are the only length OpenSSL and `ring` both take
    // directly: a longer one is GHASH-compressed into J0, which this bridge
    // does not do, and guessing it would produce ciphertext Node cannot read.
    let need_iv = if mode == Mode::Gcm { 12 } else { 16 };
    if iv.len() != need_iv {
        throw_code(scope, "ERR_CRYPTO_INVALID_IV", &format!("Invalid IV length for {name}: {}", iv.len()));
        return;
    }
    let id = slot_put(Slot::Cipher(Cipher {
        mode,
        key,
        iv,
        encrypt,
        auto_padding: true,
        buf: Vec::new(),
        aad: Vec::new(),
        tag: None,
    }));
    rv.set(v8::Number::new(scope, id).into());
}

fn with_cipher<R>(id: u32, f: impl FnOnce(&mut Cipher) -> R) -> Option<R> {
    let mut m = slots().lock().ok()?;
    match m.get_mut(&id) {
        Some(Slot::Cipher(c)) => Some(f(c)),
        _ => None,
    }
}

fn cb_cipher_update(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = slot_id(scope, &a);
    let data = raw_bytes(scope, a.get(1));
    let ok = with_cipher(id, |c| c.buf.extend_from_slice(&data)).is_some();
    if !ok {
        throw_code(scope, "ERR_CRYPTO_INVALID_STATE", "cipher is not open");
        return;
    }
    set_ab(scope, &mut rv, Vec::new());
}

fn cb_cipher_aad(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = slot_id(scope, &a);
    let data = raw_bytes(scope, a.get(1));
    if with_cipher(id, |c| c.aad.extend_from_slice(&data)).is_none() {
        throw_code(scope, "ERR_CRYPTO_INVALID_STATE", "cipher is not open");
    }
}

fn cb_cipher_padding(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = slot_id(scope, &a);
    let on = flag_arg(scope, &a, 1);
    if with_cipher(id, |c| c.auto_padding = on).is_none() {
        throw_code(scope, "ERR_CRYPTO_INVALID_STATE", "cipher is not open");
    }
}

fn cb_cipher_set_tag(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = slot_id(scope, &a);
    let tag = raw_bytes(scope, a.get(1));
    if with_cipher(id, |c| c.tag = Some(tag)).is_none() {
        throw_code(scope, "ERR_CRYPTO_INVALID_STATE", "cipher is not open");
    }
}

/// `cipherTag(id)` — the GCM tag `final` produced, which the JS object reads
/// once the ciphertext is complete.
fn cb_cipher_tag(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = slot_id(scope, &a);
    let tag = slots().lock().ok().and_then(|m| match m.get(&id) {
        Some(Slot::Spent(t)) => Some(t.clone()),
        _ => None,
    });
    match tag {
        Some(t) => set_ab(scope, &mut rv, t),
        None => throw_code(scope, "ERR_CRYPTO_INVALID_STATE", "Auth tag not available"),
    }
}

fn gcm_alg(key: &[u8]) -> Option<&'static ring::aead::Algorithm> {
    match key.len() {
        16 => Some(&ring::aead::AES_128_GCM),
        32 => Some(&ring::aead::AES_256_GCM),
        _ => None,
    }
}

fn gcm_seal(key: &[u8], iv: &[u8], aad: &[u8], pt: &[u8]) -> Result<(Vec<u8>, Vec<u8>), String> {
    let alg = gcm_alg(key).ok_or("unsupported key length")?;
    let k = ring::aead::UnboundKey::new(alg, key)
        .map(ring::aead::LessSafeKey::new)
        .map_err(|_| "invalid key".to_string())?;
    let nonce = ring::aead::Nonce::try_assume_unique_for_key(iv).map_err(|_| "invalid iv".to_string())?;
    let mut out = pt.to_vec();
    let tag = k
        .seal_in_place_separate_tag(nonce, ring::aead::Aad::from(aad), &mut out)
        .map_err(|_| "seal failed".to_string())?;
    Ok((out, tag.as_ref().to_vec()))
}

fn gcm_open(key: &[u8], iv: &[u8], aad: &[u8], ct: &[u8], tag: &[u8]) -> Result<Vec<u8>, String> {
    let alg = gcm_alg(key).ok_or("unsupported key length")?;
    let k = ring::aead::UnboundKey::new(alg, key)
        .map(ring::aead::LessSafeKey::new)
        .map_err(|_| "invalid key".to_string())?;
    let nonce = ring::aead::Nonce::try_assume_unique_for_key(iv).map_err(|_| "invalid iv".to_string())?;
    let mut body = ct.to_vec();
    body.extend_from_slice(tag);
    let plain = k
        .open_in_place(nonce, ring::aead::Aad::from(aad), &mut body)
        .map_err(|_| "bad decrypt".to_string())?;
    Ok(plain.to_vec())
}

fn aes_encrypt_block(key: &[u8], block: &mut [u8; 16]) -> Result<(), String> {
    use aes::cipher::generic_array::GenericArray;
    use aes::cipher::{BlockEncrypt, KeyInit};
    match key.len() {
        16 => aes::Aes128::new_from_slice(key)
            .map_err(|_| "invalid key".to_string())?
            .encrypt_block(GenericArray::from_mut_slice(&mut block[..])),
        24 => aes::Aes192::new_from_slice(key)
            .map_err(|_| "invalid key".to_string())?
            .encrypt_block(GenericArray::from_mut_slice(&mut block[..])),
        32 => aes::Aes256::new_from_slice(key)
            .map_err(|_| "invalid key".to_string())?
            .encrypt_block(GenericArray::from_mut_slice(&mut block[..])),
        _ => return Err("invalid key".to_string()),
    }
    Ok(())
}

fn aes_decrypt_block(key: &[u8], block: &mut [u8; 16]) -> Result<(), String> {
    use aes::cipher::generic_array::GenericArray;
    use aes::cipher::{BlockDecrypt, KeyInit};
    match key.len() {
        16 => aes::Aes128::new_from_slice(key)
            .map_err(|_| "invalid key".to_string())?
            .decrypt_block(GenericArray::from_mut_slice(&mut block[..])),
        24 => aes::Aes192::new_from_slice(key)
            .map_err(|_| "invalid key".to_string())?
            .decrypt_block(GenericArray::from_mut_slice(&mut block[..])),
        32 => aes::Aes256::new_from_slice(key)
            .map_err(|_| "invalid key".to_string())?
            .decrypt_block(GenericArray::from_mut_slice(&mut block[..])),
        _ => return Err("invalid key".to_string()),
    }
    Ok(())
}

fn cbc_encrypt(key: &[u8], iv: &[u8], data: &[u8]) -> Result<Vec<u8>, String> {
    if !data.len().is_multiple_of(16) || iv.len() != 16 {
        return Err("unaligned input".to_string());
    }
    let mut prev = [0u8; 16];
    prev.copy_from_slice(iv);
    let mut out = Vec::with_capacity(data.len());
    for chunk in data.chunks(16) {
        let mut b = [0u8; 16];
        for i in 0..16 {
            b[i] = chunk[i] ^ prev[i];
        }
        aes_encrypt_block(key, &mut b)?;
        out.extend_from_slice(&b);
        prev = b;
    }
    Ok(out)
}

fn cbc_decrypt(key: &[u8], iv: &[u8], data: &[u8]) -> Result<Vec<u8>, String> {
    if !data.len().is_multiple_of(16) || iv.len() != 16 {
        return Err("bad decrypt".to_string());
    }
    let mut prev = [0u8; 16];
    prev.copy_from_slice(iv);
    let mut out = Vec::with_capacity(data.len());
    for chunk in data.chunks(16) {
        let mut b = [0u8; 16];
        b.copy_from_slice(chunk);
        let mut plain = b;
        aes_decrypt_block(key, &mut plain)?;
        for i in 0..16 {
            plain[i] ^= prev[i];
        }
        out.extend_from_slice(&plain);
        prev = b;
    }
    Ok(out)
}

fn pkcs7_pad(data: &mut Vec<u8>) {
    let n = 16 - data.len() % 16;
    data.extend(std::iter::repeat_n(n as u8, n));
}

fn pkcs7_unpad(mut data: Vec<u8>) -> Result<Vec<u8>, String> {
    let n = *data.last().ok_or("bad decrypt")? as usize;
    if n == 0 || n > 16 || data.len() < n || data[data.len() - n..].iter().any(|&b| b as usize != n) {
        return Err("bad decrypt".to_string());
    }
    data.truncate(data.len() - n);
    Ok(data)
}

/// `cipherFinal(id)` → the whole output of the cipher, and the handle becomes a
/// `Spent` one that still answers `getAuthTag`.
fn cb_cipher_final(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = slot_id(scope, &a);
    let taken = slots().lock().ok().and_then(|mut m| m.remove(&id));
    let Some(Slot::Cipher(mut c)) = taken else {
        if let Some(other) = taken {
            if let Ok(mut m) = slots().lock() {
                m.insert(id, other);
            }
        }
        throw_code(scope, "ERR_CRYPTO_INVALID_STATE", "cipher is not open");
        return;
    };
    let result = if c.mode == Mode::Gcm {
        if c.encrypt {
            gcm_seal(&c.key, &c.iv, &c.aad, &c.buf).map(|(ct, tag)| {
                c.tag = Some(tag);
                ct
            })
        } else {
            let tag = c.tag.clone().ok_or_else(|| "Auth tag not set".to_string());
            tag.and_then(|t| gcm_open(&c.key, &c.iv, &c.aad, &c.buf, &t))
        }
    } else if c.encrypt {
        let mut data = std::mem::take(&mut c.buf);
        if c.auto_padding {
            pkcs7_pad(&mut data);
        } else if data.len() % 16 != 0 {
            throw_code(scope, "ERR_CRYPTO_INVALID_STATE", "data is not block-aligned and auto padding is off");
            return;
        }
        cbc_encrypt(&c.key, &c.iv, &data)
    } else {
        let data = std::mem::take(&mut c.buf);
        cbc_decrypt(&c.key, &c.iv, &data).and_then(|pt| if c.auto_padding { pkcs7_unpad(pt) } else { Ok(pt) })
    };
    let tag = c.tag.clone().unwrap_or_default();
    if let Ok(mut m) = slots().lock() {
        m.insert(id, Slot::Spent(tag));
    }
    match result {
        Ok(out) => set_ab(scope, &mut rv, out),
        Err(e) => throw_code(scope, "ERR_OSSL_BAD_DECRYPT", &format!("error:1C800064:Provider routines::{e}")),
    }
}

// ---- keys ----------------------------------------------------------------
//
// PEM is the currency of this section, because it is what Node's callers hand
// in and ask for. A key crosses as DER underneath: `keygen` returns every form
// a caller can ask to export, `keyInfo` says what a PEM actually is, and
// `sign`/`verify` parse the PEM they are given rather than a handle.

struct SysRng;

impl rand_core::RngCore for SysRng {
    fn next_u32(&mut self) -> u32 {
        let mut b = [0u8; 4];
        self.fill_bytes(&mut b);
        u32::from_le_bytes(b)
    }
    fn next_u64(&mut self) -> u64 {
        let mut b = [0u8; 8];
        self.fill_bytes(&mut b);
        u64::from_le_bytes(b)
    }
    // The OS entropy source is `ring`'s: one source for the whole process. A
    // failure here is unrecoverable rather than exceptional — Node aborts on
    // the same failure — so the buffer is left zeroed rather than looping.
    fn fill_bytes(&mut self, dest: &mut [u8]) {
        use ring::rand::SecureRandom;
        let _ = ring::rand::SystemRandom::new().fill(dest);
    }
    fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), rand_core::Error> {
        self.fill_bytes(dest);
        Ok(())
    }
}

impl rand_core::CryptoRng for SysRng {}

fn pem_encode(label: &str, der: &[u8]) -> String {
    let mut out = format!("-----BEGIN {label}-----\n");
    let body = b64(der);
    let bytes = body.as_bytes();
    for chunk in bytes.chunks(64) {
        out.push_str(std::str::from_utf8(chunk).unwrap_or(""));
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

fn b64_decode(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for ch in s.bytes() {
        let v = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

/// The first PEM block's DER, whatever its label: `createPrivateKey` is handed
/// whatever a config file contained, and the DER says what it is.
fn pem_der(text: &str) -> Option<Vec<u8>> {
    let begin = text.find("-----BEGIN")?;
    let line = text[begin..].find('\n')? + begin + 1;
    let end = text[line..].find("-----END")? + line;
    let body: String = text[line..end].chars().filter(|c| !c.is_whitespace()).collect();
    let der = b64_decode(&body);
    if der.is_empty() {
        None
    } else {
        Some(der)
    }
}

/// The SPKI a P-256 or P-384 public key point belongs in. `ring` hands out the
/// point and nothing around it, so the three TLV headers are written here.
fn ec_spki(curve_oid: &[u8], point: &[u8]) -> Vec<u8> {
    let mut alg = vec![0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
    alg.push(0x06);
    alg.push(curve_oid.len() as u8);
    alg.extend_from_slice(curve_oid);
    let mut inner = vec![0x30, alg.len() as u8];
    inner.extend_from_slice(&alg);
    let mut bits = vec![0x03, (point.len() + 1) as u8, 0x00];
    bits.extend_from_slice(point);
    let mut out = vec![0x30];
    out.push((inner.len() + bits.len()) as u8);
    out.extend_from_slice(&inner);
    out.extend_from_slice(&bits);
    out
}

const P256_OID: [u8; 8] = [0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
const P384_OID: [u8; 5] = [0x2b, 0x81, 0x04, 0x00, 0x22];

fn ec_curve(named: &str) -> Option<(&'static [u8], usize, &'static str, &'static str)> {
    match named.to_ascii_lowercase().replace(['_', '-'], "").as_str() {
        "prime256v1" | "p256" | "secp256r1" => Some((&P256_OID, 65, "P-256", "prime256v1")),
        "secp384r1" | "p384" => Some((&P384_OID, 97, "P-384", "secp384r1")),
        _ => None,
    }
}

fn ec_signer(curve: &str) -> &'static ring::signature::EcdsaSigningAlgorithm {
    if ec_curve(curve).map(|c| c.2) == Some("P-384") {
        &ring::signature::ECDSA_P384_SHA384_ASN1_SIGNING
    } else {
        &ring::signature::ECDSA_P256_SHA256_ASN1_SIGNING
    }
}

fn ec_verifier(curve: &str) -> &'static dyn ring::signature::VerificationAlgorithm {
    if ec_curve(curve).map(|c| c.2) == Some("P-384") {
        &ring::signature::ECDSA_P384_SHA384_ASN1
    } else {
        &ring::signature::ECDSA_P256_SHA256_ASN1
    }
}

/// The curve a PKCS#8 EC private key names, from the OID inside it.
fn ec_curve_of_der(der: &[u8]) -> Option<&'static str> {
    if der.windows(8).any(|w| w == P256_OID) {
        Some("P-256")
    } else if der.windows(5).any(|w| w == P384_OID) {
        Some("P-384")
    } else {
        None
    }
}

/// The point inside an SPKI: the BIT STRING that follows the curve OID.
fn ec_point_of_spki(der: &[u8]) -> Option<Vec<u8>> {
    // The point follows the curve OID, so the search starts one byte past the
    // end of that OID — an offset inside it would find the OID's own bytes.
    let mut at: Option<usize> = None;
    for oid in [P256_OID.as_slice(), P384_OID.as_slice()] {
        if let Some(p) = der.windows(oid.len()).position(|w| w == oid) {
            let end = p + oid.len();
            at = Some(at.map_or(end, |a| a.min(end)));
        }
    }
    let mut i = at?;
    while i < der.len() && der[i] != 0x03 {
        i += 1;
    }
    if i + 1 >= der.len() {
        return None;
    }
    let len = der[i + 1] as usize;
    let start = i + 3;
    if start + len > der.len() + 1 {
        return None;
    }
    Some(der[start..(i + 2 + len).min(der.len())].to_vec())
}

// An Ed25519 key in DER is a fixed head and its 32 bytes (RFC 8410).
const ED_PRIVATE: [u8; 16] = [0x30, 0x2e, 2, 1, 0, 0x30, 5, 6, 3, 0x2b, 0x65, 0x70, 4, 0x22, 4, 0x20];
const ED_PUBLIC: [u8; 12] = [0x30, 0x2a, 0x30, 5, 6, 3, 0x2b, 0x65, 0x70, 3, 0x21, 0];

/// The seed of a private Ed25519 key. One that carries its public half too is
/// longer, and its seed is in the same place.
fn ed_seed(der: &[u8]) -> Option<ring::signature::Ed25519KeyPair> {
    let at = der.windows(9).position(|w| w == [6, 3, 0x2b, 0x65, 0x70, 4, 0x22, 4, 0x20])?;
    ring::signature::Ed25519KeyPair::from_seed_unchecked(der.get(at + 9..at + 41)?).ok()
}

fn ed_point(der: &[u8]) -> Option<Vec<u8>> {
    der.strip_prefix(&ED_PUBLIC[..]).filter(|p| p.len() == 32).map(<[u8]>::to_vec)
}

fn ed_json(private: Option<&[u8]>, point: &[u8]) -> serde_json::Value {
    serde_json::json!({
        "type": "ed25519",
        "asymmetricKeyType": "ed25519",
        "isPrivate": private.is_some(),
        "bits": 0,
        "namedCurve": null,
        "private": private.map(|d| pem_encode("PRIVATE KEY", d)).unwrap_or_default(),
        "public": pem_encode("PUBLIC KEY", &[&ED_PUBLIC[..], point].concat()),
        "privatePkcs1": "",
        "publicPkcs1": "",
    })
}

fn keygen_json(kind: &str, param: &str) -> Result<serde_json::Value, String> {
    if kind == "ed25519" {
        use ring::rand::SecureRandom;
        use ring::signature::KeyPair;
        let mut seed = [0u8; 32];
        ring::rand::SystemRandom::new().fill(&mut seed).map_err(|_| "no random bytes".to_string())?;
        let kp = ring::signature::Ed25519KeyPair::from_seed_unchecked(&seed).map_err(|_| "key generation failed".to_string())?;
        return Ok(ed_json(Some(&[&ED_PRIVATE[..], &seed].concat()), kp.public_key().as_ref()));
    }
    use rsa::pkcs1::{EncodeRsaPrivateKey, EncodeRsaPublicKey};
    use rsa::pkcs8::{EncodePrivateKey, EncodePublicKey};
    use rsa::traits::PublicKeyParts;
    if kind == "rsa" {
        let bits = param.trim().parse::<usize>().unwrap_or(2048).clamp(512, 8192);
        let mut rng = SysRng;
        let mut sk = rsa::RsaPrivateKey::new(&mut rng, bits).map_err(|e| e.to_string())?;
        let _ = sk.precompute();
        let pub_key = sk.to_public_key();
        let pkcs8 = sk.to_pkcs8_pem(rsa::pkcs8::LineEnding::LF).map_err(|e| e.to_string())?.to_string();
        let pkcs1 = sk.to_pkcs1_pem(rsa::pkcs8::LineEnding::LF).map_err(|e| e.to_string())?.to_string();
        let spki = pub_key.to_public_key_pem(rsa::pkcs8::LineEnding::LF).map_err(|e| e.to_string())?;
        let spki_pkcs1 = pub_key.to_pkcs1_pem(rsa::pkcs8::LineEnding::LF).map_err(|e| e.to_string())?;
        return Ok(serde_json::json!({
            "type": "rsa",
            "asymmetricKeyType": "rsa",
            "isPrivate": true,
            "namedCurve": null,
            "bits": sk.n().bits() as u64,
            "private": pkcs8,
            "privatePkcs1": pkcs1,
            "public": spki,
            "publicPkcs1": spki_pkcs1,
        }));
    }
    if kind == "ec" {
        // `named` is the form `ec_signer` takes; `short` is the OpenSSL name
        // Node reports back in `asymmetricKeyDetails.namedCurve`.
        let (oid, _, named, short) = ec_curve(param).ok_or_else(|| format!("unsupported curve: {param}"))?;
        let alg = ec_signer(named);
        let rng = ring::rand::SystemRandom::new();
        let doc = ring::signature::EcdsaKeyPair::generate_pkcs8(alg, &rng).map_err(|_| "key generation failed".to_string())?;
        let kp = ring::signature::EcdsaKeyPair::from_pkcs8(alg, doc.as_ref(), &rng)
            .map_err(|_| "key generation failed".to_string())?;
        use ring::signature::KeyPair;
        let spki = ec_spki(oid, kp.public_key().as_ref());
        return Ok(serde_json::json!({
            "type": "ec",
            "asymmetricKeyType": "ec",
            "isPrivate": true,
            "bits": 0,
            "namedCurve": short,
            "private": pem_encode("PRIVATE KEY", doc.as_ref()),
            "public": pem_encode("PUBLIC KEY", &spki),
            "privatePkcs1": "",
            "publicPkcs1": "",
        }));
    }
    Err(format!("unsupported key type: {kind}"))
}

fn key_info_json(der: &[u8]) -> Option<serde_json::Value> {
    if let Some(kp) = ed_seed(der) {
        use ring::signature::KeyPair;
        return Some(ed_json(Some(der), kp.public_key().as_ref()));
    }
    if let Some(point) = ed_point(der) {
        return Some(ed_json(None, &point));
    }
    use rsa::pkcs1::{EncodeRsaPrivateKey, EncodeRsaPublicKey};
    use rsa::pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey};
    use rsa::traits::PublicKeyParts;
    if let Ok(sk) = rsa::RsaPrivateKey::from_pkcs8_der(der)
        .or_else(|_| <rsa::RsaPrivateKey as rsa::pkcs1::DecodeRsaPrivateKey>::from_pkcs1_der(der))
    {
        let pub_key = sk.to_public_key();
        return Some(serde_json::json!({
            "type": "rsa",
            "isPrivate": true,
            "asymmetricKeyType": "rsa",
            "bits": sk.n().bits() as u64,
            "private": sk.to_pkcs8_pem(rsa::pkcs8::LineEnding::LF).ok()?.to_string(),
            "privatePkcs1": sk.to_pkcs1_pem(rsa::pkcs8::LineEnding::LF).ok()?.to_string(),
            "public": pub_key.to_public_key_pem(rsa::pkcs8::LineEnding::LF).ok()?,
            "publicPkcs1": pub_key.to_pkcs1_pem(rsa::pkcs8::LineEnding::LF).ok()?,
            "namedCurve": null,
        }));
    }
    if let Ok(pk) = rsa::RsaPublicKey::from_public_key_der(der)
        .or_else(|_| <rsa::RsaPublicKey as rsa::pkcs1::DecodeRsaPublicKey>::from_pkcs1_der(der))
    {
        return Some(serde_json::json!({
            "type": "rsa",
            "isPrivate": false,
            "asymmetricKeyType": "rsa",
            "bits": pk.n().bits() as u64,
            "private": "",
            "privatePkcs1": "",
            "public": pk.to_public_key_pem(rsa::pkcs8::LineEnding::LF).ok()?,
            "publicPkcs1": pk.to_pkcs1_pem(rsa::pkcs8::LineEnding::LF).ok()?,
            "namedCurve": null,
        }));
    }
    let rng = ring::rand::SystemRandom::new();
    for named in ["P-256", "P-384"] {
        let alg = ec_signer(named);
        if let Ok(kp) = ring::signature::EcdsaKeyPair::from_pkcs8(alg, der, &rng) {
            use ring::signature::KeyPair;
            let (oid, _, _, short) = ec_curve(named)?;
            let spki = ec_spki(oid, kp.public_key().as_ref());
            return Some(serde_json::json!({
                "type": "ec",
                "isPrivate": true,
                "asymmetricKeyType": "ec",
                "namedCurve": short,
                "bits": 0,
                "private": pem_encode("PRIVATE KEY", der),
                "privatePkcs1": "",
                "public": pem_encode("PUBLIC KEY", &spki),
                "publicPkcs1": "",
            }));
        }
    }
    if let (Some(point), Some(named)) = (ec_point_of_spki(der), ec_curve_of_der(der)) {
        let (oid, _, _, short) = ec_curve(named)?;
        return Some(serde_json::json!({
            "type": "ec",
            "isPrivate": false,
            "asymmetricKeyType": "ec",
            "namedCurve": short,
            "bits": 0,
            "private": "",
            "privatePkcs1": "",
            "public": pem_encode("PUBLIC KEY", &ec_spki(oid, &point)),
            "publicPkcs1": "",
        }));
    }
    None
}

fn cb_keygen(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let kind = arg(scope, &a, 0).to_ascii_lowercase();
    let param = arg(scope, &a, 1);
    match keygen_json(&kind, &param) {
        Ok(v) => rv.set(v8::String::new(scope, &v.to_string()).unwrap().into()),
        Err(e) => throw_code(scope, "ERR_CRYPTO_OPERATION_FAILED", &format!("generateKeyPair: {e}")),
    }
}

fn cb_key_info(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let text = arg(scope, &a, 0);
    let info = pem_der(&text).and_then(|d| key_info_json(&d));
    let text = info.map(|v| v.to_string()).unwrap_or_default();
    rv.set(v8::String::new(scope, &text).unwrap().into());
}

enum PrivKey {
    Rsa(Box<rsa::RsaPrivateKey>),
    Ec(String, Box<ring::signature::EcdsaKeyPair>),
    Ed(Box<ring::signature::Ed25519KeyPair>),
}

fn parse_priv(der: &[u8]) -> Option<PrivKey> {
    use rsa::pkcs8::DecodePrivateKey;
    if let Some(kp) = ed_seed(der) {
        return Some(PrivKey::Ed(Box::new(kp)));
    }
    if let Ok(k) = rsa::RsaPrivateKey::from_pkcs8_der(der)
        .or_else(|_| <rsa::RsaPrivateKey as rsa::pkcs1::DecodeRsaPrivateKey>::from_pkcs1_der(der))
    {
        return Some(PrivKey::Rsa(Box::new(k)));
    }
    let rng = ring::rand::SystemRandom::new();
    for named in ["P-256", "P-384"] {
        if let Ok(kp) = ring::signature::EcdsaKeyPair::from_pkcs8(ec_signer(named), der, &rng) {
            return Some(PrivKey::Ec(named.to_string(), Box::new(kp)));
        }
    }
    None
}

enum PubKey {
    Rsa(Box<rsa::RsaPublicKey>),
    Ec(String, Vec<u8>),
    Ed(Vec<u8>),
}

fn parse_pub(der: &[u8]) -> Option<PubKey> {
    use rsa::pkcs8::DecodePublicKey;
    if let Some(p) = ed_point(der) {
        return Some(PubKey::Ed(p));
    }
    if let Ok(k) = rsa::RsaPublicKey::from_public_key_der(der)
        .or_else(|_| <rsa::RsaPublicKey as rsa::pkcs1::DecodeRsaPublicKey>::from_pkcs1_der(der))
    {
        return Some(PubKey::Rsa(Box::new(k)));
    }
    let named = ec_curve_of_der(der)?;
    Some(PubKey::Ec(named.to_string(), ec_point_of_spki(der)?))
}

/// The public half of whatever PEM a verifier was handed: Node's `verify`
/// takes a private key as readily as a public one.
fn pub_from_der(der: &[u8]) -> Option<PubKey> {
    if let Some(p) = parse_pub(der) {
        return Some(p);
    }
    match parse_priv(der)? {
        PrivKey::Rsa(k) => Some(PubKey::Rsa(Box::new(k.to_public_key()))),
        PrivKey::Ec(named, kp) => {
            use ring::signature::KeyPair;
            Some(PubKey::Ec(named, kp.public_key().as_ref().to_vec()))
        }
        PrivKey::Ed(kp) => {
            use ring::signature::KeyPair;
            Some(PubKey::Ed(kp.public_key().as_ref().to_vec()))
        }
    }
}

fn rsa_sign_json(k: &rsa::RsaPrivateKey, algo: &str, data: &[u8]) -> Result<Vec<u8>, String> {
    use rsa::{Pkcs1v15Sign, Pss};
    use sha2::Digest;
    // `pss:sha256:32`, the salt's length last.
    if let Some((name, salt)) = algo.strip_prefix("pss:").and_then(|a| a.split_once(':')) {
        let salt = salt.parse::<usize>().map_err(|e| e.to_string())?;
        let mut rng = SysRng;
        return match name {
            "sha256" => k.sign_with_rng(&mut rng, Pss::new_with_salt::<sha2::Sha256>(salt), &sha2::Sha256::digest(data)),
            "sha384" => k.sign_with_rng(&mut rng, Pss::new_with_salt::<sha2::Sha384>(salt), &sha2::Sha384::digest(data)),
            "sha512" => k.sign_with_rng(&mut rng, Pss::new_with_salt::<sha2::Sha512>(salt), &sha2::Sha512::digest(data)),
            other => return Err(format!("digest {other} is not supported for RSA signing")),
        }
        .map_err(|e| e.to_string());
    }
    match algo {
        "sha256" => {
            let d = sha2::Sha256::digest(data);
            k.sign(Pkcs1v15Sign::new::<sha2::Sha256>(), &d[..]).map_err(|e| e.to_string())
        }
        "sha384" => {
            let d = sha2::Sha384::digest(data);
            k.sign(Pkcs1v15Sign::new::<sha2::Sha384>(), &d[..]).map_err(|e| e.to_string())
        }
        "sha512" => {
            let d = sha2::Sha512::digest(data);
            k.sign(Pkcs1v15Sign::new::<sha2::Sha512>(), &d[..]).map_err(|e| e.to_string())
        }
        other => Err(format!("digest {other} is not supported for RSA signing")),
    }
}

fn rsa_verify_json(k: &rsa::RsaPublicKey, algo: &str, data: &[u8], sig: &[u8]) -> bool {
    use rsa::{Pkcs1v15Sign, Pss};
    use sha2::Digest;
    if let Some((name, salt)) = algo.strip_prefix("pss:").and_then(|a| a.split_once(':')) {
        let Ok(salt) = salt.parse::<usize>() else { return false };
        return match name {
            "sha256" => k.verify(Pss::new_with_salt::<sha2::Sha256>(salt), &sha2::Sha256::digest(data), sig),
            "sha384" => k.verify(Pss::new_with_salt::<sha2::Sha384>(salt), &sha2::Sha384::digest(data), sig),
            "sha512" => k.verify(Pss::new_with_salt::<sha2::Sha512>(salt), &sha2::Sha512::digest(data), sig),
            _ => return false,
        }
        .is_ok();
    }
    match algo {
        "sha256" => k.verify(Pkcs1v15Sign::new::<sha2::Sha256>(), &sha2::Sha256::digest(data)[..], sig).is_ok(),
        "sha384" => k.verify(Pkcs1v15Sign::new::<sha2::Sha384>(), &sha2::Sha384::digest(data)[..], sig).is_ok(),
        "sha512" => k.verify(Pkcs1v15Sign::new::<sha2::Sha512>(), &sha2::Sha512::digest(data)[..], sig).is_ok(),
        _ => false,
    }
}

/// `signKey(algo, keyPem, dataLat1)` → the signature. The digest name is the
/// one the caller asked for (`sha256` from `RSA-SHA256`), except on EC, where
/// the curve fixes it: `ring`'s ECDSA key pair is bound to one digest.
fn cb_sign(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let algo = arg(scope, &a, 0).to_ascii_lowercase();
    let der = match pem_der(&arg(scope, &a, 1)) {
        Some(d) => d,
        None => {
            throw_code(scope, "ERR_CRYPTO_INVALID_KEYTYPE", "sign: the key is not a PEM document");
            return;
        }
    };
    let data = raw_bytes(scope, a.get(2));
    match parse_priv(&der) {
        Some(PrivKey::Rsa(k)) => match rsa_sign_json(&k, &algo, &data) {
            Ok(sig) => set_ab(scope, &mut rv, sig),
            Err(e) => throw_code(scope, "ERR_CRYPTO_OPERATION_FAILED", &e),
        },
        Some(PrivKey::Ed(kp)) => set_ab(scope, &mut rv, kp.sign(&data).as_ref().to_vec()),
        // A curve has its digest here (`ring`): any other would be signed wrong.
        Some(PrivKey::Ec(named, _)) if algo != if named == "P-256" { "sha256" } else { "sha384" } => {
            throw_code(scope, "ERR_CRYPTO_OPERATION_FAILED", &format!("AetoxUnsupported: {algo} with a {named} key"))
        }
        Some(PrivKey::Ec(_, kp)) => {
            let rng = ring::rand::SystemRandom::new();
            match kp.sign(&rng, &data) {
                Ok(sig) => set_ab(scope, &mut rv, sig.as_ref().to_vec()),
                Err(_) => throw_code(scope, "ERR_CRYPTO_OPERATION_FAILED", "sign failed"),
            }
        }
        None => throw_code(scope, "ERR_CRYPTO_INVALID_KEYTYPE", "sign: the key is not a private key"),
    }
}

/// `verifyKey(algo, keyPem, dataLat1, signatureLat1)` → true when the signature
/// is the one that key made over that data. A key that cannot be parsed is
/// false, which is what Node answers for a signature it cannot check.
fn cb_verify(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let algo = arg(scope, &a, 0).to_ascii_lowercase();
    let key = arg(scope, &a, 1);
    let data = raw_bytes(scope, a.get(2));
    let sig = raw_bytes(scope, a.get(3));
    let ok = match pem_der(&key) {
        Some(der) => match pub_from_der(&der) {
            Some(PubKey::Rsa(k)) => rsa_verify_json(&k, &algo, &data, &sig),
            Some(PubKey::Ed(p)) => ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, &p).verify(&data, &sig).is_ok(),
            Some(PubKey::Ec(named, point)) => ring::signature::UnparsedPublicKey::new(ec_verifier(&named), &point)
                .verify(&data, &sig)
                .is_ok(),
            None => false,
        },
        None => false,
    };
    rv.set(v8::Boolean::new(scope, ok).into());
}

// ---- X509Certificate -----------------------------------------------------

fn hex_colon(bytes: &[u8]) -> String {
    let mut out = String::new();
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 {
            out.push(':');
        }
        out.push_str(&format!("{b:02X}"));
    }
    out
}

fn time_text(t: &x509_parser::time::ASN1Time) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let dt = t.to_datetime();
    let month = MONTHS[(dt.month() as u8 as usize).saturating_sub(1).min(11)];
    // Node prints a certificate's times in the shape OpenSSL's `notBefore` has:
    // a space-padded day, then the clock, then the zone.
    format!("{} {:>2} {:02}:{:02}:{:02} {} GMT", month, dt.day(), dt.hour(), dt.minute(), dt.second(), dt.year())
}

fn dn_text(name: &x509_parser::x509::X509Name) -> String {
    let mut parts: Vec<String> = Vec::new();
    for rdn in name.iter() {
        for attr in rdn.iter() {
            let key = match attr.attr_type().to_string().as_str() {
                "2.5.4.3" => "CN".to_string(),
                "2.5.4.6" => "C".to_string(),
                "2.5.4.7" => "L".to_string(),
                "2.5.4.8" => "ST".to_string(),
                "2.5.4.10" => "O".to_string(),
                "2.5.4.11" => "OU".to_string(),
                "2.5.4.5" => "serialNumber".to_string(),
                "1.2.840.113549.1.9.1" => "emailAddress".to_string(),
                other => other.to_string(),
            };
            let value = attr.as_str().map(|s| s.to_string()).unwrap_or_else(|_| hex_colon(attr.attr_value().data));
            parts.push(format!("{key}={value}"));
        }
    }
    parts.join("\n")
}

/// `x509Parse(pem)` → the fields of a certificate, as one JSON object. Node's
/// `X509Certificate` reads these off the DER it was constructed from, and this
/// is the same DER under a parser that hands out the fields.
fn cb_x509(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    use ring::digest;
    use x509_parser::prelude::FromDer;
    let text = arg(scope, &a, 0);
    let Some(der) = pem_der(&text) else {
        throw_code(scope, "ERR_CRYPTO_X509_INVALID", "the certificate is not a PEM document");
        return;
    };
    let cert = match x509_parser::certificate::X509Certificate::from_der(&der) {
        Ok((_, c)) => c,
        Err(e) => {
            throw_code(scope, "ERR_CRYPTO_X509_INVALID", &format!("the certificate could not be parsed: {e}"));
            return;
        }
    };
    let sha1 = digest::digest(&digest::SHA1_FOR_LEGACY_USE_ONLY, &der);
    let sha256 = digest::digest(&digest::SHA256, &der);
    let out = serde_json::json!({
        "subject": dn_text(cert.subject()),
        "issuer": dn_text(cert.issuer()),
        "validFrom": time_text(&cert.validity().not_before),
        "validTo": time_text(&cert.validity().not_after),
        "serialNumber": cert.raw_serial_as_string().replace(':', "").to_uppercase(),
        "fingerprint": hex_colon(sha1.as_ref()),
        "fingerprint256": hex_colon(sha256.as_ref()),
        "raw": b64(&der),
        "ca": false,
        "subjectAltName": "",
    });
    rv.set(v8::String::new(scope, &out.to_string()).unwrap().into());
}

// ---- HKDF -----------------------------------------------------------------

/// The output length `Prk::expand` is asked for. `ring`'s trait carries the
/// length only, which is all RFC 5869 needs to know.
struct OkmLen(usize);

impl ring::hkdf::KeyType for OkmLen {
    fn len(&self) -> usize {
        self.0
    }
}

fn hkdf_algo(name: &str) -> Option<ring::hkdf::Algorithm> {
    let n = name.to_ascii_lowercase().replace(['-', '_'], "");
    Some(match n.as_str() {
        "sha1" => ring::hkdf::HKDF_SHA1_FOR_LEGACY_USE_ONLY,
        "sha256" => ring::hkdf::HKDF_SHA256,
        "sha384" => ring::hkdf::HKDF_SHA384,
        "sha512" => ring::hkdf::HKDF_SHA512,
        _ => return None,
    })
}

/// `hkdf(digest, ikm, salt, info, keylen)` → the derived bytes. Both halves of
/// RFC 5869 are `ring`'s: extract is HMAC over the salt, expand is HMAC over
/// the PRK, and an empty salt is the same key HMAC pads with zeros.
fn cb_hkdf(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let digest = arg(scope, &a, 0);
    let ikm = raw_bytes(scope, a.get(1));
    let salt = raw_bytes(scope, a.get(2));
    let info = raw_bytes(scope, a.get(3));
    let keylen = num_arg(scope, &a, 4) as usize;
    let Some(alg) = hkdf_algo(&digest) else {
        throw_code(scope, "ERR_CRYPTO_INVALID_DIGEST", &format!("Invalid digest: {digest}"));
        return;
    };
    let prk = ring::hkdf::Salt::new(alg, &salt).extract(&ikm);
    let mut out = vec![0u8; keylen];
    let filled = prk.expand(&[&info[..]], OkmLen(keylen)).and_then(|okm| okm.fill(&mut out));
    match filled {
        Ok(()) => set_ab(scope, &mut rv, out),
        Err(_) => throw_code(scope, "ERR_CRYPTO_OPERATION_FAILED", "Deriving bits failed"),
    }
}

// ---- RSA encryption -------------------------------------------------------
//
// `publicEncrypt`/`privateDecrypt` are the two directions of the same
// operation, and `privateEncrypt`/`publicDecrypt` are the same two with the
// roles swapped — which is how PKCS#1 v1.5 type-1 padding gets used as a
// "signature" by callers that predate `sign`. The crate supplies the padded
// pair; the swapped pair is the raw modular exponentiation underneath it.

/// Whether `oaepHash` names a digest this runtime has. Node's default is
/// SHA-1, so that one has to be among them.
fn oaep_hash_ok(hash: &str) -> bool {
    matches!(
        hash.to_ascii_lowercase().replace(['-', '_'], "").as_str(),
        "sha1" | "sha256" | "sha384" | "sha512"
    )
}

fn oaep_encrypt(pk: &rsa::RsaPublicKey, hash: &str, msg: &[u8]) -> Result<Vec<u8>, String> {
    let mut rng = SysRng;
    let out = match hash.to_ascii_lowercase().replace(['-', '_'], "").as_str() {
        "sha1" => pk.encrypt(&mut rng, rsa::Oaep::new::<sha1::Sha1>(), msg),
        "sha256" => pk.encrypt(&mut rng, rsa::Oaep::new::<sha2::Sha256>(), msg),
        "sha384" => pk.encrypt(&mut rng, rsa::Oaep::new::<sha2::Sha384>(), msg),
        "sha512" => pk.encrypt(&mut rng, rsa::Oaep::new::<sha2::Sha512>(), msg),
        _ => return Err(format!("unsupported oaep hash: {hash}")),
    };
    out.map_err(|e| e.to_string())
}

fn oaep_decrypt(sk: &rsa::RsaPrivateKey, hash: &str, ct: &[u8]) -> Result<Vec<u8>, String> {
    let mut rng = SysRng;
    let out = match hash.to_ascii_lowercase().replace(['-', '_'], "").as_str() {
        "sha1" => sk.decrypt(rsa::Oaep::new::<sha1::Sha1>(), ct),
        "sha256" => sk.decrypt(rsa::Oaep::new::<sha2::Sha256>(), ct),
        "sha384" => sk.decrypt(rsa::Oaep::new::<sha2::Sha384>(), ct),
        "sha512" => sk.decrypt(rsa::Oaep::new::<sha2::Sha512>(), ct),
        _ => return Err(format!("unsupported oaep hash: {hash}")),
    };
    let _ = &mut rng;
    out.map_err(|e| e.to_string())
}

/// PKCS#1 v1.5 type-1 block: `00 01 FF…FF 00 <message>`.
fn pad_type1(k: usize, msg: &[u8]) -> Result<Vec<u8>, String> {
    if msg.len() + 11 > k {
        return Err("data too large for key size".to_string());
    }
    let mut em = vec![0xffu8; k];
    em[0] = 0x00;
    em[1] = 0x01;
    em[k - msg.len() - 1] = 0x00;
    em[k - msg.len()..].copy_from_slice(msg);
    Ok(em)
}

fn unpad_type1(em: &[u8]) -> Option<Vec<u8>> {
    if em.len() < 11 || em[0] != 0x00 || em[1] != 0x01 {
        return None;
    }
    let sep = em.iter().skip(2).position(|&b| b != 0xff)? + 2;
    if em[sep] != 0x00 {
        return None;
    }
    Some(em[sep + 1..].to_vec())
}

/// The private-key half of `privateEncrypt`: type-1 padding, then `m^d mod n`.
fn rsa_private_encrypt(k: &rsa::RsaPrivateKey, msg: &[u8]) -> Result<Vec<u8>, String> {
    use rsa::traits::{PrivateKeyParts, PublicKeyParts};
    let em = pad_type1(k.size(), msg)?;
    let m = rsa::BigUint::from_bytes_be(&em);
    let s = m.modpow(k.d(), k.n());
    let mut out = s.to_bytes_be();
    while out.len() < k.size() {
        out.insert(0, 0);
    }
    Ok(out)
}

/// The public-key half of `publicDecrypt`: `s^e mod n`, then type-1 unpadding.
fn rsa_public_decrypt(k: &rsa::RsaPublicKey, ct: &[u8]) -> Result<Vec<u8>, String> {
    use rsa::traits::PublicKeyParts;
    if ct.len() != k.size() {
        return Err("wrong signature length".to_string());
    }
    let s = rsa::BigUint::from_bytes_be(ct);
    let mut em = s.modpow(k.e(), k.n()).to_bytes_be();
    while em.len() < k.size() {
        em.insert(0, 0);
    }
    unpad_type1(&em).ok_or_else(|| "pkcs decoding error".to_string())
}

/// `rsaCrypt(op, keyPem, data, padding, oaepHash)` → the bytes. `op` is the
/// Node function name so the error each direction raises stays its own.
fn cb_rsa_crypt(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let op = arg(scope, &a, 0);
    let key_text = arg(scope, &a, 1);
    let data = raw_bytes(scope, a.get(2));
    let padding = num_arg(scope, &a, 3);
    let oaep_hash = arg(scope, &a, 4);
    let Some(der) = pem_der(&key_text) else {
        throw_code(scope, "ERR_CRYPTO_INVALID_KEYTYPE", "the key is not a PEM document");
        return;
    };
    // A decryption that fails its padding check is Node's
    // `ERR_CRYPTO_OPERATION_FAILED`, not a distinguishable parse error: the
    // point of the padding is that the failure says nothing.
    let fail = |scope: &mut v8::PinScope, what: &str| {
        throw_code(scope, "ERR_CRYPTO_OPERATION_FAILED", what);
    };
    let hash = if oaep_hash.is_empty() { "sha1".to_string() } else { oaep_hash.clone() };
    if padding != 1 && !oaep_hash_ok(&hash) {
        throw_code(scope, "ERR_CRYPTO_INVALID_DIGEST", &format!("Invalid digest: {oaep_hash}"));
        return;
    }
    match op.as_str() {
        "publicEncrypt" => {
            let Some(PubKey::Rsa(pk)) = parse_pub(&der) else {
                fail(scope, "error:02001003:rsa routines::no public key");
                return;
            };
            let out = if padding == 1 {
                let mut rng = SysRng;
                pk.encrypt(&mut rng, rsa::Pkcs1v15Encrypt, &data).map_err(|e| e.to_string())
            } else {
                oaep_encrypt(&pk, &hash, &data)
            };
            match out {
                Ok(out) => set_ab(scope, &mut rv, out),
                Err(e) => fail(scope, &e),
            }
        }
        "privateDecrypt" => {
            let Some(PrivKey::Rsa(sk)) = parse_priv(&der) else {
                fail(scope, "error:02001003:rsa routines::no private key");
                return;
            };
            let out = if padding == 1 {
                sk.decrypt(rsa::Pkcs1v15Encrypt, &data).map_err(|e| e.to_string())
            } else {
                oaep_decrypt(&sk, &hash, &data)
            };
            match out {
                Ok(out) => set_ab(scope, &mut rv, out),
                Err(e) => fail(scope, &e),
            }
        }
        "privateEncrypt" => {
            let Some(PrivKey::Rsa(sk)) = parse_priv(&der) else {
                fail(scope, "error:02001003:rsa routines::no private key");
                return;
            };
            match rsa_private_encrypt(&sk, &data) {
                Ok(out) => set_ab(scope, &mut rv, out),
                Err(e) => fail(scope, &e),
            }
        }
        _ => {
            let Some(PubKey::Rsa(pk)) = parse_pub(&der) else {
                fail(scope, "error:02001003:rsa routines::no public key");
                return;
            };
            match rsa_public_decrypt(&pk, &data) {
                Ok(out) => set_ab(scope, &mut rv, out),
                Err(e) => fail(scope, &e),
            }
        }
    }
}

// ---- the rest of a certificate --------------------------------------------
//
// `X509Certificate` reads four more things than the JSON `x509Parse` fills:
// the subject's public key (as a `KeyObject`), the extended key usages, the
// subject alternative names, and the two questions a caller asks a
// certificate — does this private key belong to it, and does this key verify
// its signature. All three are answers about DER, so they are answered here.

/// One dotted OID out of the bytes of a DER `OBJECT IDENTIFIER`, its tag and
/// length already stripped.
fn oid_text(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let mut parts: Vec<u64> = vec![(bytes[0] / 40) as u64, (bytes[0] % 40) as u64];
    let mut acc: u64 = 0;
    for &b in &bytes[1..] {
        acc = (acc << 7) | (b & 0x7f) as u64;
        if b & 0x80 == 0 {
            parts.push(acc);
            acc = 0;
        }
    }
    parts.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(".")
}

/// The EKU OIDs a certificate lists, in the order the extension holds them.
/// The extension's value is a DER SEQUENCE of OIDs and nothing else, so the
/// list is read off it directly rather than rebuilt from a parsed struct.
fn eku_oids(cert: &x509_parser::certificate::X509Certificate) -> Vec<String> {
    const EKU: &str = "2.5.29.37";
    let mut out: Vec<String> = Vec::new();
    for ext in cert.extensions() {
        if ext.oid.to_string() != EKU {
            continue;
        }
        let mut i = 0usize;
        let v = ext.value;
        while i + 1 < v.len() {
            if v[i] != 0x06 {
                i += 1;
                continue;
            }
            let len = v[i + 1] as usize;
            let start = i + 2;
            if start + len > v.len() {
                break;
            }
            out.push(oid_text(&v[start..start + len]));
            i = start + len;
        }
        break;
    }
    out
}

/// `DNS:example.com, IP Address:1.2.3.4` — Node's rendering of the SAN list.
fn san_text(cert: &x509_parser::certificate::X509Certificate) -> String {
    use x509_parser::extensions::{GeneralName, ParsedExtension};
    let mut parts: Vec<String> = Vec::new();
    for ext in cert.extensions() {
        if let ParsedExtension::SubjectAlternativeName(san) = ext.parsed_extension() {
            for name in &san.general_names {
                match name {
                    GeneralName::DNSName(d) => parts.push(format!("DNS:{d}")),
                    GeneralName::RFC822Name(m) => parts.push(format!("email:{m}")),
                    GeneralName::URI(u) => parts.push(format!("URI:{u}")),
                    GeneralName::IPAddress(ip) => {
                        let text = match ip.len() {
                            4 => format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3]),
                            16 => {
                                let mut groups: Vec<String> = Vec::new();
                                for c in ip.chunks(2) {
                                    groups.push(format!("{:x}", u16::from_be_bytes([c[0], c[1]])));
                                }
                                groups.join(":")
                            }
                            _ => hex_colon(ip),
                        };
                        parts.push(format!("IP Address:{text}"));
                    }
                    other => parts.push(format!("{other:?}")),
                }
            }
        }
    }
    parts.join(", ")
}

fn cert_of(der: &[u8]) -> Option<x509_parser::certificate::X509Certificate<'_>> {
    use x509_parser::prelude::FromDer;
    x509_parser::certificate::X509Certificate::from_der(der).ok().map(|(_, c)| c)
}

/// `x509PublicKey(pem)` → the subject's SPKI (PEM), the EKU list and the SAN
/// text, as one JSON object.
fn cb_x509_public_key(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let Some(der) = pem_der(&arg(scope, &a, 0)) else {
        throw_code(scope, "ERR_CRYPTO_X509_INVALID", "the certificate is not a PEM document");
        return;
    };
    let Some(cert) = cert_of(&der) else {
        throw_code(scope, "ERR_CRYPTO_X509_INVALID", "the certificate could not be parsed");
        return;
    };
    let spki = cert.tbs_certificate.subject_pki.raw;
    let out = serde_json::json!({
        "public": pem_encode("PUBLIC KEY", spki),
        "keyUsage": eku_oids(&cert),
        "subjectAltName": san_text(&cert),
    });
    rv.set(v8::String::new(scope, &out.to_string()).unwrap().into());
}

/// The SPKI a private key stands for, in the same DER a certificate carries.
fn spki_of_private(der: &[u8]) -> Option<Vec<u8>> {
    use rsa::pkcs8::EncodePublicKey;
    match parse_priv(der)? {
        PrivKey::Rsa(k) => k.to_public_key().to_public_key_der().ok().map(|d| d.as_bytes().to_vec()),
        PrivKey::Ec(named, kp) => {
            use ring::signature::KeyPair;
            let (oid, _, _, _) = ec_curve(&named)?;
            Some(ec_spki(oid, kp.public_key().as_ref()))
        }
        PrivKey::Ed(kp) => {
            use ring::signature::KeyPair;
            Some([&ED_PUBLIC[..], kp.public_key().as_ref()].concat())
        }
    }
}

/// `x509CheckPrivateKey(certPem, keyPem)` → does that key belong to the
/// certificate. Node compares the two public halves; so does this, first as
/// the DER they encode to and then, when an encoder wrote the same key with
/// different parameters, by the modulus or the point itself.
fn cb_x509_check_private_key(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let ok = (|| {
        let cert_der = pem_der(&arg(scope, &a, 0))?;
        let cert = cert_of(&cert_der)?;
        let key_der = pem_der(&arg(scope, &a, 1))?;
        let theirs = spki_of_private(&key_der)?;
        if theirs == cert.tbs_certificate.subject_pki.raw {
            return Some(true);
        }
        // A second reading of "same key": the public key parsed out of both
        // sides, compared on the numbers that define it.
        let mine = parse_pub(&theirs);
        let cert_pub = parse_pub(cert.tbs_certificate.subject_pki.raw);
        Some(match (mine, cert_pub) {
            (Some(PubKey::Rsa(x)), Some(PubKey::Rsa(y))) => {
                use rsa::traits::PublicKeyParts;
                x.n() == y.n() && x.e() == y.e()
            }
            (Some(PubKey::Ec(_, x)), Some(PubKey::Ec(_, y))) => x == y,
            _ => false,
        })
    })()
    .unwrap_or(false);
    rv.set(v8::Boolean::new(scope, ok).into());
}

/// `x509Verify(certPem, keyPem)` → did that key sign this certificate. The
/// signature is over the TBS DER, which the parser keeps, and the algorithm is
/// the one the certificate names in its outer signature field.
fn cb_x509_verify(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let ok = (|| {
        let cert_der = pem_der(&arg(scope, &a, 0))?;
        let cert = cert_of(&cert_der)?;
        let key_der = pem_der(&arg(scope, &a, 1))?;
        let pub_key = pub_from_der(&key_der)?;
        let tbs: &[u8] = cert.tbs_certificate.as_ref();
        let sig: &[u8] = &cert.signature_value.data;
        let oid = cert.signature_algorithm.algorithm.to_string();
        Some(match (oid.as_str(), pub_key) {
            ("1.2.840.113549.1.1.11", PubKey::Rsa(k)) => rsa_verify_json(&k, "sha256", tbs, sig),
            ("1.2.840.113549.1.1.12", PubKey::Rsa(k)) => rsa_verify_json(&k, "sha384", tbs, sig),
            ("1.2.840.113549.1.1.13", PubKey::Rsa(k)) => rsa_verify_json(&k, "sha512", tbs, sig),
            ("1.2.840.10045.4.3.2", PubKey::Ec(named, point)) => {
                ring::signature::UnparsedPublicKey::new(ec_verifier(&named), &point).verify(tbs, sig).is_ok()
            }
            ("1.2.840.10045.4.3.3", PubKey::Ec(named, point)) => {
                ring::signature::UnparsedPublicKey::new(ec_verifier(&named), &point).verify(tbs, sig).is_ok()
            }
            _ => false,
        })
    })()
    .unwrap_or(false);
    rv.set(v8::Boolean::new(scope, ok).into());
}

fn crc32_bytes(data: &[u8]) -> u32 {
    crate::zlib::crc32(0, data)
}

fn zlib_level(level: i32) -> u8 {
    if (0..=9).contains(&level) {
        level as u8
    } else {
        6
    }
}

fn zlib_compress(data: &[u8], level: i32, raw: bool) -> Vec<u8> {
    let lvl = zlib_level(level);
    if raw {
        miniz_oxide::deflate::compress_to_vec(data, lvl)
    } else {
        miniz_oxide::deflate::compress_to_vec_zlib(data, lvl)
    }
}

fn zlib_decompress(data: &[u8], raw: bool) -> Result<Vec<u8>, String> {
    let r = if raw {
        miniz_oxide::inflate::decompress_to_vec(data)
    } else {
        miniz_oxide::inflate::decompress_to_vec_zlib(data)
    };
    r.map_err(|e| format!("{:?}", e))
}

fn gzip_compress(data: &[u8], level: i32) -> Vec<u8> {
    let mut out = vec![0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0xff];
    out.extend(zlib_compress(data, level, true));
    out.extend(crc32_bytes(data).to_le_bytes());
    out.extend((data.len() as u32).to_le_bytes());
    out
}

fn gzip_decompress(data: &[u8]) -> Result<Vec<u8>, String> {
    if data.len() < 18 || data[0] != 0x1f || data[1] != 0x8b || data[2] != 8 {
        return Err("incorrect header check".into());
    }
    let flags = data[3];
    let mut i = 10usize;
    if flags & 0x04 != 0 {
        if i + 2 > data.len() {
            return Err("unexpected end of file".into());
        }
        let xlen = u16::from_le_bytes([data[i], data[i + 1]]) as usize;
        i += 2 + xlen;
    }
    if flags & 0x08 != 0 {
        while i < data.len() && data[i] != 0 {
            i += 1;
        }
        i += 1;
    }
    if flags & 0x10 != 0 {
        while i < data.len() && data[i] != 0 {
            i += 1;
        }
        i += 1;
    }
    if flags & 0x02 != 0 {
        i += 2;
    }
    let end = data.len().saturating_sub(8);
    if i >= end {
        return Err("unexpected end of file".into());
    }
    zlib_decompress(&data[i..end], true)
}

fn cb_zlib_deflate(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let data = raw_bytes(scope, a.get(0));
    let level = js_str(scope, a.get(1)).parse::<i32>().unwrap_or(-1);
    let raw = js_str(scope, a.get(2)) == "true";
    rv.set(ab_of(scope, zlib_compress(&data, level, raw)).into());
}

fn cb_zlib_inflate(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let data = raw_bytes(scope, a.get(0));
    let raw = js_str(scope, a.get(1)) == "true";
    match zlib_decompress(&data, raw) {
        Ok(v) => rv.set(ab_of(scope, v).into()),
        Err(e) => throw_code(scope, "Z_DATA_ERROR", &format!("Z_DATA_ERROR: {}", e)),
    }
}

fn cb_zlib_gzip(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let data = raw_bytes(scope, a.get(0));
    let level = js_str(scope, a.get(1)).parse::<i32>().unwrap_or(-1);
    rv.set(ab_of(scope, gzip_compress(&data, level)).into());
}

fn cb_zlib_gunzip(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let data = raw_bytes(scope, a.get(0));
    match gzip_decompress(&data) {
        Ok(v) => rv.set(ab_of(scope, v).into()),
        Err(e) => throw_code(scope, "Z_DATA_ERROR", &format!("Z_DATA_ERROR: {}", e)),
    }
}

// ---- the streaming codecs ------------------------------------------------
//
// `createGzip()` and the rest: one codec alive across chunks, held in
// `zlib.rs`. These four are the whole bridge — a stream is an id, chunks go in
// and come back as latin1, and the JS side is a Transform over it.

fn cb_zlib_stream_new(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let name = arg(scope, &a, 0);
    let opts = arg(scope, &a, 1);
    let Some(kind) = crate::zlib::Kind::from_name(&name) else {
        throw_code(
            scope,
            "ERR_INVALID_ARG_VALUE",
            &format!("zlib: {name} is not a codec this runtime has"),
        );
        return;
    };
    match crate::zlib::create(kind, &opts) {
        Ok(id) => rv.set(v8::Number::new(scope, id as f64).into()),
        Err(e) => throw_code(scope, "Z_STREAM_ERROR", &format!("Z_STREAM_ERROR: {}", e.msg)),
    }
}

/// Set one property on an error or result object, ignoring a key V8 will not
/// intern (which is a failure the caller could do nothing about anyway).
fn set_prop(
    scope: &mut v8::PinScope,
    obj: v8::Local<v8::Object>,
    key: &str,
    v: v8::Local<v8::Value>,
) {
    if let Some(k) = v8::String::new(scope, key) {
        let _ = obj.set(scope, k.into(), v);
    }
}

/// The error Node's zlib throws: `code` and `errno` are what a caller branches
/// on, `message` is the phrase. The zlib family has always put the code in
/// front of the phrase here (`Z_DATA_ERROR: incorrect header check`), and that
/// stays; a Zstd failure carries the sentence `zstd_errors.h` gives it, which
/// is the sentence Node prints for the same bytes.
fn zlib_throw(scope: &mut v8::PinScope, e: crate::zlib::Failure) {
    let msg = if e.code == "Z_DATA_ERROR" {
        format!("{}: {}", e.code, e.msg)
    } else {
        e.msg
    };
    let Some(m) = v8::String::new(scope, &msg) else {
        return;
    };
    let err = v8::Exception::error(scope, m);
    if let Ok(obj) = v8::Local::<v8::Object>::try_from(err) {
        set_prop(scope, obj, "code", v8::String::new(scope, e.code).unwrap().into());
        set_prop(scope, obj, "errno", v8::Number::new(scope, e.errno as f64).into());
    }
    scope.throw_exception(err);
}

fn cb_zlib_stream_write(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = int_arg(scope, &a, 0) as u32;
    let data = raw_bytes(scope, a.get(1));
    let flush = arg(scope, &a, 2);
    match crate::zlib::write_named(id, &data, &flush) {
        Ok(v) => rv.set(ab_of(scope, v).into()),
        Err(e) => zlib_throw(scope, e),
    }
}

fn cb_zlib_stream_finish(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = int_arg(scope, &a, 0) as u32;
    match crate::zlib::finish(id) {
        Ok(v) => rv.set(ab_of(scope, v).into()),
        Err(e) => zlib_throw(scope, e),
    }
}

fn cb_zlib_stream_free(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = int_arg(scope, &a, 0) as u32;
    crate::zlib::free(id);
}

// ---- v8 serialisation ----------------------------------------------------
//
// `v8.serialize`, `v8.deserialize` and the two classes are V8's structured
// clone over V8's own wire format, so the bytes a value turns into here are the
// bytes node produces for it: it is the same `ValueSerializer` on the same
// version. Nothing in this section invents a format.
//
// A `ValueSerializer` is tied to the isolate and to the scope it was made in,
// so it can neither outlive the callback nor be kept for the next one. That is
// why the JS side keeps the *calls* — `writeHeader()`, `writeValue(v)`, and the
// `write*` helpers — and replays them in one crossing at `releaseBuffer()`, and
// why a `Deserializer` re-reads its buffer from the start for each `readValue()`
// it is asked for instead of holding a V8 object between calls. The cost is one
// extra pass per call; what it buys is that no V8 handle is ever stored
// anywhere it could be collected out from under us.

/// The delegate a plain `v8.serialize` needs. V8 asks it only for a value it
/// cannot clone, and the default `has_custom_host_object` (false) keeps it from
/// being asked about anything else — which is what makes `serialize` plain
/// data only, exactly as in Node.
struct V8SerImpl;

impl v8::ValueSerializerImpl for V8SerImpl {
    fn throw_data_clone_error<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        message: v8::Local<'s, v8::String>,
    ) {
        // V8's own sentence, which is the one Node rethrows.
        let exc = v8::Exception::error(scope, message);
        scope.throw_exception(exc);
    }
}

/// Deserialisation. `serialize` never writes a host object, so the tag that
/// reaches `read_host_object` is not one of ours: it is a byte an older V8 used
/// for something else (see the method).
struct V8DeImpl;

impl v8::ValueDeserializerImpl for V8DeImpl {
    /// V8 12 — the V8 in Node 22 — wrote a small typed array inline under tag
    /// 0x5C; V8 158 reads that byte as `kHostObject` and asks the embedder to
    /// rebuild it, which nothing here can. Node's own sentence for data it
    /// cannot read is the honest answer, and not the placeholder the crate's
    /// default would throw.
    fn read_host_object<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        _de: &dyn v8::ValueDeserializerHelper,
    ) -> Option<v8::Local<'s, v8::Object>> {
        let msg = v8::String::new(scope, "Unable to deserialize cloned data.")?;
        let exc = v8::Exception::error(scope, msg);
        scope.throw_exception(exc);
        None
    }
}

/// How many elements an array-like holds. `Object::get_index` reaches the
/// elements themselves; the count is the object's own `length`, which is what
/// an array or an arguments-style object answers with.
fn list_len(scope: &mut v8::PinScope, obj: v8::Local<v8::Object>) -> u32 {
    let n = crate::host::get_prop(scope, obj, "length").and_then(|v| v.number_value(scope));
    match n {
        Some(x) => x.max(0.0) as u32,
        None => 0,
    }
}

/// Re-tie a value from a callback argument's lifetime to the scope it is used
/// in — `FunctionCallbackArguments::get` and `PinScope` carry independent ones
/// and the serializer needs both. The same trick `worker.rs` uses.
fn rebind_value<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    v: v8::Local<'_, v8::Value>,
) -> v8::Local<'s, v8::Value> {
    let g = v8::Global::new(scope, v);
    v8::Local::new(scope, &g)
}

/// `v8Serialize([["header"], ["value", v], ["u32", n], ...])` → the bytes.
///
/// One op per JS call, in the order the caller made them: the same sequence the
/// serializer would have run, replayed into one `ValueSerializer` so that the
/// buffer is V8's, byte for byte.
fn cb_v8_serialize_ops(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let Some(ops) = a.get(0).to_object(scope) else {
        throw_code(
            scope,
            "ERR_INVALID_ARG_TYPE",
            "v8.serialize: the operations must be an array",
        );
        return;
    };
    let context = scope.get_current_context();
    let ser = v8::ValueSerializer::new(scope, Box::new(V8SerImpl));
    let n = list_len(scope, ops);
    for i in 0..n {
        let Some(op) = ops.get_index(scope, i).and_then(|v| v.to_object(scope)) else {
            continue;
        };
        let tag = match op.get_index(scope, 0) {
            Some(v) => js_str(scope, v),
            None => continue,
        };
        match tag.as_str() {
            "header" => ser.write_header(),
            "value" => {
                let Some(v) = op.get_index(scope, 1) else {
                    continue;
                };
                let v = rebind_value(scope, v);
                if ser.write_value(context, v) != Some(true) {
                    // The delegate above has thrown V8's clone error; the
                    // buffer is not a buffer any more and must not be returned.
                    return;
                }
            }
            "u32" => {
                let x = op.get_index(scope, 1);
                let x = x.and_then(|v| v.number_value(scope)).unwrap_or(0.0);
                ser.write_uint32(x as u32);
            }
            "u64" => {
                let x = op.get_index(scope, 1);
                if let Some(b) = x.and_then(|v| v.to_big_int(scope)) {
                    let (n, _) = b.u64_value();
                    ser.write_uint64(n);
                }
            }
            "f64" => {
                let x = op.get_index(scope, 1);
                let x = x.and_then(|v| v.number_value(scope)).unwrap_or(0.0);
                ser.write_double(x);
            }
            // Raw bytes, as V8's own `writeRawBytes`: a caller building a
            // frame by hand (a worker's envelope, say) writes them here.
            "raw" => {
                let Some(v) = op.get_index(scope, 1) else {
                    continue;
                };
                let bytes = raw_bytes(scope, v);
                ser.write_raw_bytes(&bytes);
            }
            // A transferred ArrayBuffer: V8 carries the bytes inside the
            // buffer being written, keyed by this id, and the receiver hands
            // the same id its own buffer back at `transferArrayBuffer`.
            "xfer" => {
                let id = op.get_index(scope, 1);
                let id = id.and_then(|v| v.number_value(scope)).unwrap_or(0.0) as u32;
                let ab = op.get_index(scope, 2);
                if let Some(ab) = ab.and_then(|v| v8::Local::<v8::ArrayBuffer>::try_from(v).ok()) {
                    ser.transfer_array_buffer(id, ab);
                }
            }
            _ => {}
        }
    }
    rv.set(ab_of(scope, ser.release()).into());
}

/// `v8DeserializeHeader(bytes)` → the header was one V8 wrote. Only the header
/// is read, so this is the cheap check a caller can make before reading.
fn cb_v8_deserialize_header(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let data = raw_bytes(scope, a.get(0));
    let context = scope.get_current_context();
    let de = v8::ValueDeserializer::new(scope, Box::new(V8DeImpl), &data);
    if let Some(ok) = de.read_header(context) {
        rv.set(v8::Boolean::new(scope, ok).into());
    }
}

/// `v8DeserializeAt(bytes, index, transfers)` → the value at `index`.
///
/// V8 keeps no "bytes consumed" for a value, so the i-th value of a buffer is
/// reached by reading the ones before it; the loop stops on the one asked for
/// and never reads past it. `transfers` is the `transferArrayBuffer` table,
/// replayed for this reading: `[[id, arrayBuffer], ...]`.
fn cb_v8_deserialize_at(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let data = raw_bytes(scope, a.get(0));
    let index = int_arg(scope, &a, 1).max(0) as usize;
    let context = scope.get_current_context();
    // Declared after `data`, so it is dropped before it: V8 keeps a pointer
    // into those bytes for as long as the deserializer lives.
    let de = v8::ValueDeserializer::new(scope, Box::new(V8DeImpl), &data);
    if let Some(list) = a.get(2).to_object(scope) {
        for i in 0..list_len(scope, list) {
            let Some(pair) = list.get_index(scope, i).and_then(|v| v.to_object(scope)) else {
                continue;
            };
            let id = match pair.get_index(scope, 0) {
                Some(v) => v.number_value(scope).unwrap_or(0.0) as u32,
                None => 0,
            };
            let ab = pair.get_index(scope, 1);
            if let Some(ab) = ab.and_then(|v| v8::Local::<v8::ArrayBuffer>::try_from(v).ok()) {
                de.transfer_array_buffer(id, ab);
            }
        }
    }
    // A header V8 did not write is its own error, thrown here and left for the
    // caller: `Unable to deserialize cloned data due to invalid or unsupported
    // version.` is the sentence Node prints for the same bytes.
    if de.read_header(context) != Some(true) {
        return;
    }
    let mut seen = 0usize;
    while let Some(v) = de.read_value(context) {
        if seen == index {
            rv.set(v);
            return;
        }
        seen += 1;
    }
    // A read past the last value throws `Unable to deserialize cloned data.`
    // inside V8, which is exactly Node's answer for the same call.
}

// ---- fs.watch ------------------------------------------------------------
//
// `fs.watch` — a real one, not a polling shim, because Vite's chokidar makes
// one per directory (and one per file) in the tree it serves: polling 1 483
// files eight times a second is a core's worth of `stat`, and a dev server that
// eats a core to notice an edit is not a dev server anyone would keep.
//
// On Windows: `ReadDirectoryChangesW` on a directory handle, blocking in its own
// thread, which is what libuv does for the same call. It reports the file name
// relative to the watched directory and the action — created, removed,
// modified, renamed — and Node's own mapping is kept: creation and removal are
// `rename`, a modification is `change`.
//
// Elsewhere: the same contract from a 100 ms stat scan, since std has no
// portable directory-change API and this file must build on Linux and macOS CI
// too.
//
// Delivery rides the socket queue: a watch is registered in `NetState` as a live
// entry, so the event loop waits on it (an open watch keeps the job alive
// exactly as an open socket does) and `__aetoxNetEvent(id, "watch", ...)` wakes
// it the moment the OS reports a change.

fn watches() -> &'static std::sync::Mutex<std::collections::HashMap<u32, Arc<SockEntry>>> {
    static W: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<u32, Arc<SockEntry>>>> =
        std::sync::OnceLock::new();
    W.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// The bytes of one watch event: the event name, a NUL, and the name of the
/// file it is about (`change\0src/App.svelte`). Neither half can contain NUL.
fn watch_event(kind: &str, name: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(kind.len() + 1 + name.len());
    out.extend_from_slice(kind.as_bytes());
    out.push(0);
    out.extend_from_slice(name.as_bytes());
    out
}

/// `watchStart(path, recursive)` → id. The path may be a file or a directory:
/// a file is watched through its directory, filtered to that one name, which is
/// what libuv does for the same call on Windows.
fn cb_watch_start(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let disp = j.resolve_path(&arg(scope, &a, 0));
    let Some(real) = crate::host::real_path_cached(&disp) else {
        let msg = j.denied("fs", &disp.display().to_string());
        throw_code(scope, &msg, &msg);
        return;
    };
    if !j.allow_real(&real) {
        let msg = j.denied("fs", &disp.display().to_string());
        throw_code(scope, &msg, &msg);
        return;
    }
    let recursive = js_str(scope, a.get(1)) == "true";
    let st = j.net.clone();
    let id = st.new_id();
    rv.set(v8::Number::new(scope, id as f64).into());

    let (dir, only) = match std::fs::metadata(&real) {
        Ok(md) if md.is_dir() => (real.clone(), None),
        Ok(_) => {
            let only = real
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            match real.parent() {
                Some(p) => (p.to_path_buf(), Some(only)),
                None => (real.clone(), None),
            }
        }
        Err(e) => {
            st.push(id, "watch", watch_event("error", &format!("ENOENT: {} '{}'", e.kind(), disp.display())));
            st.push(id, "watch", watch_event("close", ""));
            return;
        }
    };
    let entry = SockEntry::new();
    watches().lock().map(|mut m| m.insert(id, entry.clone())).ok();
    st.register(id, entry.clone());
    st.opened();
    let st2 = st.clone();
    let stop = entry.clone();
    std::thread::spawn(move || {
        watch_loop(st2.clone(), id, dir, recursive, only, stop.clone());
        st2.push(id, "watch", watch_event("close", ""));
        let counted = st2
            .get(id)
            .map(|e| !e.released.swap(true, Ordering::SeqCst))
            .unwrap_or(true);
        st2.forget(id);
        watches().lock().map(|mut m| m.remove(&id)).ok();
        if counted {
            st2.closed();
        }
    });
}

/// `watchRef(id, on)` — `unref()` on a watcher. The handle stays open and its
/// events are still delivered; what changes is whether the event loop waits for
/// it, which is exactly what `unref` means for a socket.
fn cb_watch_ref(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = js_str(scope, a.get(0)).parse::<u32>().unwrap_or(0);
    let on = js_str(scope, a.get(1)) == "true";
    let st = job().net.clone();
    let Some(e) = st.get(id) else { return };
    if on {
        if e.released.swap(false, Ordering::SeqCst) {
            st.opened();
        }
    } else if !e.released.swap(true, Ordering::SeqCst) {
        st.closed();
    }
}

/// `watchStop(id)` — the thread notices within one OS call and closes.
fn cb_watch_stop(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = js_str(scope, a.get(0)).parse::<u32>().unwrap_or(0);
    let st = job().net.clone();
    if let Some(e) = st.get(id) {
        e.stop.store(true, Ordering::SeqCst);
        st.cv.notify_all();
    }
}

#[cfg(windows)]
mod win {
    pub const FILE_LIST_DIRECTORY: u32 = 0x0001;
    pub const FILE_SHARE_ALL: u32 = 0x0000_0007;
    pub const OPEN_EXISTING: u32 = 3;
    pub const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    pub const FILTER: u32 = 0x0000_0001 /*FILE_NAME*/ | 0x0000_0002 /*DIR_NAME*/
        | 0x0000_0008 /*SIZE*/ | 0x0000_0010 /*LAST_WRITE*/;
    pub const INVALID_HANDLE_VALUE: isize = -1;

    extern "system" {
        pub fn CreateFileW(
            lp_file_name: *const u16,
            desired_access: u32,
            share_mode: u32,
            security: *mut core::ffi::c_void,
            creation: u32,
            flags: u32,
            template: isize,
        ) -> isize;
        pub fn ReadDirectoryChangesW(
            handle: isize,
            buffer: *mut core::ffi::c_void,
            len: u32,
            watch_subtree: i32,
            filter: u32,
            bytes: *mut u32,
            overlapped: *mut core::ffi::c_void,
            completion: *mut core::ffi::c_void,
        ) -> i32;
        pub fn CloseHandle(handle: isize) -> i32;
    }
}

#[cfg(windows)]
fn watch_loop(
    st: Arc<NetState>,
    id: u32,
    dir: std::path::PathBuf,
    recursive: bool,
    only: Option<String>,
    entry: Arc<SockEntry>,
) {
    use std::os::windows::ffi::OsStrExt;
    let mut wide: Vec<u16> = dir.as_os_str().encode_wide().collect();
    wide.push(0);
    let handle = unsafe {
        win::CreateFileW(
            wide.as_ptr(),
            win::FILE_LIST_DIRECTORY,
            win::FILE_SHARE_ALL,
            std::ptr::null_mut(),
            win::OPEN_EXISTING,
            win::FILE_FLAG_BACKUP_SEMANTICS,
            0,
        )
    };
    if handle == win::INVALID_HANDLE_VALUE {
        let e = std::io::Error::last_os_error();
        st.push(id, "watch", watch_event("error", &format!("watch {}: {}", dir.display(), e)));
        return;
    }
    // 64 KiB of notifications per call, 8-byte aligned: FILE_NOTIFY_INFORMATION
    // is a chain of u32-length records and an unaligned buffer is undefined.
    let mut buf = vec![0u64; 8192];
    loop {
        if entry.stop.load(Ordering::SeqCst) {
            break;
        }
        let mut got: u32 = 0;
        let ok = unsafe {
            win::ReadDirectoryChangesW(
                handle,
                buf.as_mut_ptr() as *mut core::ffi::c_void,
                (buf.len() * 8) as u32,
                if recursive { 1 } else { 0 },
                win::FILTER,
                &mut got,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if entry.stop.load(Ordering::SeqCst) {
            break;
        }
        if ok == 0 {
            let e = std::io::Error::last_os_error();
            st.push(id, "watch", watch_event("error", &format!("watch {}: {}", dir.display(), e)));
            break;
        }
        let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, got as usize) };
        let mut off = 0usize;
        loop {
            if off + 12 > bytes.len() {
                break;
            }
            let next = u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]);
            let action = u32::from_le_bytes([
                bytes[off + 4],
                bytes[off + 5],
                bytes[off + 6],
                bytes[off + 7],
            ]);
            let len = u32::from_le_bytes([
                bytes[off + 8],
                bytes[off + 9],
                bytes[off + 10],
                bytes[off + 11],
            ]) as usize;
            let start = off + 12;
            let end = (start + len).min(bytes.len());
            let mut units: Vec<u16> = Vec::with_capacity(len / 2);
            let mut i = start;
            while i + 1 < end {
                units.push(u16::from_le_bytes([bytes[i], bytes[i + 1]]));
                i += 2;
            }
            let name = String::from_utf16_lossy(&units);
            let name = name.replace('\\', "/");
            let keep = match &only {
                Some(want) => name == want.replace('\\', "/"),
                None => true,
            };
            if keep {
                // 1 added, 2 removed, 4 renamed-from, 5 renamed-to → `rename`
                // (Node's mapping); 3 modified → `change`.
                let kind = match action {
                    1 | 2 | 4 | 5 => "rename",
                    _ => "change",
                };
                st.push(id, "watch", watch_event(kind, &name));
            }
            if next == 0 {
                break;
            }
            off += next as usize;
        }
    }
    unsafe {
        win::CloseHandle(handle);
    }
}

/// The no-Windows shape: a stat scan every 100 ms, diffed against the previous
/// walk. mtime alone is not enough on a filesystem with coarse timestamps (a
/// rewrite within the same tick keeps it), so size comes with it.
#[cfg(not(windows))]
fn watch_loop(
    st: Arc<NetState>,
    id: u32,
    dir: std::path::PathBuf,
    recursive: bool,
    only: Option<String>,
    entry: Arc<SockEntry>,
) {
    type Snap = std::collections::HashMap<std::path::PathBuf, (u64, u64)>;
    fn walk(root: &std::path::Path, recursive: bool, out: &mut Snap) {
        let Ok(rd) = std::fs::read_dir(root) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(md) = e.metadata() else { continue };
            let mtime = md
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0);
            out.insert(p.clone(), (mtime, md.len()));
            if recursive && md.is_dir() {
                walk(&p, true, out);
            }
        }
    }
    let base = dir.clone();
    let mut prev: Snap = std::collections::HashMap::new();
    walk(&base, recursive, &mut prev);
    loop {
        for _ in 0..10 {
            if entry.stop.load(Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let mut cur: Snap = std::collections::HashMap::new();
        walk(&base, recursive, &mut cur);
        let rel = |p: &std::path::Path| -> String {
            p.strip_prefix(&base)
                .map(|r| r.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| p.to_string_lossy().replace('\\', "/"))
        };
        for (p, (mtime, len)) in cur.iter() {
            if let Some(want) = &only {
                if rel(p) != want.replace('\\', "/") {
                    continue;
                }
            }
            match prev.get(p) {
                None => st.push(id, "watch", watch_event("rename", &rel(p))),
                Some((m0, l0)) if m0 != mtime || l0 != len => {
                    st.push(id, "watch", watch_event("change", &rel(p)))
                }
                _ => {}
            }
        }
        for p in prev.keys() {
            if !cur.contains_key(p) {
                if let Some(want) = &only {
                    if rel(p) != want.replace('\\', "/") {
                        continue;
                    }
                }
                st.push(id, "watch", watch_event("rename", &rel(p)));
            }
        }
        prev = cur;
    }
}

// ---- timers --------------------------------------------------------------

fn cb_timer_add(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let id: u64 = js_str(scope, a.get(0)).parse().unwrap_or(0);
    let delay: f64 = js_str(scope, a.get(1)).parse().unwrap_or(0.0);
    let repeat = js_str(scope, a.get(2)) == "true";
    // A timer armed while its kind is faked counts from the test's clock, and
    // the event loop never runs it: only a tick does. Everything else counts
    // from the real clock, which is what keeps a `withTimeout` guard (armed
    // before the swap, or after it through the reference it saved) real.
    let fake = js_str(scope, a.get(3)) == "true";
    let from = if fake { j.fake_now.get() } else { j.real_now_ms() };
    let seq = j.timer_seq.get();
    j.timer_seq.set(seq + 1);
    j.timers.borrow_mut().push(crate::host::Timer {
        deadline: from + delay,
        seq,
        id,
        repeat,
        interval: delay,
        fake,
        unref: false,
    });
}

/// `timerRef(id, on)`: `timer.ref()` and `timer.unref()`.
fn cb_timer_ref(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let id: u64 = js_str(scope, a.get(0)).parse().unwrap_or(0);
    let on = js_str(scope, a.get(1)) == "true";
    if let Some(t) = j.timers.borrow_mut().iter_mut().find(|t| t.id == id) {
        t.unref = !on;
    }
}

fn cb_timer_clear(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let id: u64 = js_str(scope, a.get(0)).parse().unwrap_or(0);
    j.timers.borrow_mut().retain(|t| t.id != id);
}

// ---- fake clock ----------------------------------------------------------
//
// `vi.useFakeTimers` hands the job a clock of its own, and every reader a test
// can reach reads it: `N.now` (which the prelude's `Date` and `new Date()`
// answer with), `N.perf` (`performance.now`, `process.hrtime`), and the timers
// a test arms while its kind is faked. The event loop never fires those — the
// `fake` flag keeps them out of its pick — so a tick is the whole of their
// progress. One native call is one `advanceTimersByTime`, whatever it has to
// fire; the callbacks are the only thing it calls back into JS for.

/// The fake timer that comes first at or before `target`, if any: `(deadline,
/// seq)` order, which is vitest's — the clock first, then the order the test
/// armed them in (fake-timers.js:1658-1690, 1700-1723).
fn fake_pick(j: &crate::host::Job, target: f64) -> Option<usize> {
    let timers = j.timers.borrow();
    let mut pick: Option<usize> = None;
    for (i, t) in timers.iter().enumerate() {
        if !t.fake || t.deadline > target {
            continue;
        }
        pick = match pick {
            None => Some(i),
            Some(p) => {
                let a = &timers[p];
                if t.deadline < a.deadline || (t.deadline == a.deadline && t.seq < a.seq) {
                    Some(i)
                } else {
                    Some(p)
                }
            }
        };
    }
    pick
}

fn fake_live(j: &crate::host::Job) -> bool {
    j.fake_on.get() & crate::host::FAKE_TIMERS != 0
}

/// `__aetox.fakeStart(wall, perf, now)`: put this job on a virtual clock.
/// `now` is the instant to start from (vitest passes the `Date.now()` it is
/// replacing, so a second install does not jump); a call that names none keeps
/// the one the clock already reads.
fn cb_fake_start(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let mut bits = crate::host::FAKE_TIMERS;
    if js_str(scope, a.get(0)) == "true" {
        bits |= crate::host::FAKE_WALL;
    }
    if js_str(scope, a.get(1)) == "true" {
        bits |= crate::host::FAKE_PERF;
    }
    let now: f64 = js_str(scope, a.get(2)).parse().unwrap_or(f64::NAN);
    if !fake_live(j) {
        // `performance.now()` is the job's elapsed time, so its zero is the
        // epoch the job started at — the same instant the real clock adds the
        // elapsed time to.
        j.fake_base.set(j.clock_base.get());
        j.fake_now.set(if now.is_finite() { now } else { j.real_now_ms() });
    } else if now.is_finite() {
        j.fake_now.set(now);
    }
    j.fake_on.set(bits);
}

/// `__aetox.fakeStop()`: real time again. A fake timer can never come due once
/// the clock it counted from is gone, and leaving it in the table would keep it
/// in `__aetoxTimerCount` and in the way of a later timer reusing its id.
fn cb_fake_stop(
    _scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    j.fake_on.set(0);
    j.timers.borrow_mut().retain(|t| !t.fake);
}

/// `__aetox.fakeNow("real")`: the instant the clock stands at — the fake one
/// while it runs, the job's real clock otherwise. `"real"` asks for the real
/// one even then, which is what `vi.getRealSystemTime()` answers with.
fn cb_fake_now(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let real = js_str(scope, a.get(0)) == "real";
    let now = if !real && fake_live(j) {
        j.fake_now.get()
    } else {
        j.real_now_ms()
    };
    rv.set(v8::Number::new(scope, now).into());
}

/// `__aetox.fakeCount()`: how many fake timers are armed. `vi.getTimerCount()`.
fn cb_fake_count(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let mut count = 0u64;
    for t in j.timers.borrow().iter() {
        if t.fake {
            count += 1;
        }
    }
    rv.set(v8::Number::new(scope, count as f64).into());
}

/// `__aetox.fakeSetSystemTime(ms)`: move the wall clock and take the pending
/// timers with it, so an interval armed for 1000 ms still fires 1000 ms of fake
/// time after the call (fake-timers.js:2734-2757).
fn cb_fake_set_system_time(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    if !fake_live(j) {
        return;
    }
    let ms: f64 = js_str(scope, a.get(0)).parse().unwrap_or(f64::NAN);
    if !ms.is_finite() {
        return;
    }
    let delta = ms - j.fake_now.get();
    j.fake_now.set(ms);
    if delta != 0.0 {
        for t in j.timers.borrow_mut().iter_mut() {
            if t.fake {
                t.deadline += delta;
            }
        }
    }
}

/// `__aetox.fakeTick(target, one)`: fire the fake timers due at or before
/// `target`, in `(deadline, seq)` order, moving the clock to each one's instant
/// before calling it. Answers how many fired. With `one` set it stops after a
/// single timer — the async tick's step, so the caller can give the promise
/// callbacks a real turn between two of them.
///
/// A callback that throws ends the tick where it was: the exception is left
/// pending and the rest stay armed. vitest collects the first one and keeps
/// ticking (fake-timers.js:2433-2520); a test that needs the rest to run as
/// well is a test leaning on a detail nothing here depends on.
fn cb_fake_tick(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let target: f64 = js_str(scope, a.get(0)).parse().unwrap_or(f64::NAN);
    let one = js_str(scope, a.get(1)) == "true";
    // Infinity is how `runAllTimers` says "the next one, whatever its deadline"
    // (vitest's `clock.next()`), so it is a legal target where NaN is not.
    if target.is_nan() || !fake_live(j) {
        rv.set(v8::Number::new(scope, 0.0).into());
        return;
    }
    let global = scope.get_current_context().global(scope);
    let fire = match crate::host::get_prop(scope, global, "__aetoxTimerFire") {
        Some(v) => match v8::Local::<v8::Function>::try_from(v) {
            Ok(f) => f,
            Err(_) => return,
        },
        None => return,
    };
    let mut fired = 0u64;
    while let Some(i) = fake_pick(j, target) {
        let id = {
            let mut timers = j.timers.borrow_mut();
            let t = &mut timers[i];
            // The callback reads the clock at its own instant, so it is moved
            // before the call, not after: a `Date.now()` inside a timer that
            // fires at +1000 answers +1000.
            j.fake_now.set(t.deadline);
            let id = t.id;
            if t.repeat {
                // Rescheduled from where it was due, not from where the tick
                // has got to, which is what keeps `setInterval(f, 1000)` at
                // 1000, 2000, 3000 rather than 1000, 2001, 3002
                // (fake-timers.js:1765-1769).
                t.deadline += t.interval;
                let s = j.timer_seq.get();
                t.seq = s;
                j.timer_seq.set(s + 1);
            } else {
                timers.swap_remove(i);
            }
            id
        };
        fired += 1;
        if !fake_live(j) {
            // `vi.useRealTimers()` inside a callback: the clock is gone and so
            // is everything it was going to run.
            break;
        }
        let arg = v8::Number::new(scope, id as f64);
        if fire.call(scope, global.into(), &[arg.into()]).is_none() {
            return; // the exception is pending; it belongs to the caller
        }
        if one {
            break;
        }
        // An interval of zero is due again the moment it has run, and vitest
        // itself spins forever on one. A cap turns that into an error instead
        // of a hung run, which is the only outcome a caller can act on.
        if fired >= 1_000_000 {
            crate::host::throw_code(
                scope,
                "error",
                "advanceTimersByTime: a timer is due again at the instant it ran a million times over",
            );
            return;
        }
    }
    if !one && fake_live(j) && target.is_finite() && j.fake_now.get() < target {
        // The clock ends where the tick was asked to end, and after one timer of
        // many it stands at that timer: what a promise does before the next one
        // happens at this instant (`settle` moves it on at the end). A setSystemTime from
        // inside a callback may already have put it further on, and that one
        // stands.
        j.fake_now.set(target);
    }
    rv.set(v8::Number::new(scope, fired as f64).into());
}

/// `__aetox.fakeNext()`: move the clock to the first pending timer's instant
/// without running it, and answer how many are pending. `advanceTimersToNextTimer`
/// is this followed by a zero tick, which is what vitest does
/// (fake-timers.js:3257-3266).
fn cb_fake_next(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    if !fake_live(j) {
        rv.set(v8::Number::new(scope, 0.0).into());
        return;
    }
    let mut first = f64::INFINITY;
    let mut count = 0u64;
    for t in j.timers.borrow().iter() {
        if t.fake {
            count += 1;
            if t.deadline < first {
                first = t.deadline;
            }
        }
    }
    if first.is_finite() {
        j.fake_now.set(first);
    }
    rv.set(v8::Number::new(scope, count as f64).into());
}

/// `__aetox.fakeLast()`: the latest instant a fake timer is armed for, or NaN
/// when none is. `runOnlyPendingTimers` is `tick(last - now)` — vitest's
/// `clock.runToLast()` (fake-timers.js:2693-2700), not a zero tick.
fn cb_fake_last(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let mut last = f64::NAN;
    for t in j.timers.borrow().iter() {
        if t.fake && (last.is_nan() || t.deadline > last) {
            last = t.deadline;
        }
    }
    rv.set(v8::Number::new(scope, last).into());
}

/// `vi.resetModules()`: forget the project's own modules so the next `import()`
/// of one of them evaluates it again. The count is answered back — it is the
/// only way a caller can tell a reset that emptied a graph from one that found
/// nothing it was allowed to touch (`module::reset_project_modules`).
fn cb_modules_reset(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let dropped = crate::module::reset_project_modules();
    rv.set(v8::Number::new(scope, dropped as f64).into());
}

/// `__aetox.refused()`: the paths outside the grant this job asked for and that
/// exist, one a line. A look at one answers ENOENT, so the program cannot tell.
fn cb_refused(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let all = job().refused.borrow().join("\n");
    if let Some(s) = v8::String::new(scope, &all) {
        rv.set(s.into());
    }
}

/// `__aetox.rejected()`: a rejection that nobody has handled, or "".
fn cb_rejected(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let text = crate::module::first_reject();
    if let Some(s) = v8::String::new(scope, &text) {
        rv.set(s.into());
    }
}

/// The value V8 carries from a promise to what waits for it, and sets back before
/// that runs: the async context of `AsyncLocalStorage`.
fn cb_context_get(scope: &mut v8::PinScope, _a: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    rv.set(scope.get_continuation_preserved_embedder_data());
}
fn cb_context_set(scope: &mut v8::PinScope, a: v8::FunctionCallbackArguments, _rv: v8::ReturnValue<v8::Value>) {
    scope.set_continuation_preserved_embedder_data(a.get(0));
}

/// What V8 says a value is, one bit each, in the order of `KIND_LIST` (node-lib.js).
fn cb_value_kinds(_s: &mut v8::PinScope, a: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let v = a.get(0);
    let is = [
        v.is_async_function(),
        v.is_generator_function(),
        v.is_array_buffer(),
        v.is_shared_array_buffer(),
        v.is_arguments_object(),
        v.is_data_view(),
        v.is_external(),
        v.is_map(),
        v.is_map_iterator(),
        v.is_module_namespace_object(),
        v.is_native_error(),
        v.is_promise(),
        v.is_set(),
        v.is_set_iterator(),
        v.is_weak_map(),
        v.is_weak_set(),
        v.is_reg_exp(),
        v.is_date(),
        v.is_typed_array(),
        v.is_string_object(),
        v.is_number_object(),
        v.is_boolean_object(),
        v.is_big_int_object(),
        v.is_symbol_object(),
        v.is_proxy(),
        v.is_generator_object(),
    ];
    rv.set_int32(is.iter().enumerate().fold(0, |bits, (i, yes)| bits | (i32::from(*yes) << i)));
}

fn cb_promise_details(scope: &mut v8::PinScope, a: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let Ok(p) = v8::Local::<v8::Promise>::try_from(a.get(0)) else { return };
    let state = match p.state() {
        v8::PromiseState::Pending => 0,
        v8::PromiseState::Fulfilled => 1,
        v8::PromiseState::Rejected => 2,
    };
    let word: v8::Local<v8::Value> = v8::Integer::new(scope, state).into();
    let all = if state == 0 { vec![word] } else { vec![word, p.result(scope)] };
    rv.set(v8::Array::new_with_elements(scope, &all).into());
}

fn cb_proxy_details(scope: &mut v8::PinScope, a: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let Ok(p) = v8::Local::<v8::Proxy>::try_from(a.get(0)) else { return };
    let all = [p.get_target(scope), p.get_handler(scope)];
    rv.set(v8::Array::new_with_elements(scope, &all).into());
}

fn cb_preview_entries(scope: &mut v8::PinScope, a: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let Ok(o) = v8::Local::<v8::Object>::try_from(a.get(0)) else { return };
    if let (Some(entries), pairs) = o.preview_entries(scope) {
        let all = [entries.into(), v8::Boolean::new(scope, pairs).into()];
        rv.set(v8::Array::new_with_elements(scope, &all).into());
    }
}

fn cb_constructor_name(_s: &mut v8::PinScope, a: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    if let Ok(o) = v8::Local::<v8::Object>::try_from(a.get(0)) {
        rv.set(o.get_constructor_name().into());
    }
}

/// `ownNonIndex(object, filter)`: its own keys but for the numbered ones. Filter 0 is
/// all of them, 2 the enumerable ones.
fn cb_own_non_index(scope: &mut v8::PinScope, a: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let Ok(o) = v8::Local::<v8::Object>::try_from(a.get(0)) else { return };
    let filter = a.get(1).uint32_value(scope).unwrap_or(0);
    let mut property_filter = v8::PropertyFilter::ALL_PROPERTIES;
    if filter & 2 != 0 {
        property_filter = property_filter | v8::PropertyFilter::ONLY_ENUMERABLE;
    }
    if filter & 16 != 0 {
        property_filter = property_filter | v8::PropertyFilter::SKIP_SYMBOLS;
    }
    let args = v8::GetPropertyNamesArgs {
        mode: v8::KeyCollectionMode::OwnOnly,
        property_filter,
        index_filter: v8::IndexFilter::SkipIndices,
        key_conversion: v8::KeyConversionMode::ConvertToString,
    };
    if let Some(keys) = o.get_property_names(scope, args) {
        rv.set(keys.into());
    }
}

fn give_bytes(scope: &mut v8::PinScope, mut rv: v8::ReturnValue<v8::Value>, bytes: Vec<u8>) {
    let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
    rv.set(v8::ArrayBuffer::with_backing_store(scope, &store).into());
}

fn cb_utf8_encode(scope: &mut v8::PinScope, a: v8::FunctionCallbackArguments, rv: v8::ReturnValue<v8::Value>) {
    let Some(s) = a.get(0).to_string(scope) else { return };
    // Half a surrogate pair is U+FFFD, as the encoding has it.
    let text = s.to_rust_string_lossy(scope);
    give_bytes(scope, rv, text.into_bytes());
}

fn cb_utf8_length(scope: &mut v8::PinScope, a: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    if let Some(s) = a.get(0).to_string(scope) {
        rv.set_double(s.utf8_length(scope) as f64);
    }
}

fn cb_latin1_encode(scope: &mut v8::PinScope, a: v8::FunctionCallbackArguments, rv: v8::ReturnValue<v8::Value>) {
    let Some(s) = a.get(0).to_string(scope) else { return };
    let mut bytes = vec![0u8; s.length()];
    s.write_one_byte_v2(scope, 0, &mut bytes, v8::WriteFlags::default());
    give_bytes(scope, rv, bytes);
}

fn cb_latin1_decode(scope: &mut v8::PinScope, a: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let bytes = bytes_arg(scope, &a);
    if let Some(s) = v8::String::new_from_one_byte(scope, &bytes, v8::NewStringType::Normal) {
        rv.set(s.into());
    }
}

fn with_bytes_whole(v: v8::Local<v8::Value>) -> Vec<u8> {
    let Ok(ab) = v8::Local::<v8::ArrayBuffer>::try_from(v) else { return Vec::new() };
    let store = ab.get_backing_store();
    match store.data() {
        Some(p) => unsafe { std::slice::from_raw_parts(p.as_ptr() as *const u8, store.len()) }.to_vec(),
        None => Vec::new(),
    }
}

/// Looks at the bytes at argument `at` (buffer, offset, length) where they are.
fn with_bytes<R>(scope: &mut v8::PinScope, a: &v8::FunctionCallbackArguments, at: i32, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
    let ab = v8::Local::<v8::ArrayBuffer>::try_from(a.get(at)).ok()?;
    let from = a.get(at + 1).uint32_value(scope)? as usize;
    let len = a.get(at + 2).uint32_value(scope)? as usize;
    let store = ab.get_backing_store();
    let all: &[u8] = match store.data() {
        // Read before the callback ends, and no JavaScript runs in between.
        Some(p) => unsafe { std::slice::from_raw_parts(p.as_ptr() as *const u8, store.len()) },
        None => &[],
    };
    Some(f(all.get(from..from.checked_add(len)?)?))
}

/// `bytesFind(hay.., needle.., start, forward, step)`: where, or -1. Forward from
/// `start`, or the last one that begins no later than it.
fn cb_bytes_find(scope: &mut v8::PinScope, a: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let needle = with_bytes(scope, &a, 3, |b| b.to_vec()).unwrap_or_default();
    let start = a.get(6).uint32_value(scope).unwrap_or(0) as usize;
    let forward = a.get(7).is_true();
    let step = a.get(8).uint32_value(scope).unwrap_or(1).max(1) as usize;
    let found = with_bytes(scope, &a, 0, |hay| {
        let last = hay.len().checked_sub(needle.len())?;
        let first = *needle.first()?;
        let hit = |i: &usize| hay[*i] == first && hay[*i..*i + needle.len()] == needle[..];
        if forward {
            (start.div_ceil(step) * step..=last).step_by(step).find(hit)
        } else {
            (0..=last.min(start) / step).rev().map(|i| i * step).find(hit)
        }
    });
    rv.set_double(found.flatten().map_or(-1.0, |i| i as f64));
}

fn cb_bytes_compare(scope: &mut v8::PinScope, a: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let other = with_bytes(scope, &a, 3, |b| b.to_vec()).unwrap_or_default();
    let order = with_bytes(scope, &a, 0, |b| b.cmp(&other[..]) as i32);
    rv.set_int32(order.unwrap_or(0));
}

/// `process.env.TZ`: the zone of every Date, or the computer's own for "".
fn cb_set_time_zone(scope: &mut v8::PinScope, a: v8::FunctionCallbackArguments, _rv: v8::ReturnValue<v8::Value>) {
    use v8::TimeZoneDetection::{Redetect, Skip};
    let tz = js_str(scope, a.get(0));
    let named = !tz.is_empty() && v8::icu::set_default_time_zone(&tz);
    scope.date_time_configuration_change_notification(if named { Skip } else { Redetect });
}

/// `encodingName(label)`: what the WHATWG calls the encoding, or undefined.
fn cb_encoding_name(scope: &mut v8::PinScope, a: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let label = js_str(scope, a.get(0));
    if let Some(e) = encoding_rs::Encoding::for_label_no_replacement(label.as_bytes()) {
        if let Some(s) = v8::String::new(scope, &e.name().to_lowercase()) {
            rv.set(s.into());
        }
    }
}

/// `decodeText(name, buffer, offset, length)`.
fn cb_decode_text(scope: &mut v8::PinScope, a: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let name = js_str(scope, a.get(0));
    let Some(e) = encoding_rs::Encoding::for_label(name.as_bytes()) else { return };
    let Ok(ab) = v8::Local::<v8::ArrayBuffer>::try_from(a.get(1)) else { return };
    let (at, len) = (a.get(2).uint32_value(scope).unwrap_or(0) as usize, a.get(3).uint32_value(scope).unwrap_or(0) as usize);
    let store = ab.get_backing_store();
    let bytes = match store.data() {
        Some(p) => unsafe { std::slice::from_raw_parts(p.as_ptr() as *const u8, store.len()) },
        None => &[],
    };
    let (text, _) = e.decode_without_bom_handling(bytes.get(at..at.saturating_add(len)).unwrap_or(&[]));
    if let Some(s) = v8::String::new(scope, &text) {
        rv.set(s.into());
    }
}

// ---- fetch ---------------------------------------------------------------

fn cb_fetch(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let method = arg(scope, &a, 0);
    let url = arg(scope, &a, 1);
    let headers_json = arg(scope, &a, 2);
    let body = arg(scope, &a, 3);

    let Some((scheme, host, hostport, path)) = split_url(&url) else {
        throw_code(scope, "error", &format!("Invalid URL: {}", url));
        return;
    };
    let j = job();
    // permission first — no socket work before this
    // One decision for one connect, not two: `host` and `host:port` are the
    // same grant checked twice (`host::allow_connect`).
    if !j.allow_connect(&host, &hostport) {
        let msg = j.denied("net", &host);
        throw_code(scope, &msg, &msg);
        return;
    }
    if scheme != "http" && scheme != "https" {
        throw_code(
            scope,
            "error",
            &format!("AetoxUnsupported: fetch speaks http and https, not {}", scheme),
        );
        return;
    }
    // Resolve once, check every address, then connect to the one checked:
    // a name that resolves to a private address is how a name grant reaches
    // the host's own services, and resolving again at connect time would let
    // the answer change between the check and the socket.
    let addrs: Vec<SocketAddr> = match hostport.to_socket_addrs() {
        Ok(it) => it.collect(),
        Err(e) => {
            throw_code(scope, "error", &format!("fetch failed: {} does not resolve: {}", host, e));
            return;
        }
    };
    let named_ip = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<std::net::IpAddr>()
        .is_ok();
    let Some(addr) = addrs.iter().copied().find(|a| named_ip || !private_addr(&a.ip())) else {
        let msg = format!("denied: net {} resolves only to a private address", host);
        throw_code(scope, &msg, &msg);
        return;
    };
    let tls_name = if scheme == "https" { Some(host.as_str()) } else { None };
    match http_request(&method, &addr, tls_name, &hostport, &path, &headers_json, &body) {
        Ok(out) => {
            rv.set(v8::String::new(scope, &out).unwrap().into());
        }
        Err(e) => throw_code(scope, "error", &format!("fetch failed: {}", e)),
    }
}

/// Loopback, private, link-local and unspecified addresses. A grant names a
/// host, not whatever its resolver returns; without this, a name pointed at
/// 127.0.0.1 or a LAN address reaches services the caller never granted.
pub(crate) fn private_addr(ip: &std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified() || v4.is_broadcast()
        }
        std::net::IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

fn split_url(u: &str) -> Option<(String, String, String, String)> {
    let idx = u.find("://")?;
    let scheme = u[..idx].to_lowercase();
    let rest = &u[idx + 3..];
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let mut path = rest[end..].to_string();
    if path.is_empty() {
        path = "/".into();
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => {
            (h.to_string(), p.to_string())
        }
        _ => (
            authority.to_string(),
            if scheme == "https" { "443".into() } else { "80".into() },
        ),
    };
    let hostport = format!("{}:{}", host, port);
    Some((scheme, host, hostport, path))
}

fn http_request(
    method: &str,
    addr: &SocketAddr,
    tls_name: Option<&str>,
    hostport: &str,
    path: &str,
    headers_json: &str,
    body: &str,
) -> Result<String, String> {
    // Thirty seconds, not ten: a model endpoint answers when it answers, and a
    // fetch that gives up at ten is the one failure nobody can retry into.
    let mut stream: Box<dyn tls::Conn> = if let Some(server_name) = tls_name {
        let s = tls::connect_addr(*addr, server_name, tls::default_client())?;
        let _ = s
            .sock
            .set_read_timeout(Some(std::time::Duration::from_secs(30)));
        Box::new(s)
    } else {
        let s = TcpStream::connect_timeout(addr, std::time::Duration::from_secs(10))
            .map_err(|e| e.to_string())?;
        s.set_read_timeout(Some(std::time::Duration::from_secs(30)))
            .ok();
        Box::new(s)
    };
    let headers: serde_json::Value =
        serde_json::from_str(headers_json).unwrap_or(serde_json::Value::Null);
    let mut req = format!("{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n", method, path, hostport);
    if let serde_json::Value::Object(m) = headers {
        for (k, v) in m {
            if let Some(s) = v.as_str() {
                req.push_str(&format!("{}: {}\r\n", k, s));
            }
        }
    }
    if !body.is_empty() {
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    req.push_str("\r\n");
    if !body.is_empty() {
        req.push_str(body);
    }
    stream.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).map_err(|e| e.to_string())?;
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "malformed response".to_string())?;
    let head = String::from_utf8_lossy(&raw[..split]).to_string();
    let mut body_bytes = raw[split + 4..].to_vec();
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let mut sp = status_line.splitn(3, ' ');
    sp.next();
    let status: u32 = sp.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let status_text = sp.next().unwrap_or("").to_string();
    let mut hdrs = serde_json::Map::new();
    let mut chunked = false;
    let mut content_length: Option<usize> = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_lowercase();
            let val = v.trim().to_string();
            if key == "transfer-encoding" && val.to_lowercase().contains("chunked") {
                chunked = true;
            }
            if key == "content-length" {
                content_length = val.parse().ok();
            }
            hdrs.insert(key, serde_json::Value::String(val));
        }
    }
    if chunked {
        let mut out = Vec::new();
        let mut i = 0;
        while i < body_bytes.len() {
            let Some(eol) = body_bytes[i..].windows(2).position(|w| w == b"\r\n") else {
                break;
            };
            let size_str = String::from_utf8_lossy(&body_bytes[i..i + eol]).to_string();
            let size = usize::from_str_radix(size_str.trim(), 16).unwrap_or(0);
            i += eol + 2;
            if size == 0 {
                break;
            }
            if i + size > body_bytes.len() {
                break;
            }
            out.extend_from_slice(&body_bytes[i..i + size]);
            i += size + 2;
        }
        body_bytes = out;
    } else if let Some(cl) = content_length {
        body_bytes.truncate(cl);
    }
    let b64 = b64(&body_bytes);
    Ok(format!(
        "{{\"ok\":{},\"status\":{},\"statusText\":{},\"url\":{},\"headers\":{},\"body\":{}}}",
        (200..300).contains(&status),
        status,
        serde_json::to_string(&status_text).unwrap(),
        serde_json::to_string(path).unwrap(),
        serde_json::Value::Object(hdrs),
        serde_json::to_string(&b64).unwrap()
    ))
}

pub(crate) fn b64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let b0 = c[0] as u32;
        let b1 = *c.get(1).unwrap_or(&0) as u32;
        let b2 = *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(b0 >> 2) as usize] as char);
        out.push(T[(((b0 & 3) << 4) | (b1 >> 4)) as usize] as char);
        out.push(if c.len() > 1 {
            T[(((b1 & 15) << 2) | (b2 >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[(b2 & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

// ---- streaming fetch -----------------------------------------------------
//
// `fetch` used to read the whole body on the isolate thread and hand it back as
// one base64 string, so a 100 MB response was 100 MB of `Vec`, 100 MB of base64
// and 100 MB of JavaScript string, all at once. `fetchStart`/`fetchChunk` are
// the same request split at the body: the head arrives as one event and the
// body is pulled one chunk at a time, so what the caller has not asked for yet
// stays in the kernel's socket buffer instead of in the heap.
//
// The pull is the backpressure. `fetchChunk(id)` sets a flag (the consumer
// wants exactly one more chunk) and the reader thread, parked on a condvar,
// reads at most one chunk and pushes it. A consumer that stops reading stops
// the download; a consumer that never starts one is not read for at all.

/// How much one pull may bring back. A browser's own stream chunk is 64 KiB,
/// and a wake-up across the io queue costs a loop turn on this host (a condvar
/// timeout on Windows is a whole 15 ms tick), so 256 KiB is the size that makes
/// a 100 MB body 400 turns instead of 1600. It is a chunk, not a buffer: the
/// consumer still sees the body arrive in pieces.
const FETCH_CHUNK: usize = 256 * 1024;

/// How long the reader waits for a consumer that has stopped asking. A stream
/// whose body nobody reads is not the job's reason to keep running: Node
/// buffers such a body, this drops the request after the wait instead.
const FETCH_IDLE: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Want {
    /// The reader has asked for a chunk.
    asked: bool,
    /// Nobody has asked for a while, and the request no longer keeps the loop: a
    /// program that never reads an answer may end.
    parked: bool,
}

struct FetchState {
    want: Mutex<Want>,
    cv: Condvar,
    abort: AtomicBool,
    /// Body bytes the reader thread has already pulled, waiting for the
    /// consumer to take them. They cross the bridge as an ArrayBuffer and not
    /// as a latin1 string: a 64 KiB string per chunk is memory only a major GC
    /// gives back, and a body's worth of them is a body's worth of heap held
    /// until then (the same reason `fs.read`'s cost shows up the same way).
    queue: Mutex<std::collections::VecDeque<Vec<u8>>>,
    /// A handle kept only so `fetchCancel` can shut the socket down from the
    /// isolate thread and wake a parked read.
    sock: Mutex<Option<TcpStream>>,
}

impl FetchState {
    fn new() -> Arc<FetchState> {
        Arc::new(FetchState {
            want: Mutex::new(Want::default()),
            cv: Condvar::new(),
            abort: AtomicBool::new(false),
            queue: Mutex::new(std::collections::VecDeque::new()),
            sock: Mutex::new(None),
        })
    }

    fn pull(&self, st: &crate::host::IoState) {
        if let Ok(mut w) = self.want.lock() {
            if std::mem::take(&mut w.parked) {
                st.opened();
            }
            w.asked = true;
        }
        self.cv.notify_all();
    }

    /// One chunk of body, as the consumer takes it.
    fn take(&self) -> Vec<u8> {
        self.queue
            .lock()
            .ok()
            .and_then(|mut q| q.pop_front())
            .unwrap_or_default()
    }



    fn cancel(&self) {
        self.abort.store(true, Ordering::SeqCst);
        if let Ok(s) = self.sock.lock() {
            if let Some(sock) = s.as_ref() {
                let _ = sock.shutdown(std::net::Shutdown::Both);
            }
        }
        self.cv.notify_all();
    }

    /// Waits until a chunk is asked for. False: the request is cancelled.
    fn next_pull(&self, st: &crate::host::IoState) -> bool {
        let Ok(mut w) = self.want.lock() else { return false };
        loop {
            if self.abort.load(Ordering::SeqCst) {
                if std::mem::take(&mut w.parked) {
                    // The thread counts itself out when it ends.
                    st.opened();
                }
                return false;
            }
            if std::mem::take(&mut w.asked) {
                return true;
            }
            let (guard, late) = self.cv.wait_timeout(w, FETCH_IDLE).unwrap_or_else(|e| e.into_inner());
            w = guard;
            if late.timed_out() && !w.asked && !w.parked && !self.abort.load(Ordering::SeqCst) {
                w.parked = true;
                st.closed();
            }
        }
    }
}

type FetchStates = Mutex<HashMap<(u64, u32), Arc<FetchState>>>;

fn fetch_states() -> &'static FetchStates {
    static T: OnceLock<FetchStates> = OnceLock::new();
    T.get_or_init(|| Mutex::new(HashMap::new()))
}

/// At a job's end nobody will read what is left of its answers.
pub fn cancel_fetches(job_id: u64) {
    let mine: Vec<Arc<FetchState>> = match fetch_states().lock() {
        Ok(mut m) => m.extract_if(|k, _| k.0 == job_id).map(|(_, s)| s).collect(),
        Err(_) => return,
    };
    for s in mine {
        s.cancel();
    }
}

/// `fetchStart(method, url, headersJson, body)` — the head and the socket are
/// the thread's; the id comes back at once and the answer arrives on the io
/// queue as `head`, then `data`…, then `end` (or `error`).
fn cb_fetch_start(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let method = arg(scope, &a, 0);
    let url = arg(scope, &a, 1);
    let headers_json = arg(scope, &a, 2);
    // Its bytes as they are: a picture is no text, and Thai is not Latin.
    let body = with_bytes_whole(a.get(3));
    let j = job();
    let st = j.io.clone();
    let id = st.new_id();
    rv.set(v8::Number::new(scope, id as f64).into());
    let Some((scheme, host, hostport, path)) = split_url(&url) else {
        throw_code(scope, "error", &format!("Invalid URL: {}", url));
        return;
    };
    // One decision for one connect, not two: `host` and `host:port` are the
    // same grant checked twice (`host::allow_connect`).
    if !j.allow_connect(&host, &hostport) {
        let msg = j.denied("net", &host);
        throw_code(scope, &msg, &msg);
        return;
    }
    if scheme != "http" && scheme != "https" {
        throw_code(
            scope,
            "error",
            &format!("AetoxUnsupported: fetch speaks http and https, not {}", scheme),
        );
        return;
    }
    let addrs: Vec<SocketAddr> = match hostport.to_socket_addrs() {
        Ok(it) => it.collect(),
        Err(e) => {
            throw_code(scope, "error", &format!("fetch failed: {} does not resolve: {}", host, e));
            return;
        }
    };
    let named_ip = host.trim_start_matches('[').trim_end_matches(']').parse::<std::net::IpAddr>().is_ok();
    let Some(addr) = addrs.iter().copied().find(|a| named_ip || !private_addr(&a.ip())) else {
        let msg = format!("denied: net {} resolves only to a private address", host);
        throw_code(scope, &msg, &msg);
        return;
    };
    let tls_name = if scheme == "https" {
        Some(host.clone())
    } else {
        None
    };
    let state = FetchState::new();
    let job_id = j.id;
    if let Ok(mut m) = fetch_states().lock() {
        m.insert((job_id, id), state.clone());
    }
    st.opened();
    std::thread::spawn(move || {
        fetch_stream_body(st.clone(), id, state.clone(), &method, addr, tls_name, &hostport, &path, &headers_json, &body);
        st.closed();
        // The state outlives this thread on purpose: the last chunks are in its
        // queue with a wake-up each, and the loop may still have those to drain.
        // Removing it here dropped exactly the tail of every response that
        // finished while the consumer was mid-read. `fetchCancel` is what
        // releases it — the JavaScript side calls it once the stream is closed.
    });
}

/// `fetchTake(id)` — the chunk the last `data` event announced, as an
/// ArrayBuffer. Empty when there is nothing waiting (a duplicate wake-up).
fn cb_fetch_take(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = arg(scope, &a, 0).parse::<u32>().unwrap_or(0);
    let job_id = job().id;
    let state = fetch_states()
        .lock()
        .ok()
        .and_then(|m| m.get(&(job_id, id)).cloned());
    let bytes = state.map(|s| s.take()).unwrap_or_default();
    set_ab(scope, &mut rv, bytes);
}

/// `fetchChunk(id)` — ask for one more chunk. Returns false when the request is
/// already gone, which the caller reads as "the stream is over".
fn cb_fetch_chunk(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = arg(scope, &a, 0).parse::<u32>().unwrap_or(0);
    let job_id = job().id;
    let state = fetch_states()
        .lock()
        .ok()
        .and_then(|m| m.get(&(job_id, id)).cloned());
    match state {
        Some(s) => {
            s.pull(&job().io);
            rv.set(v8::Boolean::new(scope, true).into());
        }
        None => rv.set(v8::Boolean::new(scope, false).into()),
    }
}

/// `fetchCancel(id)` — the consumer is done with the body. The socket goes and
/// a parked read is woken so its thread can finish, and the state goes with it:
/// this is the last thing a response's JavaScript side does, so a terminal
/// event drained afterwards has nothing left to lose.
fn cb_fetch_cancel(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = arg(scope, &a, 0).parse::<u32>().unwrap_or(0);
    let job_id = job().id;
    let state = fetch_states()
        .lock()
        .ok()
        .and_then(|m| m.get(&(job_id, id)).cloned());
    if let Some(s) = state {
        s.cancel();
    }
    if let Ok(mut m) = fetch_states().lock() {
        m.remove(&(job_id, id));
    }
}

/// The whole request, on its own thread: connect, write, read the head, then
/// one chunk per pull. Every departure pushes exactly one terminal event, so
/// the JavaScript stream is closed on every path.
#[allow(clippy::too_many_arguments)]
fn fetch_stream_body(
    st: Arc<crate::host::IoState>,
    id: u32,
    state: Arc<FetchState>,
    method: &str,
    addr: SocketAddr,
    tls_name: Option<String>,
    hostport: &str,
    path: &str,
    headers_json: &str,
    body: &[u8],
) {
    let mut stream: Box<dyn tls::Conn> = match &tls_name {
        Some(server_name) => match tls::connect_addr(addr, server_name, tls::default_client()) {
            Ok(s) => {
                let _ = s.sock.set_read_timeout(None);
                if let Ok(c) = s.sock.try_clone() {
                    if let Ok(mut g) = state.sock.lock() {
                        *g = Some(c);
                    }
                }
                Box::new(s)
            }
            Err(e) => {
                st.push(id, "error", format!("fetch failed: {}", e).into_bytes());
                return;
            }
        },
        None => match TcpStream::connect_timeout(&addr, Duration::from_secs(10)) {
            Ok(s) => {
                let _ = s.set_nodelay(true);
                let _ = s.set_read_timeout(None);
                if let Ok(c) = s.try_clone() {
                    if let Ok(mut g) = state.sock.lock() {
                        *g = Some(c);
                    }
                }
                Box::new(s)
            }
            Err(e) => {
                st.push(id, "error", format!("fetch failed: {}", e).into_bytes());
                return;
            }
        },
    };

    let mut req = format!("{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n", method, path, hostport);
    if let Ok(serde_json::Value::Object(m)) = serde_json::from_str::<serde_json::Value>(headers_json) {
        for (k, v) in m {
            if let Some(s) = v.as_str() {
                req.push_str(&format!("{}: {}\r\n", k, s));
            }
        }
    }
    if !body.is_empty() || matches!(method, "POST" | "PUT" | "PATCH") {
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    req.push_str("\r\n");
    let mut req = req.into_bytes();
    req.extend_from_slice(body);
    if let Err(e) = stream.write_all(&req) {
        st.push(id, "error", format!("fetch failed: {}", e).into_bytes());
        return;
    }

    // The head, then whatever body bytes came with it.
    let mut head: Vec<u8> = Vec::new();
    let mut rest: Vec<u8> = Vec::new();
    let mut buf = vec![0u8; FETCH_CHUNK];
    loop {
        if let Some(p) = head.windows(4).position(|w| w == b"\r\n\r\n") {
            rest.extend_from_slice(&head[p + 4..]);
            head.truncate(p);
            break;
        }
        if head.len() > 256 * 1024 {
            st.push(id, "error", b"fetch failed: response head was too long".to_vec());
            return;
        }
        match stream.read(&mut buf) {
            Ok(0) => {
                st.push(id, "error", b"fetch failed: connection closed before a response".to_vec());
                return;
            }
            Ok(n) => head.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                st.push(id, "error", format!("fetch failed: {}", e).into_bytes());
                return;
            }
        }
    }

    let text = String::from_utf8_lossy(&head).to_string();
    let mut lines = text.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let mut sp = status_line.splitn(3, ' ');
    sp.next();
    let status: u32 = sp.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let status_text = sp.next().unwrap_or("").to_string();
    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut chunked = false;
    let mut content_length: Option<usize> = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "transfer-encoding" && val.to_ascii_lowercase().contains("chunked") {
                chunked = true;
            }
            if key == "content-length" {
                content_length = val.parse().ok();
            }
            pairs.push((key, val));
        }
    }
    let head_json = serde_json::json!({
        "status": status,
        "statusText": status_text,
        "headers": pairs
            .iter()
            .map(|(k, v)| serde_json::Value::Array(vec![
                serde_json::Value::String(k.clone()),
                serde_json::Value::String(v.clone()),
            ]))
            .collect::<Vec<_>>(),
    })
    .to_string();
    st.push(id, "head", head_json.into_bytes());

    // The body: one pull, one chunk, until the framing says it is over.
    // Length-framed responses start from what came with the head, not from the
    // header's promise alone: those bytes are body already and count.
    let mut left = content_length.map(|n: usize| n.saturating_sub(rest.len()));
    let mut pending = rest;
    let mut chunks = ChunkedDecoder::new(chunked);
    let mut partly = false;
    if chunked {
        left = None;
    }
    // One body chunk, queued for `fetchTake` and announced with an empty
    // `data` event. The bytes never become a JavaScript string.
    let send_data = |bytes: Vec<u8>| {
        if let Ok(mut q) = state.queue.lock() {
            q.push_back(bytes);
        }
        st.push(id, "data", Vec::new());
    };
    loop {
        // Anything already in hand goes out before the socket is touched again.
        if !pending.is_empty() {
            match chunks.filter(&mut pending) {
                Ok(Some(piece)) if !piece.is_empty() => {
                    send_data(piece);
                    continue;
                }
                // Part of a chunk: what completes it is still in the socket, and the
                // one who asked still waits.
                Ok(Some(_)) => partly = !pending.is_empty(),
                Ok(None) => {
                    // The chunked body ended.
                    st.push(id, "end", Vec::new());
                    return;
                }
                Err(_) => {
                    st.push(id, "error", b"fetch failed: malformed chunked body".to_vec());
                    return;
                }
            }
        }
        if let Some(n) = left {
            if n == 0 {
                st.push(id, "end", Vec::new());
                return;
            }
        }
        // Waits as long as it takes: a slow reader is no reason to call a body whole
        // that is not.
        if !partly && !state.next_pull(&st) {
            return;
        }
        partly = false;
        let cap = match left {
            Some(n) => n.min(FETCH_CHUNK),
            None => FETCH_CHUNK,
        };
        match stream.read(&mut buf[..cap.max(1)]) {
            Ok(0) => {
                if !pending.is_empty() {
                    if let Ok(Some(piece)) = chunks.filter(&mut pending) {
                        if !piece.is_empty() {
                            send_data(piece);
                        }
                    }
                }
                // EOF before the framing said the body was over is a failed
                // response, not a short one: the caller would otherwise take a
                // truncated body for a whole one.
                match left {
                    Some(n) if n > 0 => {
                        st.push(id, "error", b"fetch failed: response body was truncated".to_vec())
                    }
                    _ => {
                        if chunks.eof_ok() {
                            st.push(id, "end", Vec::new());
                        } else {
                            st.push(id, "error", b"fetch failed: truncated chunked body".to_vec());
                        }
                    }
                }
                return;
            }
            Ok(n) => {
                if let Some(l) = left.as_mut() {
                    *l = l.saturating_sub(n);
                }
                pending.extend_from_slice(&buf[..n]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                st.push(id, "error", format!("fetch failed: {}", e).into_bytes());
                return;
            }
        }
    }
}

/// The `Transfer-Encoding: chunked` framing, one decoder per response. Pulls as
/// much decoded body out of `pending` as the framing has completed and leaves
/// the rest for the next read.
struct ChunkedDecoder {
    on: bool,
    /// The declared size of the chunk being read, or `None` between chunks.
    size: Option<usize>,
    done: bool,
}

impl ChunkedDecoder {
    fn new(on: bool) -> ChunkedDecoder {
        ChunkedDecoder {
            on,
            size: None,
            done: false,
        }
    }

    /// Whether the body ended where the framing said it would.
    fn eof_ok(&self) -> bool {
        !self.on || self.done
    }

    /// Decode what `pending` already holds. `Ok(None)` is the terminating
    /// chunk; `Ok(Some(bytes))` is one piece of body; `Err` is bad framing.
    fn filter(&mut self, pending: &mut Vec<u8>) -> Result<Option<Vec<u8>>, ()> {
        if !self.on {
            let out = std::mem::take(pending);
            return Ok(Some(out));
        }
        loop {
            match self.size {
                None => {
                    let Some(eol) = pending.windows(2).position(|w| w == b"\r\n") else {
                        return Ok(Some(Vec::new()));
                    };
                    let line = String::from_utf8_lossy(&pending[..eol]).to_string();
                    let hex = line.split(';').next().unwrap_or("").trim().to_string();
                    let size = usize::from_str_radix(&hex, 16).map_err(|_| ())?;
                    pending.drain(..eol + 2);
                    if size == 0 {
                        self.done = true;
                        // The trailer section, terminated by an empty line.
                        if let Some(p) = pending.windows(4).position(|w| w == b"\r\n\r\n") {
                            pending.drain(..p + 4);
                        } else if pending.starts_with(b"\r\n") {
                            pending.drain(..2);
                        }
                        return Ok(None);
                    }
                    self.size = Some(size);
                }
                Some(n) => {
                    if pending.len() < n + 2 {
                        return Ok(Some(Vec::new()));
                    }
                    let out = pending[..n].to_vec();
                    pending.drain(..n + 2);
                    self.size = None;
                    if !out.is_empty() {
                        return Ok(Some(out));
                    }
                }
            }
        }
    }
}

// ---- sockets -------------------------------------------------------------
//
// Every function here only touches the socket thread's queue or one channel;
// none of them waits for IO, so the isolate thread never blocks on a peer.
// Errors are events, not exceptions: Node's contract is that a failed connect
// is an 'error' event on the socket, and the JS layer above re-emits it.

fn net_addr(scope: &v8::PinScope, a: &v8::FunctionCallbackArguments) -> (String, u16) {
    let host = arg(scope, a, 0);
    let port = js_str(scope, a.get(1)).parse::<u16>().unwrap_or(0);
    (host, port)
}

/// Socket counters for `AETOX_TIMING`. One relaxed atomic add per syscall on
/// the socket threads, whether or not the variable is set: that is the price of
/// the measurement, and it is the only price. `SOCK_WRITE_CALLS` is bumped once
/// per `write_all` and `SOCK_READ_CALLS` once per `read`, so each is the syscall
/// count and not the number of JS chunks that fed it.
pub(crate) static SOCK_WRITE_CALLS: AtomicU64 = AtomicU64::new(0);
pub(crate) static SOCK_WRITE_BYTES: AtomicU64 = AtomicU64::new(0);
pub(crate) static SOCK_READ_CALLS: AtomicU64 = AtomicU64::new(0);

/// The one line `main` prints at exit under `AETOX_TIMING`:
/// `timing sockets <writes> write calls, <bytes> write bytes, <reads> read calls`.
/// Built only when called, so nothing is formatted for a run that is not timing.
pub fn socket_report() -> String {
    format!(
        "timing sockets {} write calls, {} write bytes, {} read calls",
        SOCK_WRITE_CALLS.load(Ordering::Relaxed),
        SOCK_WRITE_BYTES.load(Ordering::Relaxed),
        SOCK_READ_CALLS.load(Ordering::Relaxed),
    )
}


/// `netConnect(host, port)` — returns the id at once; open/error arrive later.
fn cb_net_connect(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let st = j.net.clone();
    let (host, port) = net_addr(scope, &a);
    let id = st.new_id();
    rv.set(v8::Number::new(scope, id as f64).into());
    let hostport = format!("{}:{}", host, port);
    if !j.allow_host(&host) {
        // The same sentence `fetch` produces for the same refusal.
        let msg = j.denied("net", &hostport);
        st.push(id, "error", msg.into_bytes());
        st.push(id, "close", Vec::new());
        return;
    }
    let entry = SockEntry::new();
    let (tx, rx) = mpsc::channel::<SockCmd>();
    entry.set_tx(tx);
    st.register(id, entry.clone());
    st.opened();
    let st2 = st.clone();
    std::thread::spawn(move || {
        let mut rx = Some(rx);
        let stream = match TcpStream::connect((host.as_str(), port)) {
            Ok(s) => s,
            Err(e) => {
                st2.push(
                    id,
                    "error",
                    format!("connect {} {}: {}", e.kind(), hostport, e).into_bytes(),
                );
                st2.push(id, "close", Vec::new());
                st2.forget(id);
                st2.closed();
                return;
            }
        };
        let peer = stream
            .peer_addr()
            .map(|p| p.to_string())
            .unwrap_or_else(|_| hostport.clone());
        // A destroy that landed while the connect was in flight: honour it.
        if entry.stop.load(Ordering::SeqCst) {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
        let rx = rx.take().expect("receiver taken once");
        let events = vec![(id, "open", peer.into_bytes())];
        match crate::netpoll::register(&st2, id, &entry, stream, rx, events) {
            Ok(_) => {}
            Err(e) => {
                st2.push(id, "error", format!("connect {} failed: {}", hostport, e).into_bytes());
                st2.push(id, "close", Vec::new());
                st2.forget(id);
                st2.closed();
            }
        }
    });
}

// ---- TLS sockets ---------------------------------------------------------
//
// Same queue, same event names, same thread-per-socket rule as the plain
// sockets above: the only difference is that the bytes travel through rustls,
// and that 'open' is pushed after the handshake instead of after the TCP
// connect. The JS side turns that one event into 'secureConnect'.

/// What `tls.connect` passes down: a CA bundle override and the switch that
/// turns verification off. Both are Node options and neither leaves this file.
#[derive(serde::Deserialize)]
struct TlsOpts {
    #[serde(default)]
    ca: String,
    #[serde(rename = "rejectUnauthorized", default = "yes")]
    reject_unauthorized: bool,
}

impl Default for TlsOpts {
    fn default() -> Self {
        TlsOpts {
            ca: String::new(),
            reject_unauthorized: true,
        }
    }
}

fn yes() -> bool {
    true
}

/// One thread owns the rustls state: it drains the write queue without
/// blocking, reads with a 20 ms timeout, and pushes decrypted bytes onto the
/// same queue the plain sockets use. The read timeout is what lets a write in
/// from the JS side while the peer is silent — the cost is a wake-up every
/// 20 ms per open TLS socket, which is why the plain path keeps its two threads.
fn tls_pump<S: tls::TlsIo>(
    st: Arc<NetState>,
    id: u32,
    entry: Arc<SockEntry>,
    mut s: S,
    rx: mpsc::Receiver<SockCmd>,
) {
    s.set_read_timeout(std::time::Duration::from_millis(20));
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        if entry.stop.load(Ordering::SeqCst) {
            break;
        }
        let mut closed = false;
        loop {
            match rx.try_recv() {
                Ok(SockCmd::Data(d)) => {
                    if s.write_all(&d).and_then(|_| s.flush()).is_err() {
                        closed = true;
                        break;
                    }
                }
                Ok(SockCmd::End) => {
                    s.send_close_notify();
                    let _ = s.flush();
                }
                Ok(SockCmd::Close) => {
                    closed = true;
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                // The JS side forgot this id (job end): keep reading so the
                // peer still sees a clean close, and stop waiting on commands.
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        }
        if closed {
            break;
        }
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                st.push(id, "data", buf[..n].to_vec());
                continue;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut => {}
            Err(e) => {
                st.push(id, "error", format!("read {}: {}", e.kind(), e).into_bytes());
                break;
            }
        }
        match rx.recv_timeout(std::time::Duration::from_millis(20)) {
            Ok(SockCmd::Data(d)) => {
                if s.write_all(&d).and_then(|_| s.flush()).is_err() {
                    break;
                }
            }
            Ok(SockCmd::End) => {
                s.send_close_notify();
                let _ = s.flush();
            }
            Ok(SockCmd::Close) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {}
        }
    }
    st.push(id, "end", Vec::new());
    st.push(id, "close", Vec::new());
    st.forget(id);
    st.closed();
}

/// `netConnectTls(host, port, servername, optsJson)` — the same contract as
/// `netConnect`, with 'open' meaning the handshake finished and the chain was
/// accepted.
fn cb_net_connect_tls(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let st = j.net.clone();
    let (host, mut port) = net_addr(scope, &a);
    if port == 0 {
        port = 443;
    }
    let mut server_name = js_str(scope, a.get(2));
    if server_name.is_empty() {
        server_name = host.clone();
    }
    let opts: TlsOpts = serde_json::from_str(&js_str(scope, a.get(3))).unwrap_or_default();
    let id = st.new_id();
    rv.set(v8::Number::new(scope, id as f64).into());
    let hostport = format!("{}:{}", host, port);
    if !j.allow_host(&host) {
        let msg = j.denied("net", &hostport);
        st.push(id, "error", msg.into_bytes());
        st.push(id, "close", Vec::new());
        return;
    }
    let cfg = if opts.ca.is_empty() && opts.reject_unauthorized {
        Ok(tls::default_client())
    } else {
        tls::build_client(&opts.ca, opts.reject_unauthorized)
    };
    let cfg = match cfg {
        Ok(c) => c,
        Err(e) => {
            st.push(id, "error", e.into_bytes());
            st.push(id, "close", Vec::new());
            return;
        }
    };
    let entry = SockEntry::new();
    let (tx, rx) = mpsc::channel::<SockCmd>();
    entry.set_tx(tx);
    st.register(id, entry.clone());
    st.opened();
    let st2 = st.clone();
    std::thread::spawn(move || match tls::connect(&host, port, &server_name, cfg) {
        Ok(c) => {
            if entry.stop.load(Ordering::SeqCst) {
                let _ = c.stream.sock.shutdown(std::net::Shutdown::Both);
            }
            st2.push(id, "open", c.peer.into_bytes());
            tls_pump(st2, id, entry, c.stream, rx);
        }
        Err(e) => {
            st2.push(id, "error", e.into_bytes());
            st2.push(id, "close", Vec::new());
            st2.forget(id);
            st2.closed();
        }
    });
}

/// `netListenTls(host, port, certPem, keyPem)` — a listener whose accepted
/// sockets finished their handshake before 'connection' is pushed, so the JS
/// side wraps a socket that already speaks TLS.
fn cb_net_listen_tls(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let st = j.net.clone();
    let (host, port) = net_addr(scope, &a);
    let cert = js_str(scope, a.get(2));
    let key = js_str(scope, a.get(3));
    let id = st.new_id();
    rv.set(v8::Number::new(scope, id as f64).into());
    let hostport = format!("{}:{}", host, port);
    if !j.allow_host(&host) {
        let msg = j.denied("net", &hostport);
        st.push(id, "error", msg.into_bytes());
        st.push(id, "close", Vec::new());
        return;
    }
    let cfg = match tls::build_server(&cert, &key) {
        Ok(c) => c,
        Err(e) => {
            st.push(id, "error", e.into_bytes());
            st.push(id, "close", Vec::new());
            return;
        }
    };
    let listener = match std::net::TcpListener::bind((host.as_str(), port)) {
        Ok(l) => l,
        Err(e) => {
            st.push(
                id,
                "error",
                format!("listen {} {}: {}", e.kind(), hostport, e).into_bytes(),
            );
            st.push(id, "close", Vec::new());
            return;
        }
    };
    let actual = listener.local_addr().map(|x| x.port()).unwrap_or(port);
    let _ = listener.set_nonblocking(true);
    let entry = SockEntry::new();
    st.register(id, entry.clone());
    st.opened();
    let st2 = st.clone();
    std::thread::spawn(move || {
        st2.push(id, "listen", actual.to_string().into_bytes());
        loop {
            if entry.stop.load(Ordering::SeqCst) {
                break;
            }
            match listener.accept() {
                Ok((sock, peer)) => {
                    let _ = sock.set_nonblocking(false);
                    let peer_s = peer.to_string();
                    let sid = st2.new_id();
                    let se = SockEntry::new();
                    let (stx, srx) = mpsc::channel::<SockCmd>();
                    se.set_tx(stx);
                    st2.register(sid, se.clone());
                    st2.opened();
                    // The handshake runs on its own thread: a client that
                    // stalls mid-handshake must not stop the listener.
                    let cfg2 = cfg.clone();
                    let st3 = st2.clone();
                    std::thread::spawn(move || match tls::accept(sock, cfg2) {
                        Ok(s) => {
                            st3.push(
                                id,
                                "connection",
                                format!("{}|{}", sid, peer_s).into_bytes(),
                            );
                            st3.push(sid, "open", peer_s.into_bytes());
                            tls_pump(st3, sid, se, s, srx);
                        }
                        Err(e) => {
                            // Node calls this 'tlsClientError': the server
                            // keeps accepting, and the message names the reason.
                            st3.push(id, "tls-error", e.into_bytes());
                            st3.push(sid, "close", Vec::new());
                            st3.forget(sid);
                            st3.closed();
                        }
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => st2.wait(2),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => {
                    st2.push(id, "error", format!("accept {}: {}", e.kind(), e).into_bytes());
                    break;
                }
            }
        }
        st2.push(id, "close", Vec::new());
        st2.forget(id);
        st2.closed();
    });
}

/// The bytes of a `netWrite` payload: a JS string is UTF-8 encoded once, an
/// ArrayBufferView copies `byteOffset..byteOffset+byteLength` from its backing
/// store, an ArrayBuffer copies its bytes, and anything else keeps the old
/// raw_bytes latin1 convention.
fn net_write_bytes(scope: &mut v8::PinScope, v: v8::Local<v8::Value>) -> Vec<u8> {
    if v.is_string() {
        let Ok(s) = v8::Local::<v8::String>::try_from(v) else {
            return Vec::new();
        };
        let len = s.utf8_length(scope);
        let mut out = vec![0u8; len];
        if len > 0 {
            let written = s.write_utf8_v2(
                scope,
                &mut out,
                v8::WriteFlags::kReplaceInvalidUtf8,
                None,
            );
            out.truncate(written);
        }
        return out;
    }
    if v.is_array_buffer_view() {
        let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(v) else {
            return Vec::new();
        };
        let len = view.byte_length();
        if len == 0 {
            return Vec::new();
        }
        if let Some(store) = view.get_backing_store() {
            let total = store.len();
            let off = view.byte_offset();
            let end = off.saturating_add(len).min(total);
            if off < end {
                if let Some(data) = store.data() {
                    let all = unsafe {
                        std::slice::from_raw_parts(data.as_ptr() as *const u8, total)
                    };
                    return all[off..end].to_vec();
                }
            }
        }
        let mut out = vec![0u8; len];
        let n = view.copy_contents(&mut out);
        out.truncate(n);
        return out;
    }
    if v.is_array_buffer() {
        let Ok(ab) = v8::Local::<v8::ArrayBuffer>::try_from(v) else {
            return Vec::new();
        };
        let len = ab.byte_length();
        if len == 0 {
            return Vec::new();
        }
        let store = ab.get_backing_store();
        let n = len.min(store.len());
        if let Some(data) = store.data() {
            let all = unsafe { std::slice::from_raw_parts(data.as_ptr() as *const u8, n) };
            return all.to_vec();
        }
        return Vec::new();
    }
    raw_bytes(scope, v)
}

/// `netWrite(id, data)` — data is a JS string (UTF-8), an ArrayBufferView
/// (Buffer/Uint8Array/DataView, respecting byteOffset/byteLength) or an
/// ArrayBuffer; bytes are queued for the socket's writer thread. Returns the
/// byte count so JS can update `bytesWritten` without re-encoding.
fn cb_net_write(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = js_str(scope, a.get(0)).parse::<u32>().unwrap_or(0);
    let data = net_write_bytes(scope, a.get(1));
    let n = data.len();
    if let Some(e) = job().net.get(id) {
        e.send(SockCmd::Data(data));
    }
    rv.set(v8::Number::new(scope, n as f64).into());
}

fn cb_net_end(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = js_str(scope, a.get(0)).parse::<u32>().unwrap_or(0);
    if let Some(e) = job().net.get(id) {
        e.send(SockCmd::End);
    }
}

fn cb_net_destroy(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = js_str(scope, a.get(0)).parse::<u32>().unwrap_or(0);
    if let Some(e) = job().net.get(id) {
        e.stop.store(true, Ordering::SeqCst);
        // Close, not just shutdown: the writer thread drops its handle and the
        // reader wakes on EOF, so 'close' still comes through the queue.
        e.send(SockCmd::Close);
    }
}

/// `netClose(id)` — stops an accepting listener. Idempotent.
fn cb_net_close(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = js_str(scope, a.get(0)).parse::<u32>().unwrap_or(0);
    let st = job().net.clone();
    if let Some(e) = st.get(id) {
        e.stop.store(true, Ordering::SeqCst);
        st.cv.notify_all();
    }
}

/// `netListen(host, port)` — bind and accept. The 'listen' event carries the
/// port the OS actually assigned, which is the whole point of asking for 0.
fn cb_net_listen(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let st = j.net.clone();
    let (host, port) = net_addr(scope, &a);
    let id = st.new_id();
    rv.set(v8::Number::new(scope, id as f64).into());
    let hostport = format!("{}:{}", host, port);
    if !j.allow_host(&host) {
        let msg = j.denied("net", &hostport);
        st.push(id, "error", msg.into_bytes());
        st.push(id, "close", Vec::new());
        return;
    }
    // A non-blocking listener plus a 2 ms wait is what lets `netClose` stop an
    // accept loop without a dummy connection: there is no portable way to
    // interrupt a blocking accept from another thread in std.
    let (listener, actual) = if j.shared_ports.get() {
        // `cluster`: every worker binds the same port, and the process keeps
        // one listening socket for it. The OS hands each connection to
        // whichever worker is accepting, which is what sharing a port means —
        // and it is why the second bind does not have to fail.
        let Some(l) = shared_listener(&host, port) else {
            st.push(
                id,
                "error",
                format!(
                    "listen EADDRINUSE {}: the shared listener could not be bound",
                    hostport
                )
                .into_bytes(),
            );
            st.push(id, "close", Vec::new());
            return;
        };
        let actual = l.local_addr().map(|x| x.port()).unwrap_or(port);
        (l, actual)
    } else {
        let l = match std::net::TcpListener::bind((host.as_str(), port)) {
            Ok(l) => l,
            Err(e) => {
                st.push(
                    id,
                    "error",
                    format!("listen {} {}: {}", e.kind(), hostport, e).into_bytes(),
                );
                st.push(id, "close", Vec::new());
                return;
            }
        };
        let actual = l.local_addr().map(|x| x.port()).unwrap_or(port);
        let _ = l.set_nonblocking(true);
        (Arc::new(l), actual)
    };
    let entry = SockEntry::new();
    st.register(id, entry.clone());
    st.opened();
    // A shared port is one socket with one accept queue, so without a pause
    // the worker that just woke takes every connection waiting in it.
    let shared = j.shared_ports.get();
    let st2 = st.clone();
    std::thread::spawn(move || {
        st2.push(id, "listen", actual.to_string().into_bytes());
        loop {
            if entry.stop.load(Ordering::SeqCst) {
                break;
            }
            match listener.accept() {
                Ok((sock, peer)) => {
                    if shared {
                        st2.wait(1);
                    }
                    let peer_s = peer.to_string();
                    let sid = st2.new_id();
                    let se = SockEntry::new();
                    let (stx, srx) = mpsc::channel::<SockCmd>();
                    se.set_tx(stx);
                    st2.register(sid, se.clone());
                    st2.opened();
                    // 'connection' first: the JS side registers the new
                    // socket object when it sees this, and only then can the
                    // 'open' that follows find it. The peer travels with it so
                    // `remoteAddress` is already right when the connection
                    // handler runs, as it is in Node. The reactor queues both
                    // in registration order, before any data the socket
                    // already holds can be read.
                    let events = vec![
                        (id, "connection", format!("{}|{}", sid, peer_s).into_bytes()),
                        (sid, "open", peer_s.into_bytes()),
                    ];
                    match crate::netpoll::register(&st2, sid, &se, sock, srx, events) {
                        Ok(_) => {}
                        Err(e) => {
                            st2.push(sid, "error", e.into_bytes());
                            st2.push(sid, "close", Vec::new());
                            st2.forget(sid);
                            st2.closed();
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => st2.wait(2),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => {
                    st2.push(id, "error", format!("accept {}: {}", e.kind(), e).into_bytes());
                    break;
                }
            }
        }
        st2.push(id, "close", Vec::new());
        st2.forget(id);
        st2.closed();
    });
}

/// The one listening socket a port has in this process, for `cluster`: a
/// worker's `listen()` joins it instead of binding a second time.
fn shared_listener(host: &str, port: u16) -> Option<Arc<std::net::TcpListener>> {
    static SHARED: OnceLock<Mutex<HashMap<String, Arc<std::net::TcpListener>>>> = OnceLock::new();
    let m = SHARED.get_or_init(|| Mutex::new(HashMap::new()));
    let key = format!("{}:{}", host, port);
    let mut g = m.lock().ok()?;
    if let Some(l) = g.get(&key) {
        return Some(l.clone());
    }
    let l = std::net::TcpListener::bind((host, port)).ok()?;
    let _ = l.set_nonblocking(true);
    let arc = Arc::new(l);
    g.insert(key, arc.clone());
    Some(arc)
}

/// `netLookup(host)` — a blocking resolver on its own thread, answering on the
/// same queue as the sockets. Counted as live so the loop waits for it.
fn cb_net_lookup(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let st = job().net.clone();
    let host = arg(scope, &a, 0);
    let id = st.new_id();
    rv.set(v8::Number::new(scope, id as f64).into());
    st.opened();
    std::thread::spawn(move || {
        let out = lookup_text(&host);
        st.push(id, "lookup", out.into_bytes());
        st.closed();
    });
}

/// `netLookupSync(host)` — the same answer, without the thread. `dns.lookupSync`
/// is a real Node API and the "localhost" case must not round-trip a thread.
fn cb_net_lookup_sync(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let host = arg(scope, &a, 0);
    let out = lookup_text(&host);
    rv.set(v8::String::new(scope, &out).unwrap().into());
}

// ---- http2 ---------------------------------------------------------------
//
// One driver thread per connection (`http2.rs` holds the frame layer). The
// listener is the TLS listener above plus one decision: the protocol the
// handshake agreed on picks the h2 driver, or — under `allowHTTP1` — the
// HTTP/1.1 parser the server already has, on the same socket queue. Nothing
// here touches protocol state: commands are queued and events are pushed.

#[derive(serde::Deserialize, Default)]
struct H2ListenOpts {
    #[serde(default)]
    cert: String,
    #[serde(default)]
    key: String,
    #[serde(rename = "allowHTTP1", default)]
    allow_http1: bool,
    #[serde(default)]
    secure: bool,
}

/// `h2Listen(host, port, optsJson)` — binds and accepts. A secure listener
/// handshakes each connection on its own thread and then follows the ALPN
/// answer; a cleartext one is h2 from the first byte (`h2c` prior knowledge,
/// which is what `http2.createServer()` is).
fn cb_h2_listen(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let st = j.net.clone();
    let (host, port) = net_addr(scope, &a);
    let opts: H2ListenOpts = serde_json::from_str(&js_str(scope, a.get(2))).unwrap_or_default();
    let id = st.new_id();
    rv.set(v8::Number::new(scope, id as f64).into());
    let hostport = format!("{}:{}", host, port);
    if !j.allow_host(&host) {
        let msg = j.denied("net", &hostport);
        st.push(id, "error", msg.into_bytes());
        st.push(id, "close", Vec::new());
        return;
    }
    let cfg = if opts.secure {
        match crate::http2::server_config(&opts.cert, &opts.key, opts.allow_http1) {
            Ok(c) => Some(c),
            Err(e) => {
                st.push(id, "error", e.into_bytes());
                st.push(id, "close", Vec::new());
                return;
            }
        }
    } else {
        None
    };
    let listener = match std::net::TcpListener::bind((host.as_str(), port)) {
        Ok(l) => l,
        Err(e) => {
            st.push(
                id,
                "error",
                format!("listen {} {}: {}", e.kind(), hostport, e).into_bytes(),
            );
            st.push(id, "close", Vec::new());
            return;
        }
    };
    let actual = listener.local_addr().map(|x| x.port()).unwrap_or(port);
    let _ = listener.set_nonblocking(true);
    let entry = SockEntry::new();
    entry.set_label(&format!(
        "http2 listener {}:{}",
        host,
        actual
    ));
    st.register(id, entry.clone());
    st.opened();
    let allow_http1 = opts.allow_http1;
    let st2 = st.clone();
    std::thread::spawn(move || {
        st2.push(id, "listen", actual.to_string().into_bytes());
        loop {
            if entry.stop.load(Ordering::SeqCst) {
                break;
            }
            match listener.accept() {
                Ok((sock, peer)) => {
                    let _ = sock.set_nonblocking(false);
                    let peer_s = peer.to_string();
                    let cfg2 = cfg.clone();
                    let secure = cfg2.is_some();
                    let st3 = st2.clone();
                    std::thread::spawn(move || {
                        let stream: Box<dyn tls::TlsIo> = match cfg2 {
                            Some(c) => match tls::accept(sock, c) {
                                Ok(s) => Box::new(s),
                                Err(e) => {
                                    // Node's name for a client that failed the
                                    // handshake: the listener keeps accepting.
                                    st3.push(id, "tls-error", e.into_bytes());
                                    return;
                                }
                            },
                            None => Box::new(sock),
                        };
                        let alpn = stream.alpn();
                        // A client that asked for HTTP/1.1 and is allowed it is
                        // handed to the parser that already exists, on the same
                        // queue: 'connection' carries the socket id, exactly as
                        // the TLS listener above reports it.
                        if allow_http1 && alpn == "http/1.1" {
                            let sid = st3.new_id();
                            let se = SockEntry::new();
                            let (stx, srx) = mpsc::channel::<SockCmd>();
                            se.set_tx(stx);
                            st3.register(sid, se.clone());
                            st3.opened();
                            st3.push(
                                id,
                                "connection",
                                format!("{}|{}", sid, peer_s).into_bytes(),
                            );
                            st3.push(sid, "open", peer_s.clone().into_bytes());
                            tls_pump(st3, sid, se, stream, srx);
                            return;
                        }
                        let sid = st3.new_id();
                        let he = crate::host::H2Entry::new();
                        let (htx, hrx) = mpsc::channel::<crate::http2::H2Cmd>();
                        he.set_tx(htx);
                        he.set_label(&crate::http2::label(secure, &peer_s));
                        st3.h2_register(sid, he.clone());
                        st3.opened();
                        st3.push(
                            id,
                            "h2-session",
                            format!("{}\0{}", sid, peer_s).into_bytes(),
                        );
                        crate::http2::drive_server(st3, sid, he, stream, hrx, alpn);
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => st2.wait(2),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => {
                    st2.push(id, "error", format!("accept {}: {}", e.kind(), e).into_bytes());
                    break;
                }
            }
        }
        st2.push(id, "close", Vec::new());
        st2.forget(id);
        st2.closed();
    });
}

#[derive(serde::Deserialize, Default)]
struct H2ConnectOpts {
    #[serde(default)]
    ca: String,
    #[serde(rename = "rejectUnauthorized", default = "yes")]
    reject_unauthorized: bool,
    #[serde(rename = "servername", default)]
    servername: String,
    #[serde(default)]
    secure: bool,
}

/// `h2Connect(host, port, optsJson)` — the client side of the same. 'connect'
/// arrives once the TLS handshake and the HTTP/2 preface have both finished,
/// which is what makes `session.on('connect')` mean what it means in Node.
fn cb_h2_connect(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let st = j.net.clone();
    let (host, mut port) = net_addr(scope, &a);
    let opts: H2ConnectOpts = serde_json::from_str(&js_str(scope, a.get(2))).unwrap_or_default();
    if port == 0 {
        port = if opts.secure { 443 } else { 80 };
    }
    let id = st.new_id();
    rv.set(v8::Number::new(scope, id as f64).into());
    let hostport = format!("{}:{}", host, port);
    if !j.allow_host(&host) {
        let msg = j.denied("net", &hostport);
        st.push(id, "h2-error", msg.into_bytes());
        st.push(id, "h2-close", Vec::new());
        return;
    }
    let server_name = if opts.servername.is_empty() {
        host.clone()
    } else {
        opts.servername.clone()
    };
    let cfg = if opts.secure {
        match crate::http2::client_config(&opts.ca, opts.reject_unauthorized) {
            Ok(c) => Some(c),
            Err(e) => {
                st.push(id, "h2-error", e.into_bytes());
                st.push(id, "h2-close", Vec::new());
                return;
            }
        }
    } else {
        None
    };
    let he = crate::host::H2Entry::new();
    let (htx, hrx) = mpsc::channel::<crate::http2::H2Cmd>();
    he.set_tx(htx);
    he.set_label(&crate::http2::label(opts.secure, &hostport));
    st.h2_register(id, he.clone());
    st.opened();
    let st2 = st.clone();
    std::thread::spawn(move || {
        let stream: Box<dyn tls::TlsIo> = match cfg {
            Some(c) => match tls::connect(&host, port, &server_name, c) {
                Ok(c) => Box::new(c.stream),
                Err(e) => {
                    st2.push(id, "h2-error", e.into_bytes());
                    if !he.released.swap(true, Ordering::SeqCst) {
                        st2.closed();
                    }
                    st2.h2_forget(id);
                    st2.push(id, "h2-close", Vec::new());
                    return;
                }
            },
            None => match TcpStream::connect((host.as_str(), port)) {
                Ok(s) => Box::new(s),
                Err(e) => {
                    st2.push(
                        id,
                        "h2-error",
                        format!("connect {} {}: {}", e.kind(), hostport, e).into_bytes(),
                    );
                    if !he.released.swap(true, Ordering::SeqCst) {
                        st2.closed();
                    }
                    st2.h2_forget(id);
                    st2.push(id, "h2-close", Vec::new());
                    return;
                }
            },
        };
        let alpn = stream.alpn();
        if opts.secure && alpn != "h2" {
            st2.push(
                id,
                "h2-error",
                format!("Protocol error. ALPN negotiated {:?}, not h2", alpn).into_bytes(),
            );
            if !he.released.swap(true, Ordering::SeqCst) {
                st2.closed();
            }
            st2.h2_forget(id);
            st2.push(id, "h2-close", Vec::new());
            return;
        }
        crate::http2::drive_client(st2, id, he, stream, hrx, alpn);
    });
}

fn h2_entry(scope: &v8::PinScope, a: &v8::FunctionCallbackArguments) -> Option<(u32, Arc<crate::host::H2Entry>)> {
    let sid = js_str(scope, a.get(0)).parse::<u32>().unwrap_or(0);
    job().net.h2_get(sid).map(|e| (sid, e))
}

fn cb_h2_request(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    if let Some((_, e)) = h2_entry(scope, &a) {
        e.send(crate::http2::H2Cmd::Request {
            local: js_str(scope, a.get(1)).parse::<u32>().unwrap_or(0),
            headers: js_str(scope, a.get(2)),
            end_stream: a.get(3).boolean_value(scope),
        });
    }
}

fn cb_h2_respond(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    if let Some((_, e)) = h2_entry(scope, &a) {
        e.send(crate::http2::H2Cmd::Respond {
            local: js_str(scope, a.get(1)).parse::<u32>().unwrap_or(0),
            headers: js_str(scope, a.get(2)),
            end_stream: a.get(3).boolean_value(scope),
        });
    }
}

fn cb_h2_write(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    if let Some((_, e)) = h2_entry(scope, &a) {
        e.send(crate::http2::H2Cmd::Write {
            local: js_str(scope, a.get(1)).parse::<u32>().unwrap_or(0),
            data: raw_bytes(scope, a.get(2)),
        });
    }
}

fn cb_h2_end(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    if let Some((_, e)) = h2_entry(scope, &a) {
        e.send(crate::http2::H2Cmd::End {
            local: js_str(scope, a.get(1)).parse::<u32>().unwrap_or(0),
        });
    }
}

fn cb_h2_reset(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    if let Some((_, e)) = h2_entry(scope, &a) {
        e.send(crate::http2::H2Cmd::Reset {
            local: js_str(scope, a.get(1)).parse::<u32>().unwrap_or(0),
            code: js_str(scope, a.get(2)).parse::<u32>().unwrap_or(0),
        });
    }
}

fn cb_h2_trailers(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    if let Some((_, e)) = h2_entry(scope, &a) {
        e.send(crate::http2::H2Cmd::Trailers {
            local: js_str(scope, a.get(1)).parse::<u32>().unwrap_or(0),
            headers: js_str(scope, a.get(2)),
        });
    }
}

/// `h2SessionClose(id)` — GOAWAY once the open streams finish. Idempotent.
fn cb_h2_session_close(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let st = job().net.clone();
    if let Some((_, e)) = h2_entry(scope, &a) {
        e.stop.store(true, Ordering::SeqCst);
        e.send(crate::http2::H2Cmd::Close);
        st.cv.notify_all();
    }
}

// ---- dgram ---------------------------------------------------------------
//
// One `UdpSocket` per dgram handle, read by one thread with a 200 ms timeout.
// There is no shutdown to perform on UDP, so `close` is a flag the thread
// notices at its next turn, and no writer thread: `send_to` takes `&self`, so
// the isolate thread writes through the same handle the reader reads from.
// Events are `listening` (`addr\0port`), `message` (`addr\0port\0payload`),
// `error` and `close`, on the same queue the TCP sockets use.

/// The one place a dgram socket leaves the live count and emits 'close' —
/// whichever side gets there first wins, so neither a `close()` nor a read
/// error can release the count twice.
fn udp_finish(st: &NetState, id: u32, e: &crate::host::UdpEntry) {
    if e.closed.swap(true, Ordering::SeqCst) {
        return;
    }
    st.udp_forget(id);
    st.push(id, "close", Vec::new());
    st.closed();
}

/// `dgramBind(host, port)` — binds a local port and starts the reader. Binding
/// reachable only from this machine needs no grant; sending needs one.
fn cb_dgram_bind(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let st = j.net.clone();
    let (host, port) = net_addr(scope, &a);
    let id = st.new_id();
    rv.set(v8::Number::new(scope, id as f64).into());
    let sock = match std::net::UdpSocket::bind((host.as_str(), port)) {
        Ok(s) => s,
        Err(e) => {
            st.push(
                id,
                "error",
                format!("bind {}:{} {}: {}", host, port, e.kind(), e).into_bytes(),
            );
            st.push(id, "close", Vec::new());
            return;
        }
    };
    let actual = match sock.local_addr() {
        Ok(x) => x,
        Err(_) => std::net::SocketAddr::from(([0, 0, 0, 0], port)),
    };
    // A timeout, not a blocking read: it is what lets the thread see `close`
    // without a second thread to interrupt it.
    let _ = sock.set_read_timeout(Some(std::time::Duration::from_millis(200)));
    let entry = crate::host::UdpEntry::new(sock);
    entry.set_label(&format!("udp socket {}", actual));
    st.udp_register(id, entry.clone());
    st.opened();
    std::thread::spawn(move || {
        st.push(
            id,
            "listening",
            format!("{}\0{}", actual.ip(), actual.port()).into_bytes(),
        );
        let mut buf = vec![0u8; 65536];
        loop {
            if entry.closed.load(Ordering::SeqCst) {
                break;
            }
            match entry.sock.recv_from(&mut buf) {
                Ok((n, from)) => {
                    let mut data = format!("{}\0{}\0", from.ip(), from.port()).into_bytes();
                    data.extend_from_slice(&buf[..n]);
                    st.push(id, "message", data);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => {
                    st.push(id, "error", format!("recv {}: {}", e.kind(), e).into_bytes());
                    udp_finish(&st, id, &entry);
                    break;
                }
            }
        }
    });
}

/// Whichever grant names a host, or the wildcard. `allow_host` itself is an
/// exact match on the TCP side; a dgram send is a destination the caller typed,
/// so the same refusal text is reused rather than a second one invented.
fn net_granted(j: &Job, host: &str) -> bool {
    j.allow_host(host) || j.allow_net.iter().any(|g| g == "*")
}

/// `dgramSend(id, host, port, latin1)` — one datagram. The empty string means
/// it left; anything else is the message for the callback's Error.
fn cb_dgram_send(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let id = js_str(scope, a.get(0)).parse::<u32>().unwrap_or(0);
    let host = arg(scope, &a, 1);
    let port = js_str(scope, a.get(2)).parse::<u16>().unwrap_or(0);
    let hostport = format!("{}:{}", host, port);
    if !net_granted(j, &host) {
        let msg = j.denied("net", &hostport);
        throw_code(scope, "ERR_ACCESS_DENIED", &msg);
        return;
    }
    let payload = raw_bytes(scope, a.get(3));
    let Some(entry) = j.net.udp_get(id) else {
        rv.set(v8::String::new(scope, "ERR_SOCKET_DGRAM_NOT_RUNNING socket is not bound").unwrap().into());
        return;
    };
    let out = match (host.as_str(), port).to_socket_addrs() {
        Ok(mut it) => match it.next() {
            Some(dest) => match entry.sock.send_to(&payload, dest) {
                Ok(_) => String::new(),
                Err(e) => format!("send {} {}: {}", e.kind(), hostport, e),
            },
            None => format!("send {}: no address", hostport),
        },
        Err(e) => format!("send {} {}: {}", e.kind(), hostport, e),
    };
    rv.set(v8::String::new(scope, &out).unwrap().into());
}

/// `dgramClose(id)` — sets the flag and emits 'close' now, so a program does not
/// wait a read timeout for its own close. Idempotent.
fn cb_dgram_close(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let id = js_str(scope, a.get(0)).parse::<u32>().unwrap_or(0);
    if let Some(e) = j.net.udp_get(id) {
        udp_finish(&j.net, id, &e);
    }
}

/// `dgramBroadcast(id, on)` and `dgramTTL(id, n)` are the two socket options a
/// UDP client sets for itself; both fail only on a socket that is gone.
fn cb_dgram_broadcast(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = js_str(scope, a.get(0)).parse::<u32>().unwrap_or(0);
    let on = a.get(1).boolean_value(scope);
    let out = match job().net.udp_get(id) {
        Some(e) => match e.sock.set_broadcast(on) {
            Ok(_) => String::new(),
            Err(er) => format!("{}: {}", er.kind(), er),
        },
        None => "ERR_SOCKET_DGRAM_NOT_RUNNING socket is not bound".to_string(),
    };
    rv.set(v8::String::new(scope, &out).unwrap().into());
}

fn cb_dgram_ttl(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = js_str(scope, a.get(0)).parse::<u32>().unwrap_or(0);
    let ttl = a.get(1).uint32_value(scope).unwrap_or(1).min(255);
    let out = match job().net.udp_get(id) {
        Some(e) => match e.sock.set_ttl(ttl) {
            Ok(_) => String::new(),
            Err(er) => format!("{}: {}", er.kind(), er),
        },
        None => "ERR_SOCKET_DGRAM_NOT_RUNNING socket is not bound".to_string(),
    };
    rv.set(v8::String::new(scope, &out).unwrap().into());
}

/// `dgramMembership(id, group, join)` — IPv4 multicast only; an IPv6 group is
/// refused by name rather than silently joined on the wrong interface.
fn cb_dgram_membership(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = js_str(scope, a.get(0)).parse::<u32>().unwrap_or(0);
    let group = arg(scope, &a, 1);
    let join = a.get(2).boolean_value(scope);
    let Some(e) = job().net.udp_get(id) else {
        throw_code(scope, "ERR_SOCKET_DGRAM_NOT_RUNNING", "socket is not bound");
        return;
    };
    let Ok(v4) = group.parse::<std::net::Ipv4Addr>() else {
        throw_code(
            scope,
            "ERR_INVALID_ARG_VALUE",
            &format!("multicast group '{}' is not an IPv4 address", group),
        );
        return;
    };
    let any = std::net::Ipv4Addr::UNSPECIFIED;
    let out = match if join {
        e.sock.join_multicast_v4(&v4, &any)
    } else {
        e.sock.leave_multicast_v4(&v4, &any)
    } {
        Ok(_) => String::new(),
        Err(er) => format!("{}: {}", er.kind(), er),
    };
    rv.set(v8::String::new(scope, &out).unwrap().into());
}

/// "4|1.2.3.4", "6|::1" or "E|the error". `|` cannot appear in either half.
fn lookup_text(host: &str) -> String {
    match (host, 0u16).to_socket_addrs() {
        Ok(mut it) => match it.next() {
            Some(sa) => format!("{}|{}", if sa.is_ipv4() { 4 } else { 6 }, sa.ip()),
            None => "E|ENOTFOUND no addresses".to_string(),
        },
        Err(e) => format!("E|{} {}", e.kind(), e),
    }
}

// ---- child processes -----------------------------------------------------
//
// A child is socket-shaped here: an id, a queue entry, and events that arrive
// through the same pump the sockets use. The grant is checked once, at spawn,
// against the program's base name. stdin rides the writer channel every socket
// already has, so `netWrite` is the write path and only spawn and kill are new.

type ChildSlot = Arc<std::sync::Mutex<std::process::Child>>;

fn child_table() -> &'static std::sync::Mutex<std::collections::HashMap<u32, ChildSlot>> {
    static T: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<u32, ChildSlot>>,
    > = std::sync::OnceLock::new();
    T.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Job end: a child that outlived the job would keep writing into a queue
/// nobody drains, and on Windows it would keep the console alive with it.
pub fn kill_children() {
    let procs: Vec<ChildSlot> = match child_table().lock() {
        Ok(mut m) => m.drain().map(|(_, c)| c).collect(),
        Err(_) => Vec::new(),
    };
    for c in procs {
        if let Ok(mut child) = c.lock() {
            let _ = child.kill();
        }
    }
}

#[derive(serde::Deserialize, Default)]
struct ChildOpts {
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    env: Option<Vec<(String, String)>>,
}

fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|b| *b as char).collect()
}

fn child_command(
    j: &Job,
    exe: &str,
    args: &[String],
    opts: &ChildOpts,
) -> Result<std::process::Command, String> {
    let argv = child_argv(j, exe, args, opts)?;
    let mut cmd = std::process::Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    if let Some(d) = opts.cwd.as_deref() {
        if !d.is_empty() {
            cmd.current_dir(d);
        }
    }
    if let Some(env) = opts.env.as_ref() {
        cmd.env_clear();
        for (k, v) in env {
            cmd.env(k, v);
        }
    }
    Ok(cmd)
}

/// A child of a job gets the job's own `fs` and `net` grants and nothing
/// wider (`docs/specs/2026-12-11-subplan-bwrap-bridge.md` §Decision): on Linux
/// the command line is wrapped in a rebuilt root when bwrap is the backend.
#[cfg(target_os = "linux")]
fn child_argv(j: &Job, exe: &str, args: &[String], opts: &ChildOpts) -> Result<Vec<String>, String> {
    let mut argv = vec![exe.to_string()];
    argv.extend(args.iter().cloned());
    if j.allow_fs_any {
        say_child_unconfined("the job's fs grant is * (every path)");
        return Ok(argv);
    }
    let (backend, why) = child_backend();
    if backend != crate::cli::sandbox::Backend::Bwrap {
        say_child_unconfined(why.as_deref().unwrap_or("no usable Linux backend"));
        return Ok(argv);
    }
    let write: Vec<String> = j
        .allow_fs
        .iter()
        .filter(|p| std::fs::symlink_metadata(p).is_ok())
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let dir = match opts.cwd.as_deref() {
        Some(d) if !d.is_empty() => {
            let p = std::path::Path::new(d);
            if p.is_absolute() {
                d.to_string()
            } else {
                j.cwd.join(p).to_string_lossy().into_owned()
            }
        }
        _ => j.cwd.to_string_lossy().into_owned(),
    };
    let env: Option<Vec<String>> = opts
        .env
        .as_ref()
        .map(|list| list.iter().map(|(k, v)| format!("{}={}", k, v)).collect());
    let o = crate::cli::sandbox::Options {
        write,
        read: Vec::new(),
        net: !j.allow_net.is_empty(),
        dir,
        env,
    };
    let (line, wrapped) = crate::cli::sandbox::wrap(&argv, &o)?;
    if !wrapped {
        say_child_unconfined("no usable Linux backend");
        return Ok(argv);
    }
    Ok(line)
}

#[cfg(not(target_os = "linux"))]
fn child_argv(_j: &Job, exe: &str, args: &[String], _opts: &ChildOpts) -> Result<Vec<String>, String> {
    let mut argv = vec![exe.to_string()];
    argv.extend(args.iter().cloned());
    Ok(argv)
}

#[cfg(target_os = "linux")]
fn child_backend() -> (crate::cli::sandbox::Backend, Option<String>) {
    static B: std::sync::OnceLock<(crate::cli::sandbox::Backend, Option<String>)> =
        std::sync::OnceLock::new();
    B.get_or_init(crate::cli::sandbox::children_backend).clone()
}

#[cfg(target_os = "linux")]
fn say_child_unconfined(why: &str) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        eprintln!("aetox-rt: a job's child process ran unconfined: {}", why);
    });
}

fn child_reader<R: Read + Send + 'static>(
    st: Arc<NetState>,
    id: u32,
    kind: &'static str,
    mut r: R,
    open: Arc<std::sync::atomic::AtomicU32>,
) {
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 32 * 1024];
        loop {
            match r.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => st.push(id, kind, buf[..n].to_vec()),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        open.fetch_sub(1, Ordering::SeqCst);
    });
}

/// Node's code and errno where the system takes no command line of this length.
fn too_long(e: &std::io::Error) -> Option<(&'static str, i32)> {
    match e.raw_os_error()? {
        // ERROR_FILENAME_EXCED_RANGE
        206 if cfg!(windows) => Some(("ENAMETOOLONG", -4064)),
        7 if cfg!(unix) => Some(("E2BIG", -7)),
        _ => None,
    }
}

/// `spawnProcess(exe, argsJson, optsJson)` — returns the id at once, or the errno
/// of a command line that is too long, which Node throws and does not emit. 'spawn'
/// carries the pid; 'stdout'/'stderr' carry bytes; 'exit' carries the code and
/// 'close' follows once both pipes have drained, which is Node's order.
fn cb_spawn(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let st = j.net.clone();
    let exe = arg(scope, &a, 0);
    let args: Vec<String> = serde_json::from_str(&js_str(scope, a.get(1))).unwrap_or_default();
    let opts: ChildOpts = serde_json::from_str(&js_str(scope, a.get(2))).unwrap_or_default();
    let id = st.new_id();
    rv.set(v8::Number::new(scope, id as f64).into());
    if !j.allow_run(&exe) {
        let msg = j.denied("run", &exe);
        st.push(id, "error", msg.into_bytes());
        st.push(id, "close", Vec::new());
        return;
    }
    let mut cmd = match child_command(j, &exe, &args, &opts) {
        Ok(c) => c,
        Err(msg) => {
            st.push(id, "error", format!("spawn {}: {}", exe, msg).into_bytes());
            st.push(id, "close", Vec::new());
            return;
        }
    };
    cmd.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            if let Some((_, errno)) = too_long(&e) {
                rv.set(v8::Number::new(scope, errno as f64).into());
                return;
            }
            let tag = if e.kind() == std::io::ErrorKind::NotFound {
                "ENOENT: "
            } else {
                ""
            };
            st.push(id, "error", format!("spawn {}{}: {}", tag, exe, e).into_bytes());
            st.push(id, "close", Vec::new());
            return;
        }
    };
    let pid = child.id();
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let entry = SockEntry::new();
    let (tx, rx) = mpsc::channel::<SockCmd>();
    entry.set_tx(tx);
    entry.set_label(&format!("child process {} {}", pid, exe));
    st.register(id, entry);
    st.opened();
    st.push(id, "spawn", pid.to_string().into_bytes());
    let slot: ChildSlot = Arc::new(std::sync::Mutex::new(child));
    if let Ok(mut m) = child_table().lock() {
        m.insert(id, slot.clone());
    }
    if let Some(mut sin) = stdin {
        std::thread::spawn(move || {
            while let Ok(cmd) = rx.recv() {
                match cmd {
                    SockCmd::Data(d) => {
                        if sin.write_all(&d).is_err() {
                            break;
                        }
                    }
                    // 'end' closes the pipe, which is the child's EOF.
                    _ => break,
                }
            }
        });
    }
    let open = Arc::new(std::sync::atomic::AtomicU32::new(2));
    if let Some(o) = stdout {
        child_reader(st.clone(), id, "stdout", o, open.clone());
    } else {
        open.fetch_sub(1, Ordering::SeqCst);
    }
    if let Some(e) = stderr {
        child_reader(st.clone(), id, "stderr", e, open.clone());
    } else {
        open.fetch_sub(1, Ordering::SeqCst);
    }
    let st2 = st.clone();
    std::thread::spawn(move || {
        let mut code: Option<i32> = None;
        loop {
            // try_wait, not wait: the mutex is shared with kill(), and holding
            // it across a blocking wait would make a kill wait for the exit it
            // is trying to cause.
            let done = match slot.lock() {
                Ok(mut c) => match c.try_wait() {
                    Ok(Some(status)) => {
                        code = status.code();
                        true
                    }
                    Ok(None) => false,
                    Err(_) => true,
                },
                Err(_) => true,
            };
            if done {
                break;
            }
            st2.wait(10);
        }
        if let Ok(mut m) = child_table().lock() {
            m.remove(&id);
        }
        st2.push(id, "exit", code.unwrap_or(-1).to_string().into_bytes());
        while open.load(Ordering::SeqCst) > 0 {
            st2.wait(2);
        }
        st2.push(id, "close", Vec::new());
        st2.forget(id);
        st2.closed();
    });
}

/// `killProcess(id)` — SIGTERM's Windows stand-in is the same call.
/// `childRef(id, on)` — `child.unref()` and `child.ref()`. The child keeps
/// running; what changes is whether the event loop waits for its pipes. One
/// swap decides who gives the count back (here or at the child's close), so the
/// count cannot be decremented twice.
fn cb_child_ref(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = js_str(scope, a.get(0)).parse::<u32>().unwrap_or(0);
    let on = js_str(scope, a.get(1)) == "true";
    let st = job().net.clone();
    let Some(e) = st.get(id) else { return };
    if on {
        if e.released.swap(false, Ordering::SeqCst) {
            st.opened();
        }
    } else if !e.released.swap(true, Ordering::SeqCst) {
        st.closed();
    }
}

fn cb_child_kill(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = js_str(scope, a.get(0)).parse::<u32>().unwrap_or(0);
    let slot = child_table()
        .lock()
        .ok()
        .and_then(|m| m.get(&id).cloned());
    if let Some(c) = slot {
        if let Ok(mut child) = c.lock() {
            let _ = child.kill();
        }
    }
}

/// `spawnProcessSync(exe, argsJson, optsJson)` — the blocking form, for the
/// callers that cannot wait for an event. Output crosses as latin1, one byte
/// per character, the same convention every other binary path uses.
fn cb_spawn_sync(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let exe = arg(scope, &a, 0);
    let args: Vec<String> = serde_json::from_str(&js_str(scope, a.get(1))).unwrap_or_default();
    let opts: ChildOpts = serde_json::from_str(&js_str(scope, a.get(2))).unwrap_or_default();
    let out = if !j.allow_run(&exe) {
        serde_json::json!({"denied": j.denied("run", &exe)})
    } else {
        match child_command(j, &exe, &args, &opts) {
            Ok(mut cmd) => match cmd.output() {
                Ok(o) => serde_json::json!({
                    "status": o.status.code(),
                    "stdout": latin1(&o.stdout),
                    "stderr": latin1(&o.stderr),
                }),
                Err(e) => serde_json::json!({
                    "error": format!("spawn {}: {}", exe, e),
                    "code": match too_long(&e) {
                        Some((code, _)) => code,
                        None if e.kind() == std::io::ErrorKind::NotFound => "ENOENT",
                        None => "EIO",
                    },
                    "errno": too_long(&e).map(|x| x.1),
                }),
            },
            Err(e) => serde_json::json!({"error": format!("spawn {}: {}", exe, e), "code": "EACCES"}),
        }
    };
    rv.set(v8::String::new(scope, &out.to_string()).unwrap().into());
}

// ---- install -------------------------------------------------------------

macro_rules! put {
    ($scope:expr, $obj:expr, $name:expr, $f:expr) => {{
        if let Some(func) = v8::Function::new($scope, $f) {
            if let Some(k) = v8::String::new($scope, $name) {
                let _ = $obj.set($scope, k.into(), func.into());
            }
        }
    }};
}

fn cb_vm_context_new(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    match crate::vm::create(scope, a.get(0)) {
        Some(id) => rv.set(v8::Number::new(scope, id as f64).into()),
        None => throw_code(scope, "ERR_VM_CONTEXT", "vm: could not create a context"),
    }
}

fn cb_vm_context_raw(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    match crate::vm::create_raw(scope) {
        Some((global, id)) => {
            let arr = v8::Array::new(scope, 2);
            let _ = arr.set_index(scope, 0, global.into());
            let _ = arr.set_index(scope, 1, v8::Number::new(scope, id as f64).into());
            rv.set(arr.into());
        }
        None => throw_code(scope, "ERR_VM_CONTEXT", "vm: could not create a context"),
    }
}

fn cb_vm_run_in_context(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = a.get(0).uint32_value(scope).unwrap_or(0) as u64;
    let code = a.get(1).to_rust_string_lossy(scope);
    let file = a.get(2).to_rust_string_lossy(scope);
    match crate::vm::run(scope, id, &code, &file) {
        Ok(v) => rv.set(v),
        Err(crate::vm::Failed::Threw(e)) => drop(scope.throw_exception(e)),
        Err(crate::vm::Failed::Says(e)) => throw_code(scope, "ERR_VM_EXECUTION", &e),
    }
}

fn cb_vm_run_here(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let code = a.get(0).to_rust_string_lossy(scope);
    let file = a.get(1).to_rust_string_lossy(scope);
    match crate::vm::run_here(scope, &code, &file) {
        Ok(v) => rv.set(v),
        Err(crate::vm::Failed::Threw(e)) => drop(scope.throw_exception(e)),
        Err(crate::vm::Failed::Says(e)) => throw_code(scope, "ERR_VM_EXECUTION", &e),
    }
}

pub fn install_bridge(scope: &mut v8::PinScope, ctx: v8::Local<v8::Context>) {
    let global = ctx.global(scope);
    let obj = v8::Object::new(scope);
    put!(scope, obj, "print", cb_print);
    put!(scope, obj, "eprint", cb_eprint);
    put!(scope, obj, "now", cb_now);
    put!(scope, obj, "perf", cb_perf);
    put!(scope, obj, "rand", cb_rand);
    put!(scope, obj, "randBytes", cb_rand_bytes);
    put!(scope, obj, "heap", cb_heap);
    put!(scope, obj, "exit", cb_exit);
    put!(scope, obj, "argvJson", cb_argv);
    put!(scope, obj, "envKeys", cb_env_keys);
    put!(scope, obj, "envGet", cb_env_get);
    put!(scope, obj, "cwd", cb_cwd);
    put!(scope, obj, "execPath", cb_exec_path);
    put!(scope, obj, "platform", cb_platform);
    put!(scope, obj, "versionsJson", cb_versions);
    put!(scope, obj, "readFile", cb_read_file);
    put!(scope, obj, "writeFile", cb_write_file);
    put!(scope, obj, "exists", cb_exists);
    put!(scope, obj, "readdir", cb_readdir);
    put!(scope, obj, "readdirTypes", cb_readdir_types);
    put!(scope, obj, "stat", cb_stat);
    put!(scope, obj, "decodeUtf8", cb_decode_utf8);
    put!(scope, obj, "mkdir", cb_mkdir);
    put!(scope, obj, "rm", cb_rm);
    put!(scope, obj, "rename", cb_rename);
    // fs.open and the four calls that take the fd it returns. The sync form is
    // the same code on this thread; the async form posts its answer on the io
    // queue, which `module.rs` drains in the loop.
    put!(scope, obj, "fsOpenSync", cb_fs_open_sync);
    put!(scope, obj, "fsReadSync", cb_fs_read_sync);
    put!(scope, obj, "fsWriteSync", cb_fs_write_sync);
    put!(scope, obj, "fsCloseSync", cb_fs_close_sync);
    put!(scope, obj, "fsFstatSync", cb_fs_fstat_sync);
    put!(scope, obj, "fsFdatasyncSync", cb_fs_fdatasync_sync);
    put!(scope, obj, "fsFtruncateSync", cb_fs_ftruncate_sync);
    put!(scope, obj, "fsFchmodSync", cb_fs_fchmod_sync);
    put!(scope, obj, "fsOpenAsync", cb_fs_open_async);
    put!(scope, obj, "fsReadAsync", cb_fs_read_async);
    put!(scope, obj, "fsWriteAsync", cb_fs_write_async);
    put!(scope, obj, "fsCloseAsync", cb_fs_close_async);
    put!(scope, obj, "fsFstatAsync", cb_fs_fstat_async);
    put!(scope, obj, "hashNew", cb_hash_new);
    put!(scope, obj, "hashUpdate", cb_hash_update);
    put!(scope, obj, "hashDigest", cb_hash_digest);
    put!(scope, obj, "hashCopy", cb_hash_copy);
    put!(scope, obj, "hmacNew", cb_hmac_new);
    put!(scope, obj, "hmacUpdate", cb_hmac_update);
    put!(scope, obj, "hmacDigest", cb_hmac_digest);
    put!(scope, obj, "hmacCopy", cb_hmac_copy);
    put!(scope, obj, "pbkdf2", cb_pbkdf2);
    put!(scope, obj, "scryptKdf", cb_scrypt);
    put!(scope, obj, "cipherNew", cb_cipher_new);
    put!(scope, obj, "cipherUpdate", cb_cipher_update);
    put!(scope, obj, "cipherFinal", cb_cipher_final);
    put!(scope, obj, "cipherTag", cb_cipher_tag);
    put!(scope, obj, "cipherSetTag", cb_cipher_set_tag);
    put!(scope, obj, "cipherAad", cb_cipher_aad);
    put!(scope, obj, "cipherPadding", cb_cipher_padding);
    put!(scope, obj, "keygen", cb_keygen);
    put!(scope, obj, "keyInfo", cb_key_info);
    put!(scope, obj, "signKey", cb_sign);
    put!(scope, obj, "verifyKey", cb_verify);
    put!(scope, obj, "x509Parse", cb_x509);
    put!(scope, obj, "x509PublicKey", cb_x509_public_key);
    put!(scope, obj, "x509CheckPrivateKey", cb_x509_check_private_key);
    put!(scope, obj, "x509Verify", cb_x509_verify);
    put!(scope, obj, "hkdf", cb_hkdf);
    put!(scope, obj, "rsaCrypt", cb_rsa_crypt);
    put!(scope, obj, "watchStart", cb_watch_start);
    put!(scope, obj, "watchStop", cb_watch_stop);
    put!(scope, obj, "watchRef", cb_watch_ref);
    put!(scope, obj, "zlibDeflate", cb_zlib_deflate);
    put!(scope, obj, "zlibInflate", cb_zlib_inflate);
    put!(scope, obj, "zlibGzip", cb_zlib_gzip);
    put!(scope, obj, "zlibGunzip", cb_zlib_gunzip);
    // The streaming half: an id in, chunks in, chunks out (`zlib.rs`).
    put!(scope, obj, "zlibStreamNew", cb_zlib_stream_new);
    put!(scope, obj, "zlibStreamWrite", cb_zlib_stream_write);
    put!(scope, obj, "zlibStreamFinish", cb_zlib_stream_finish);
    put!(scope, obj, "zlibStreamFree", cb_zlib_stream_free);
    // `v8.serialize` and the two classes, over V8's own wire format.
    put!(scope, obj, "v8Serialize", cb_v8_serialize_ops);
    put!(scope, obj, "v8DeserializeHeader", cb_v8_deserialize_header);
    put!(scope, obj, "v8DeserializeAt", cb_v8_deserialize_at);
    put!(scope, obj, "timerAdd", cb_timer_add);
    put!(scope, obj, "timerClear", cb_timer_clear);
    put!(scope, obj, "timerRef", cb_timer_ref);
    // The fake clock a test installs: `vi.useFakeTimers` and the advance calls
    // are these, so one `advanceTimersByTime` is one native call however many
    // timers it has to fire.
    put!(scope, obj, "fakeStart", cb_fake_start);
    put!(scope, obj, "fakeStop", cb_fake_stop);
    put!(scope, obj, "fakeNow", cb_fake_now);
    put!(scope, obj, "fakeSetSystemTime", cb_fake_set_system_time);
    put!(scope, obj, "fakeTick", cb_fake_tick);
    put!(scope, obj, "fakeNext", cb_fake_next);
    put!(scope, obj, "fakeLast", cb_fake_last);
    put!(scope, obj, "fakeCount", cb_fake_count);
    put!(scope, obj, "modulesReset", cb_modules_reset);
    put!(scope, obj, "refused", cb_refused);
    put!(scope, obj, "contextGet", cb_context_get);
    put!(scope, obj, "contextSet", cb_context_set);
    put!(scope, obj, "setTimeZone", cb_set_time_zone);
    put!(scope, obj, "encodingName", cb_encoding_name);
    put!(scope, obj, "decodeText", cb_decode_text);
    put!(scope, obj, "valueKinds", cb_value_kinds);
    put!(scope, obj, "promiseDetails", cb_promise_details);
    put!(scope, obj, "proxyDetails", cb_proxy_details);
    put!(scope, obj, "previewEntries", cb_preview_entries);
    put!(scope, obj, "constructorName", cb_constructor_name);
    put!(scope, obj, "ownNonIndex", cb_own_non_index);
    put!(scope, obj, "utf8Encode", cb_utf8_encode);
    put!(scope, obj, "utf8Length", cb_utf8_length);
    put!(scope, obj, "latin1Encode", cb_latin1_encode);
    put!(scope, obj, "latin1Decode", cb_latin1_decode);
    put!(scope, obj, "bytesFind", cb_bytes_find);
    put!(scope, obj, "bytesCompare", cb_bytes_compare);
    put!(scope, obj, "fsOp", crate::fsops::cb_fs_op);
    put!(scope, obj, "urlParse", crate::weburl::cb_url_parse);
    put!(scope, obj, "urlSet", crate::weburl::cb_url_set);
    put!(scope, obj, "urlDomain", crate::weburl::cb_url_domain);
    put!(scope, obj, "rejected", cb_rejected);
    put!(scope, obj, "fetch", cb_fetch);
    // The streaming half of the same call: a head event, then a chunk per
    // pull (`native.rs` "streaming fetch"). `fetch` itself stays for the
    // one-shot JSON path the loader and `--make-snapshot` already use.
    put!(scope, obj, "fetchStart", cb_fetch_start);
    put!(scope, obj, "fetchChunk", cb_fetch_chunk);
    put!(scope, obj, "fetchCancel", cb_fetch_cancel);
    put!(scope, obj, "fetchTake", cb_fetch_take);
    // RFC 6455: the client owns its socket on a thread, the server is driven
    // by the JS side that already owns one (`websocket.rs`).
    crate::websocket::install(scope, obj);
    // `v8.writeHeapSnapshot` / `v8.getHeapSnapshot`: V8's heap profiler, sunk
    // into a file or a string (`inspector.rs`).
    crate::inspector::install(scope, obj);
    put!(scope, obj, "rss", cb_rss);
    put!(scope, obj, "osInfo", cb_os_info);
    put!(scope, obj, "reportHeader", cb_report_header);
    put!(scope, obj, "netConnect", cb_net_connect);
    put!(scope, obj, "netConnectTls", cb_net_connect_tls);
    put!(scope, obj, "netListenTls", cb_net_listen_tls);
    put!(scope, obj, "spawnProcess", cb_spawn);
    put!(scope, obj, "spawnProcessSync", cb_spawn_sync);
    put!(scope, obj, "killProcess", cb_child_kill);
    put!(scope, obj, "childRef", cb_child_ref);
    put!(scope, obj, "netWrite", cb_net_write);
    put!(scope, obj, "netEnd", cb_net_end);
    put!(scope, obj, "netDestroy", cb_net_destroy);
    put!(scope, obj, "netListen", cb_net_listen);
    put!(scope, obj, "netClose", cb_net_close);
    put!(scope, obj, "netLookup", cb_net_lookup);
    put!(scope, obj, "netLookupSync", cb_net_lookup_sync);
    put!(scope, obj, "makeRequire", cb_make_require);
    put!(scope, obj, "cjsExports", crate::module::cb_cjs_exports);
    put!(scope, obj, "vmContextNew", cb_vm_context_new);
    put!(scope, obj, "vmContextRaw", cb_vm_context_raw);
    put!(scope, obj, "vmRunInContext", cb_vm_run_in_context);
    put!(scope, obj, "vmRunHere", cb_vm_run_here);
    put!(scope, obj, "dgramBind", cb_dgram_bind);
    put!(scope, obj, "dgramSend", cb_dgram_send);
    put!(scope, obj, "dgramClose", cb_dgram_close);
    put!(scope, obj, "dgramBroadcast", cb_dgram_broadcast);
    put!(scope, obj, "dgramTTL", cb_dgram_ttl);
    put!(scope, obj, "dgramMembership", cb_dgram_membership);
    put!(scope, obj, "h2Listen", cb_h2_listen);
    put!(scope, obj, "h2Connect", cb_h2_connect);
    put!(scope, obj, "h2Request", cb_h2_request);
    put!(scope, obj, "h2Respond", cb_h2_respond);
    put!(scope, obj, "h2Write", cb_h2_write);
    put!(scope, obj, "h2End", cb_h2_end);
    put!(scope, obj, "h2Reset", cb_h2_reset);
    put!(scope, obj, "h2Trailers", cb_h2_trailers);
    put!(scope, obj, "h2SessionClose", cb_h2_session_close);
    crate::worker::install(scope, obj);
    // ---- stdio (lane S) ---------------------------------------------------
    // The four calls the program's own streams are made of: whether this job
    // writes raw, one write of bytes to fd 1/2, the exit status
    // `process.exitCode` leaves behind, and whether an fd is a terminal.
    put!(scope, obj, "raw", cb_raw);
    put!(scope, obj, "writeFd", cb_write_fd);
    put!(scope, obj, "setExitCode", cb_set_exit_code);
    put!(scope, obj, "ttyFd", cb_tty_fd);
    put!(scope, obj, "stdinStart", cb_stdin_start);
    put!(scope, obj, "stdinRef", cb_stdin_ref);
    let _ = global.set(scope, v8::String::new(scope, "__aetox").unwrap().into(), obj.into());
}

/// The external reference table a prelude snapshot needs: one entry per callback
/// `install_bridge` puts on `globalThis.__aetox`, in that exact order.
///
/// V8 serialises each callback as an index into this table, so the table a job
/// restores with has to name the same functions in the same order as the one the
/// blob was built with — a different order calls the wrong function, and nothing
/// in the build fails. `put!` in `install_bridge` and this list move together.
pub fn external_references() -> Vec<v8::ExternalReference> {
    use v8::MapFnTo;
    let mut refs: Vec<v8::ExternalReference> = vec![
        v8::ExternalReference { function: cb_print.map_fn_to() },
        v8::ExternalReference { function: cb_eprint.map_fn_to() },
        v8::ExternalReference { function: cb_now.map_fn_to() },
        v8::ExternalReference { function: cb_perf.map_fn_to() },
        v8::ExternalReference { function: cb_rand.map_fn_to() },
        v8::ExternalReference { function: cb_rand_bytes.map_fn_to() },
        v8::ExternalReference { function: cb_heap.map_fn_to() },
        v8::ExternalReference { function: cb_exit.map_fn_to() },
        v8::ExternalReference { function: cb_argv.map_fn_to() },
        v8::ExternalReference { function: cb_env_keys.map_fn_to() },
        v8::ExternalReference { function: cb_env_get.map_fn_to() },
        v8::ExternalReference { function: cb_cwd.map_fn_to() },
        // `install_bridge` registers `execPath` between `cwd` and `platform`;
        // this list is the index V8 stores for each callback, so a name missing
        // here is "Unknown external reference" at snapshot time.
        v8::ExternalReference { function: cb_exec_path.map_fn_to() },
        v8::ExternalReference { function: cb_platform.map_fn_to() },
        v8::ExternalReference { function: cb_versions.map_fn_to() },
        v8::ExternalReference { function: cb_read_file.map_fn_to() },
        v8::ExternalReference { function: cb_readdir_types.map_fn_to() },
        v8::ExternalReference { function: cb_fs_fdatasync_sync.map_fn_to() },
        v8::ExternalReference { function: cb_fs_ftruncate_sync.map_fn_to() },
        v8::ExternalReference { function: cb_fs_fchmod_sync.map_fn_to() },
        v8::ExternalReference { function: cb_decode_utf8.map_fn_to() },
        v8::ExternalReference { function: cb_write_file.map_fn_to() },
        v8::ExternalReference { function: cb_exists.map_fn_to() },
        v8::ExternalReference { function: cb_readdir.map_fn_to() },
        v8::ExternalReference { function: cb_stat.map_fn_to() },
        v8::ExternalReference { function: cb_mkdir.map_fn_to() },
        v8::ExternalReference { function: cb_rm.map_fn_to() },
        v8::ExternalReference { function: cb_rename.map_fn_to() },
        v8::ExternalReference { function: cb_fs_open_sync.map_fn_to() },
        v8::ExternalReference { function: cb_fs_read_sync.map_fn_to() },
        v8::ExternalReference { function: cb_fs_write_sync.map_fn_to() },
        v8::ExternalReference { function: cb_fs_close_sync.map_fn_to() },
        v8::ExternalReference { function: cb_fs_fstat_sync.map_fn_to() },
        v8::ExternalReference { function: cb_fs_open_async.map_fn_to() },
        v8::ExternalReference { function: cb_fs_read_async.map_fn_to() },
        v8::ExternalReference { function: cb_fs_write_async.map_fn_to() },
        v8::ExternalReference { function: cb_fs_close_async.map_fn_to() },
        v8::ExternalReference { function: cb_fs_fstat_async.map_fn_to() },
        v8::ExternalReference { function: cb_hash_new.map_fn_to() },
        v8::ExternalReference { function: cb_hash_update.map_fn_to() },
        v8::ExternalReference { function: cb_hash_digest.map_fn_to() },
        v8::ExternalReference { function: cb_hash_copy.map_fn_to() },
        v8::ExternalReference { function: cb_hmac_new.map_fn_to() },
        v8::ExternalReference { function: cb_hmac_update.map_fn_to() },
        v8::ExternalReference { function: cb_hmac_digest.map_fn_to() },
        v8::ExternalReference { function: cb_hmac_copy.map_fn_to() },
        v8::ExternalReference { function: cb_pbkdf2.map_fn_to() },
        v8::ExternalReference { function: cb_scrypt.map_fn_to() },
        v8::ExternalReference { function: cb_cipher_new.map_fn_to() },
        v8::ExternalReference { function: cb_cipher_update.map_fn_to() },
        v8::ExternalReference { function: cb_cipher_final.map_fn_to() },
        v8::ExternalReference { function: cb_cipher_tag.map_fn_to() },
        v8::ExternalReference { function: cb_cipher_set_tag.map_fn_to() },
        v8::ExternalReference { function: cb_cipher_aad.map_fn_to() },
        v8::ExternalReference { function: cb_cipher_padding.map_fn_to() },
        v8::ExternalReference { function: cb_keygen.map_fn_to() },
        v8::ExternalReference { function: cb_key_info.map_fn_to() },
        v8::ExternalReference { function: cb_sign.map_fn_to() },
        v8::ExternalReference { function: cb_verify.map_fn_to() },
        v8::ExternalReference { function: cb_x509.map_fn_to() },
        v8::ExternalReference { function: cb_x509_public_key.map_fn_to() },
        v8::ExternalReference { function: cb_x509_check_private_key.map_fn_to() },
        v8::ExternalReference { function: cb_x509_verify.map_fn_to() },
        v8::ExternalReference { function: cb_hkdf.map_fn_to() },
        v8::ExternalReference { function: cb_rsa_crypt.map_fn_to() },
        v8::ExternalReference { function: cb_watch_start.map_fn_to() },
        v8::ExternalReference { function: cb_watch_stop.map_fn_to() },
        v8::ExternalReference { function: cb_watch_ref.map_fn_to() },
        v8::ExternalReference { function: cb_zlib_deflate.map_fn_to() },
        v8::ExternalReference { function: cb_zlib_inflate.map_fn_to() },
        v8::ExternalReference { function: cb_zlib_gzip.map_fn_to() },
        v8::ExternalReference { function: cb_zlib_gunzip.map_fn_to() },
        v8::ExternalReference { function: cb_zlib_stream_new.map_fn_to() },
        v8::ExternalReference { function: cb_zlib_stream_write.map_fn_to() },
        v8::ExternalReference { function: cb_zlib_stream_finish.map_fn_to() },
        v8::ExternalReference { function: cb_zlib_stream_free.map_fn_to() },
        v8::ExternalReference { function: cb_v8_serialize_ops.map_fn_to() },
        v8::ExternalReference { function: cb_v8_deserialize_header.map_fn_to() },
        v8::ExternalReference { function: cb_v8_deserialize_at.map_fn_to() },
        v8::ExternalReference { function: cb_timer_add.map_fn_to() },
        v8::ExternalReference { function: cb_timer_clear.map_fn_to() },
        v8::ExternalReference { function: cb_timer_ref.map_fn_to() },
        // The fake clock a test installs (`vi.useFakeTimers`).
        v8::ExternalReference { function: cb_fake_start.map_fn_to() },
        v8::ExternalReference { function: cb_fake_stop.map_fn_to() },
        v8::ExternalReference { function: cb_fake_now.map_fn_to() },
        v8::ExternalReference {
            function: cb_fake_set_system_time.map_fn_to(),
        },
        v8::ExternalReference { function: cb_fake_tick.map_fn_to() },
        v8::ExternalReference { function: cb_fake_next.map_fn_to() },
        v8::ExternalReference { function: cb_fake_last.map_fn_to() },
        v8::ExternalReference { function: cb_fake_count.map_fn_to() },
        v8::ExternalReference { function: cb_modules_reset.map_fn_to() },
        v8::ExternalReference { function: cb_refused.map_fn_to() },
        v8::ExternalReference { function: cb_context_get.map_fn_to() },
        v8::ExternalReference { function: cb_context_set.map_fn_to() },
        v8::ExternalReference { function: cb_set_time_zone.map_fn_to() },
        v8::ExternalReference { function: cb_encoding_name.map_fn_to() },
        v8::ExternalReference { function: cb_decode_text.map_fn_to() },
        v8::ExternalReference { function: cb_value_kinds.map_fn_to() },
        v8::ExternalReference { function: cb_promise_details.map_fn_to() },
        v8::ExternalReference { function: cb_proxy_details.map_fn_to() },
        v8::ExternalReference { function: cb_preview_entries.map_fn_to() },
        v8::ExternalReference { function: cb_constructor_name.map_fn_to() },
        v8::ExternalReference { function: cb_own_non_index.map_fn_to() },
        v8::ExternalReference { function: cb_utf8_encode.map_fn_to() },
        v8::ExternalReference { function: cb_utf8_length.map_fn_to() },
        v8::ExternalReference { function: cb_latin1_encode.map_fn_to() },
        v8::ExternalReference { function: cb_latin1_decode.map_fn_to() },
        v8::ExternalReference { function: cb_bytes_find.map_fn_to() },
        v8::ExternalReference { function: cb_bytes_compare.map_fn_to() },
        v8::ExternalReference { function: crate::fsops::cb_fs_op.map_fn_to() },
        v8::ExternalReference { function: crate::weburl::cb_url_parse.map_fn_to() },
        v8::ExternalReference { function: crate::weburl::cb_url_set.map_fn_to() },
        v8::ExternalReference { function: crate::weburl::cb_url_domain.map_fn_to() },
        v8::ExternalReference { function: cb_rejected.map_fn_to() },
        v8::ExternalReference { function: cb_fetch.map_fn_to() },
    ];
    // The order below is the order `install_bridge` registers them in, and V8
    // stores each callback as its index here: a name out of place calls the
    // wrong function and nothing about the build fails.
    refs.push(v8::ExternalReference { function: cb_fetch_start.map_fn_to() });
    refs.push(v8::ExternalReference { function: cb_fetch_chunk.map_fn_to() });
    refs.push(v8::ExternalReference { function: cb_fetch_cancel.map_fn_to() });
    refs.push(v8::ExternalReference { function: cb_fetch_take.map_fn_to() });
    refs.extend(crate::websocket::external_references());
    refs.extend(crate::inspector::external_references());
    refs.push(v8::ExternalReference { function: cb_rss.map_fn_to() });
    refs.extend(vec![
        v8::ExternalReference { function: cb_os_info.map_fn_to() },
        v8::ExternalReference { function: cb_report_header.map_fn_to() },
        v8::ExternalReference { function: cb_net_connect.map_fn_to() },
        v8::ExternalReference { function: cb_net_connect_tls.map_fn_to() },
        v8::ExternalReference { function: cb_net_listen_tls.map_fn_to() },
        v8::ExternalReference { function: cb_spawn.map_fn_to() },
        v8::ExternalReference { function: cb_spawn_sync.map_fn_to() },
        v8::ExternalReference { function: cb_child_kill.map_fn_to() },
        v8::ExternalReference { function: cb_child_ref.map_fn_to() },
        v8::ExternalReference { function: cb_net_write.map_fn_to() },
        v8::ExternalReference { function: cb_net_end.map_fn_to() },
        v8::ExternalReference { function: cb_net_destroy.map_fn_to() },
        v8::ExternalReference { function: cb_net_listen.map_fn_to() },
        v8::ExternalReference { function: cb_net_close.map_fn_to() },
        v8::ExternalReference { function: cb_net_lookup.map_fn_to() },
        v8::ExternalReference { function: cb_net_lookup_sync.map_fn_to() },
        v8::ExternalReference { function: cb_make_require.map_fn_to() },
        v8::ExternalReference { function: crate::module::cb_cjs_exports.map_fn_to() },
        v8::ExternalReference { function: cb_vm_context_new.map_fn_to() },
        v8::ExternalReference { function: cb_vm_context_raw.map_fn_to() },
        v8::ExternalReference { function: cb_vm_run_in_context.map_fn_to() },
        v8::ExternalReference { function: cb_vm_run_here.map_fn_to() },
        v8::ExternalReference { function: cb_dgram_bind.map_fn_to() },
        v8::ExternalReference { function: cb_dgram_send.map_fn_to() },
        v8::ExternalReference { function: cb_dgram_close.map_fn_to() },
        v8::ExternalReference { function: cb_dgram_broadcast.map_fn_to() },
        v8::ExternalReference { function: cb_dgram_ttl.map_fn_to() },
        v8::ExternalReference { function: cb_dgram_membership.map_fn_to() },
        v8::ExternalReference { function: cb_h2_listen.map_fn_to() },
        v8::ExternalReference { function: cb_h2_connect.map_fn_to() },
        v8::ExternalReference { function: cb_h2_request.map_fn_to() },
        v8::ExternalReference { function: cb_h2_respond.map_fn_to() },
        v8::ExternalReference { function: cb_h2_write.map_fn_to() },
        v8::ExternalReference { function: cb_h2_end.map_fn_to() },
        v8::ExternalReference { function: cb_h2_reset.map_fn_to() },
        v8::ExternalReference { function: cb_h2_trailers.map_fn_to() },
        v8::ExternalReference { function: cb_h2_session_close.map_fn_to() },
    ]);
    refs.extend(crate::worker::external_references());
    // stdio, in `install_bridge`'s order after the worker's own table.
    refs.push(v8::ExternalReference { function: cb_raw.map_fn_to() });
    refs.push(v8::ExternalReference { function: cb_write_fd.map_fn_to() });
    refs.push(v8::ExternalReference { function: cb_set_exit_code.map_fn_to() });
    refs.push(v8::ExternalReference { function: cb_tty_fd.map_fn_to() });
    refs.push(v8::ExternalReference { function: cb_stdin_start.map_fn_to() });
    refs.push(v8::ExternalReference { function: cb_stdin_ref.map_fn_to() });
    // Last, because no callback of the bridge is it: the prelude's own text, which
    // a snapshot refers to instead of carrying.
    refs.push(v8::ExternalReference {
        pointer: crate::host::prelude_resource() as *const v8::OneByteConst as *mut std::ffi::c_void,
    });
    refs
}

/// The machine facts `os` reports, as one JSON object: a single crossing for a
/// module whose methods are read once and cached by the prelude.
fn cb_os_info(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let text = crate::osinfo::info().to_string();
    if let Some(s) = v8::String::new(scope, &text) {
        rv.set(s.into());
    }
}

/// `process.report.getReport().header`, as one JSON object. The facts are the
/// machine's, so they are read here rather than guessed in JavaScript — and
/// `glibcVersionRuntime` has to be absent on Windows rather than empty, which
/// only the host knows.
fn cb_report_header(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let text = crate::osinfo::report_header().to_string();
    if let Some(s) = v8::String::new(scope, &text) {
        rv.set(s.into());
    }
}

/// `module.createRequire(dir)` — the CJS `require` the loader already builds
/// for a wrapped file, handed to JavaScript with that directory as its base.
fn cb_make_require(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let dir = a.get(0).to_rust_string_lossy(scope);
    let Some(s) = v8::String::new(scope, &dir) else {
        return;
    };
    if let Some(f) = v8::Function::builder(crate::module::cb_cjs_require)
        .data(s.into())
        .build(scope)
    {
        // With `.resolve`, by which tsconfck (in Vite) finds what a tsconfig extends.
        crate::module::dress_require(scope, f, &dir);
        rv.set(f.into());
    }
}

#[allow(dead_code)]
fn _unused(j: &Job) {
    let _ = j.cwd.clone();
}

// ---- stdio ---------------------------------------------------------------
//
// `process.stdout`/`process.stderr` are the program's own fds, not a log of
// what it printed: Node writes the bytes to fd 1/2 (synchronously on Windows,
// for a file, a pipe and a TTY alike — process.html "A note on process I/O"),
// and `process.stdout.write(buf)` of 256 arbitrary bytes has to come back out
// as those 256 bytes. Raw mode is therefore the default for the in-process
// paths (`run`, `-e`/`-p`, a compiled program) and `--json` is the mode that
// reproduces the event stream the gates parse.

/// The status the program asked to exit with: `process.exit(n)`, and
/// `process.exitCode = n` for a program that ends on its own. `-1` means the
/// program never said, and the terminal event decides.
pub static PROCESS_EXIT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

fn cb_raw(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    rv.set(v8::Boolean::new(scope, job().raw).into());
}

/// The bytes a value carries: a view's own bytes, an ArrayBuffer's, or the
/// UTF-8 bytes of a string. One conversion at the boundary, so nothing on the
/// way to the fd can decode or re-encode what it was given.
fn value_bytes(scope: &mut v8::PinScope, v: v8::Local<v8::Value>) -> Vec<u8> {
    if let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(v) {
        let len = view.byte_length();
        let mut buf = vec![0u8; len];
        view.copy_contents(&mut buf);
        return buf;
    }
    if let Ok(ab) = v8::Local::<v8::ArrayBuffer>::try_from(v) {
        return ab
            .get_backing_store()
            .to_vec()
            .into_iter()
            .map(|c| c.get())
            .collect();
    }
    js_str(scope, v).into_bytes()
}

/// `__aetox.writeFd(fd, chunk)` — one write of the program's own output.
fn cb_write_fd(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let fd = a.get(0).int32_value(scope).unwrap_or(1);
    let bytes = value_bytes(scope, a.get(1));
    let j = job();
    if j.raw {
        crate::host::raw_write(fd, &bytes);
    } else if fd == 2 {
        j.err_bytes(&bytes);
    } else {
        j.out_bytes(&bytes);
    }
    rv.set(v8::Boolean::new(scope, true).into());
}

/// `__aetox.setExitCode(n)` — `process.exitCode = n`. Kept beside the exit
/// status because the two are one answer to one question: what status does
/// this process end with.
fn cb_set_exit_code(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let code = a.get(0).int32_value(scope).unwrap_or(0);
    // The status only. `job().exit_code` stays `process.exit`'s own signal —
    // the one the job loop turns into a terminal event — so setting
    // `process.exitCode` cannot change what a `--json` consumer is told.
    PROCESS_EXIT.store(code, std::sync::atomic::Ordering::SeqCst);
}

/// `__aetox.ttyFd(fd)` — whether this fd is a terminal. Node's `isTTY` is a
/// property of the descriptor (`echo foo | node -p "Boolean(process.stdin.isTTY)"`
/// is false, a console is true), so it is asked of the OS, not decided here.
fn cb_tty_fd(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    use std::io::IsTerminal;
    let fd = a.get(0).int32_value(scope).unwrap_or(0);
    let tty = if fd == 0 {
        // Of a `--host` job it is the pipe of the protocol, and one that somebody
        // reads: Windows answers a question about it when the read is over.
        job().raw && std::io::stdin().is_terminal()
    } else if fd == 1 {
        std::io::stdout().is_terminal()
    } else {
        std::io::stderr().is_terminal()
    };
    rv.set(v8::Boolean::new(scope, tty).into());
}

/// `__aetox.stdinStart()` — the one reader thread for fd 0, started the first
/// time the program asks for input and not before: Node's stdin is a paused
/// stream, so a program that never reads it must not have a thread sitting on
/// the fd. Returns the queue id, or 0 when this job has no stdin of its own
/// (`--host` mode: fd 0 there is the protocol channel).
fn cb_stdin_start(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    if !j.raw {
        rv.set(v8::Number::new(scope, 0.0).into());
        return;
    }
    let started = j.stdin_id.get();
    if started != 0 {
        rv.set(v8::Number::new(scope, started as f64).into());
        return;
    }
    let id = j.io.new_id();
    j.stdin_id.set(id);
    let io = j.io.clone();
    std::thread::spawn(move || {
        use std::io::Read;
        let mut stdin = std::io::stdin();
        let mut buf = vec![0u8; 65536];
        loop {
            match stdin.read(&mut buf) {
                Ok(0) => {
                    io.push(id, "end", Vec::new());
                    return;
                }
                Ok(n) => io.push(id, "data", buf[..n].to_vec()),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    io.push(id, "end", Vec::new());
                    return;
                }
            }
        }
    });
    rv.set(v8::Number::new(scope, id as f64).into());
}

/// `__aetox.stdinRef(on)` — whether reading stdin is a reason for the loop to
/// keep turning. A flowing stream holds it open (the program is waiting for
/// input); a paused or unref'd one does not.
fn cb_stdin_ref(
    _scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let on = a.get(0).is_true();
    let j = job();
    if j.stdin_id.get() == 0 || j.stdin_ref.get() == on {
        return;
    }
    j.stdin_ref.set(on);
    if on {
        j.io.opened();
    } else {
        j.io.closed();
    }
}
