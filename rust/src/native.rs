//! The `globalThis.__aetox` native bridge. Every function here enforces the
//! job's permissions; nothing reaches the OS before a grant is checked.

use crate::host::{job, js_str, real_path, throw_code, Job};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};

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
    let Some(real) = real_path(&disp) else {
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
            throw_code(
                scope,
                "error",
                &format!("ENOENT: no such file or directory, open '{}' ({})", disp.display(), e.kind()),
            );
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
        throw_code(scope, "error", &format!("EIO: {} '{}'", e.kind(), disp.display()));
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
    let data = raw_bytes(scope, a.get(1));
    let mut f = match std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&disp)
    {
        Ok(f) => f,
        Err(e) => {
            throw_code(
                scope,
                "error",
                &format!("ENOENT: no such file or directory, open '{}' ({})", disp.display(), e.kind()),
            );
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
        Err(e) => throw_code(
            scope,
            "error",
            &format!("ENOENT: no such file or directory, open '{}' ({})", disp.display(), e.kind()),
        ),
    }
}

fn cb_append_file(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let Some((disp, real)) = fs_path(scope, &a) else { return };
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
        let msg = format!("{} ({})", j.denied("fs", &disp.display().to_string()), e);
        throw_code(scope, "error", &msg);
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
        Err(e) => throw_code(scope, "error", &format!("ENOENT: {} '{}'", e.kind(), p.display())),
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
        Err(e) => throw_code(scope, "error", &format!("ENOENT: {} '{}'", e.kind(), p.display())),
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
    let recursive = js_str(scope, a.get(1)) == "true";
    let r = if recursive {
        std::fs::create_dir_all(&p)
    } else {
        std::fs::create_dir(&p)
    };
    if let Err(e) = r {
        throw_code(scope, "error", &format!("ENOENT: {} '{}'", e.kind(), p.display()));
    }
}

fn cb_rm(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let Some((p, _)) = fs_path(scope, &a) else { return };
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
            throw_code(scope, "error", &format!("ENOENT: {} '{}'", e.kind(), p.display()));
        }
    }
}

fn cb_rename(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let Some((from, _)) = fs_path(scope, &a) else { return };
    let j = job();
    let to = j.resolve_path(&arg(scope, &a, 1));
    if !j.allow_path(&to) {
        let msg = j.denied("fs", &to.display().to_string());
        throw_code(scope, &msg, &msg);
        return;
    }
    if let Err(e) = std::fs::rename(&from, &to) {
        throw_code(scope, "error", &format!("ENOENT: {}", e));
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
    if scheme != "http" {
        throw_code(
            scope,
            "error",
            &format!("AetoxUnsupported: the fetch grant for {} only covers http", host),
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
    match http_request(&method, &addr, &hostport, &path, &headers_json, &body) {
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
    hostport: &str,
    path: &str,
    headers_json: &str,
    body: &str,
) -> Result<String, String> {
    let mut stream = TcpStream::connect_timeout(addr, std::time::Duration::from_secs(10))
        .map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .ok();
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
    put!(scope, obj, "timerAdd", cb_timer_add);
    put!(scope, obj, "timerClear", cb_timer_clear);
    put!(scope, obj, "fetch", cb_fetch);
    put!(scope, obj, "cjsExports", crate::module::cb_cjs_exports);
    let _ = global.set(scope, v8::String::new(scope, "__aetox").unwrap().into(), obj.into());
}

#[allow(dead_code)]
fn _unused(j: &Job) {
    let _ = j.cwd.clone();
}
