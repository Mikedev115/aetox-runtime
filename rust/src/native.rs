//! The `globalThis.__aetox` native bridge. Every function here enforces the
//! job's permissions; nothing reaches the OS before a grant is checked.

use crate::host::{
    job, js_str, real_path, throw_code, Job, NetState, SockCmd, SockEntry,
};
use crate::tls;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc};

fn arg(scope: &v8::PinScope, a: &v8::FunctionCallbackArguments, i: i32) -> String {
    js_str(scope, a.get(i))
}

/// The bytes a JS string already carries. Binary data crosses the bridge as a
/// latin1 string (`prelude.js` `latin1()`), one byte per code unit, so the
/// inverse is one byte per character — `js_str` + `as_bytes()` re-encodes
/// 0x80–0xFF as UTF-8 and writes 384 bytes where Node writes 256.
fn raw_bytes(scope: &v8::PinScope, v: v8::Local<v8::Value>) -> Vec<u8> {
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

// Node names the platform win32 on Windows; a runtime that answers "windows"
// would make every `process.platform === 'win32'` check in the wild fail.
#[cfg(windows)]
const PLATFORM: &str = "win32";
#[cfg(not(windows))]
const PLATFORM: &str = "linux";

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
        "{{\"node\":\"22.22.1\",\"aetox\":\"0.1.0\",\"v8\":\"{}\"}}",
        v8v
    );
    rv.set(v8::String::new(scope, &s).unwrap().into());
}

// ---- fs ------------------------------------------------------------------

/// An fs failure carrying the fields Node's carry: `code` ('ENOENT'), `errno`,
/// `syscall` and `path`. A caller that tries a path and falls through — Vite
/// probes `src/tsconfig.json`, `x.js`, `x.ts` for every import — decides on
/// `e.code === 'ENOENT'`, so a generic 'error' turns a normal miss into a fatal
/// one. The sentence is Node's too: `ENOENT: no such file or directory, stat '…'`.
fn throw_fs(
    scope: &mut v8::PinScope,
    syscall: &str,
    p: &std::path::Path,
    e: &std::io::Error,
) {
    use std::io::ErrorKind::*;
    let (code, errno, what) = match e.kind() {
        NotFound => ("ENOENT", -4058, "no such file or directory"),
        PermissionDenied => ("EACCES", -4092, "permission denied"),
        AlreadyExists => ("EEXIST", -4075, "file already exists"),
        InvalidInput => ("EINVAL", -4071, "invalid argument"),
        _ => ("EIO", -4094, "i/o error"),
    };
    let msg = format!("{}: {}, {} '{}'", code, what, syscall, p.display());
    let Some(m) = v8::String::new(scope, &msg) else { return };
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

/// (volume serial, file index) of an open handle. std exposes these only
/// behind the unstable `windows_by_handle` feature, so ask the kernel.
#[cfg(windows)]
fn file_id(handle: *mut std::ffi::c_void) -> Option<(u32, u64)> {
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
    Some((o.volume, ((o.index_high as u64) << 32) | o.index_low as u64))
}

fn cb_read_file(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let Some((disp, real)) = fs_path(scope, &a) else { return };
    let mut f = match std::fs::File::open(&disp) {
        Ok(f) => f,
        Err(e) => {
            throw_fs(scope, "open", &disp, &e);
            return;
        }
    };
    if !same_file(&f, &real) {
        let msg = j.denied("fs", &disp.display().to_string());
        throw_code(scope, &msg, &msg);
        return;
    }
    let mut bytes = Vec::new();
    if let Err(e) = f.read_to_end(&mut bytes) {
        throw_fs(scope, "read", &disp, &e);
        return;
    }
    let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
    let ab = v8::ArrayBuffer::with_backing_store(scope, &store);
    rv.set(ab.into());
}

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
    let mut f = match std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&disp)
    {
        Ok(f) => f,
        Err(e) => {
            throw_fs(scope, "open", &disp, &e);
            return;
        }
    };
    if !same_file(&f, &real) {
        let msg = j.denied("fs", &disp.display().to_string());
        throw_code(scope, &msg, &msg);
        return;
    }
    match f.set_len(0).and_then(|_| f.write_all(&data)) {
        Ok(_) => {}
        Err(e) => throw_fs(scope, "write", &disp, &e),
    }
}

fn cb_append_file(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let Some((disp, real)) = fs_path(scope, &a) else { return };
    crate::loader::fs_changed();
    let data = raw_bytes(scope, a.get(1));
    let r = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&disp)
        .and_then(|mut f| {
            if !same_file(&f, &real) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "link changed",
                ));
            }
            f.write_all(&data)
        });
    if let Err(e) = r {
        if e.kind() == std::io::ErrorKind::PermissionDenied && e.to_string() == "link changed" {
            let msg = j.denied("fs", &disp.display().to_string());
            throw_code(scope, &msg, &msg);
        } else {
            throw_fs(scope, "open", &disp, &e);
        }
    }
}

fn cb_exists(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let p = j.resolve_path(&arg(scope, &a, 0));
    let ok = j.allow_path(&p) && p.exists();
    rv.set(v8::Boolean::new(scope, ok).into());
}

fn cb_readdir(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let Some((p, _)) = fs_path(scope, &a) else { return };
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
    let Some((p, _)) = fs_path(scope, &a) else { return };
    match std::fs::metadata(&p) {
        Ok(md) => {
            let kind = if md.is_dir() { "dir" } else { "file" };
            let mtime = md
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs_f64() * 1000.0)
                .unwrap_or(0.0);
            let s = format!(
                "{{\"size\":{},\"mode\":{},\"mtime\":{},\"type\":\"{}\"}}",
                md.len(),
                mode_of(&md),
                mtime,
                kind
            );
            rv.set(v8::String::new(scope, &s).unwrap().into());
        }
        Err(e) => throw_fs(scope, "stat", &p, &e),
    }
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
        if !force {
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
        st2.forget(id);
        watches().lock().map(|mut m| m.remove(&id)).ok();
        st2.closed();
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
    if st.get(id).is_some() {
        if on {
            st.opened();
        } else {
            st.closed();
        }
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
    let base = if only.is_some() {
        dir.clone()
    } else {
        dir.clone()
    };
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
    let seq = j.timer_seq.get();
    j.timer_seq.set(seq + 1);
    j.timers.borrow_mut().push(crate::host::Timer {
        deadline: j.now_ms() + delay,
        seq,
        id,
        repeat,
        interval: delay,
    });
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
    if !(j.allow_host(&host) || j.allow_host(&hostport)) {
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
fn private_addr(ip: &std::net::IpAddr) -> bool {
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

fn b64(bytes: &[u8]) -> String {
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

/// The writer half: one thread per socket draining the command channel. It
/// owns a duplicate handle, so a blocked `write_all` (peer not reading) parks
/// this thread and not the event loop.
fn spawn_writer(mut s: TcpStream, rx: mpsc::Receiver<SockCmd>) {
    std::thread::spawn(move || {
        while let Ok(cmd) = rx.recv() {
            match cmd {
                SockCmd::Data(d) => {
                    if s.write_all(&d).is_err() {
                        break;
                    }
                }
                SockCmd::End => {
                    let _ = s.shutdown(std::net::Shutdown::Write);
                }
                SockCmd::Close => {
                    let _ = s.shutdown(std::net::Shutdown::Both);
                    break;
                }
            }
        }
    });
}

/// The reader half. EOF is 'end' then 'close'; a read error is 'error' then
/// 'close'. The live count is decremented in exactly one place per socket —
/// here, for every socket that got this far — so it cannot drift.
fn spawn_reader(st: Arc<NetState>, id: u32, mut s: TcpStream) {
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match s.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => st.push(id, "data", buf[..n].to_vec()),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    st.push(id, "error", format!("read {}: {}", e.kind(), e).into_bytes());
                    break;
                }
            }
        }
        st.push(id, "end", Vec::new());
        st.push(id, "close", Vec::new());
        st.forget(id);
        st.closed();
    });
}

/// Hands a connected stream to the two threads. `rx` was created with the
/// socket, so anything written before the connect finished is already in it
/// and the writer drains it first. Fails only when the duplicate handle cannot
/// be made.
fn wire(
    st: &Arc<NetState>,
    id: u32,
    s: TcpStream,
    rx: mpsc::Receiver<SockCmd>,
) -> Result<(), String> {
    let w = s.try_clone().map_err(|e| e.to_string())?;
    let _ = w.set_nodelay(true);
    spawn_writer(w, rx);
    spawn_reader(st.clone(), id, s);
    Ok(())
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
        match wire(&st2, id, stream, rx) {
            Ok(_) => st2.push(id, "open", peer.into_bytes()),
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

/// `netWrite(id, latin1)` — bytes are queued for the socket's writer thread.
fn cb_net_write(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = js_str(scope, a.get(0)).parse::<u32>().unwrap_or(0);
    let data = raw_bytes(scope, a.get(1));
    if let Some(e) = job().net.get(id) {
        e.send(SockCmd::Data(data));
    }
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
    // A non-blocking listener plus a 2 ms wait is what lets `netClose` stop an
    // accept loop without a dummy connection: there is no portable way to
    // interrupt a blocking accept from another thread in std.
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
                    match wire(&st2, sid, sock, srx) {
                        Ok(_) => {
                            // 'connection' first: the JS side registers the new
                            // socket object when it sees this, and only then can
                            // the 'open' that follows find it. The peer travels
                            // with it so `remoteAddress` is already right when
                            // the connection handler runs, as it is in Node.
                            st2.push(
                                id,
                                "connection",
                                format!("{}|{}", sid, peer_s).into_bytes(),
                            );
                            st2.push(sid, "open", peer_s.into_bytes());
                        }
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

fn child_command(exe: &str, args: &[String], opts: &ChildOpts) -> std::process::Command {
    let mut cmd = std::process::Command::new(exe);
    cmd.args(args);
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
    cmd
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

/// `spawnProcess(exe, argsJson, optsJson)` — returns the id at once. 'spawn'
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
    let mut cmd = child_command(&exe, &args, &opts);
    cmd.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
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
        let mut cmd = child_command(&exe, &args, &opts);
        match cmd.output() {
            Ok(o) => serde_json::json!({
                "status": o.status.code(),
                "stdout": latin1(&o.stdout),
                "stderr": latin1(&o.stderr),
            }),
            Err(e) => serde_json::json!({
                "error": format!("spawn {}: {}", exe, e),
                "code": if e.kind() == std::io::ErrorKind::NotFound { "ENOENT" } else { "EIO" },
            }),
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
    put!(scope, obj, "platform", cb_platform);
    put!(scope, obj, "versionsJson", cb_versions);
    put!(scope, obj, "readFile", cb_read_file);
    put!(scope, obj, "writeFile", cb_write_file);
    put!(scope, obj, "appendFile", cb_append_file);
    put!(scope, obj, "exists", cb_exists);
    put!(scope, obj, "readdir", cb_readdir);
    put!(scope, obj, "stat", cb_stat);
    put!(scope, obj, "mkdir", cb_mkdir);
    put!(scope, obj, "rm", cb_rm);
    put!(scope, obj, "rename", cb_rename);
    put!(scope, obj, "hashNew", cb_hash_new);
    put!(scope, obj, "hashUpdate", cb_hash_update);
    put!(scope, obj, "hashDigest", cb_hash_digest);
    put!(scope, obj, "hashCopy", cb_hash_copy);
    put!(scope, obj, "watchStart", cb_watch_start);
    put!(scope, obj, "watchStop", cb_watch_stop);
    put!(scope, obj, "watchRef", cb_watch_ref);
    put!(scope, obj, "timerAdd", cb_timer_add);
    put!(scope, obj, "timerClear", cb_timer_clear);
    put!(scope, obj, "fetch", cb_fetch);
    put!(scope, obj, "osInfo", cb_os_info);
    put!(scope, obj, "netConnect", cb_net_connect);
    put!(scope, obj, "netConnectTls", cb_net_connect_tls);
    put!(scope, obj, "netListenTls", cb_net_listen_tls);
    put!(scope, obj, "spawnProcess", cb_spawn);
    put!(scope, obj, "spawnProcessSync", cb_spawn_sync);
    put!(scope, obj, "killProcess", cb_child_kill);
    put!(scope, obj, "netWrite", cb_net_write);
    put!(scope, obj, "netEnd", cb_net_end);
    put!(scope, obj, "netDestroy", cb_net_destroy);
    put!(scope, obj, "netListen", cb_net_listen);
    put!(scope, obj, "netClose", cb_net_close);
    put!(scope, obj, "netLookup", cb_net_lookup);
    put!(scope, obj, "netLookupSync", cb_net_lookup_sync);
    put!(scope, obj, "makeRequire", cb_make_require);
    put!(scope, obj, "cjsExports", crate::module::cb_cjs_exports);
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
    vec![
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
        v8::ExternalReference { function: cb_platform.map_fn_to() },
        v8::ExternalReference { function: cb_versions.map_fn_to() },
        v8::ExternalReference { function: cb_read_file.map_fn_to() },
        v8::ExternalReference { function: cb_write_file.map_fn_to() },
        v8::ExternalReference { function: cb_append_file.map_fn_to() },
        v8::ExternalReference { function: cb_exists.map_fn_to() },
        v8::ExternalReference { function: cb_readdir.map_fn_to() },
        v8::ExternalReference { function: cb_stat.map_fn_to() },
        v8::ExternalReference { function: cb_mkdir.map_fn_to() },
        v8::ExternalReference { function: cb_rm.map_fn_to() },
        v8::ExternalReference { function: cb_rename.map_fn_to() },
        v8::ExternalReference { function: cb_hash_new.map_fn_to() },
        v8::ExternalReference { function: cb_hash_update.map_fn_to() },
        v8::ExternalReference { function: cb_hash_digest.map_fn_to() },
        v8::ExternalReference { function: cb_hash_copy.map_fn_to() },
        v8::ExternalReference { function: cb_watch_start.map_fn_to() },
        v8::ExternalReference { function: cb_watch_stop.map_fn_to() },
        v8::ExternalReference { function: cb_watch_ref.map_fn_to() },
        v8::ExternalReference { function: cb_timer_add.map_fn_to() },
        v8::ExternalReference { function: cb_timer_clear.map_fn_to() },
        v8::ExternalReference { function: cb_fetch.map_fn_to() },
        v8::ExternalReference { function: cb_os_info.map_fn_to() },
        v8::ExternalReference { function: cb_net_connect.map_fn_to() },
        v8::ExternalReference { function: cb_net_connect_tls.map_fn_to() },
        v8::ExternalReference { function: cb_net_listen_tls.map_fn_to() },
        v8::ExternalReference { function: cb_spawn.map_fn_to() },
        v8::ExternalReference { function: cb_spawn_sync.map_fn_to() },
        v8::ExternalReference { function: cb_child_kill.map_fn_to() },
        v8::ExternalReference { function: cb_net_write.map_fn_to() },
        v8::ExternalReference { function: cb_net_end.map_fn_to() },
        v8::ExternalReference { function: cb_net_destroy.map_fn_to() },
        v8::ExternalReference { function: cb_net_listen.map_fn_to() },
        v8::ExternalReference { function: cb_net_close.map_fn_to() },
        v8::ExternalReference { function: cb_net_lookup.map_fn_to() },
        v8::ExternalReference { function: cb_net_lookup_sync.map_fn_to() },
        v8::ExternalReference { function: cb_make_require.map_fn_to() },
        v8::ExternalReference { function: crate::module::cb_cjs_exports.map_fn_to() },
    ]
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
        // `createRequire(dir).resolve(spec)` — tsconfck (in Vite) resolves a
        // tsconfig's `extends` through exactly this, so a require without
        // `.resolve` is a project that cannot load its own tsconfig.
        if let Some(rf) = v8::Function::builder(crate::module::cb_cjs_resolve)
            .data(v8::String::new(scope, &dir).unwrap().into())
            .build(scope)
        {
            if let Some(k) = v8::String::new(scope, "resolve") {
                let _ = f.set(scope, k.into(), rf.into());
            }
        }
        rv.set(f.into());
    }
}

#[allow(dead_code)]
fn _unused(j: &Job) {
    let _ = j.cwd.clone();
}
