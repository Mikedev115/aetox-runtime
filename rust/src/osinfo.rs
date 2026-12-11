//! The machine facts `os` reports, read from the OS itself.
//!
//! Environment variables alone cannot say how much memory is free or how many
//! cores the machine has, and a subprocess per question would cost more than
//! the job that asks. Linux reads /proc; Windows calls the two kernel entry
//! points that answer the same questions.

use serde_json::{json, Value};

pub fn info() -> Value {
    let (total, free) = memory();
    json!({
        "arch": arch(),
        "type": os_type(),
        "release": release(),
        "version": version(),
        "machine": machine(),
        "hostname": hostname(),
        "homedir": home(),
        "tmpdir": tmp(),
        "cpus": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
        "cpuModel": cpu_model(),
        "totalmem": total,
        "freemem": free,
        "uptime": uptime(),
        "loadavg": loadavg(),
        "endianness": if cfg!(target_endian = "little") { "LE" } else { "BE" },
        "username": username(),
    })
}

/// Node's arch names, not Rust's: a package that switches on 'x64' or 'arm64'
/// reads the same string here as it does under Node.
fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "ia32",
        "arm" => "arm",
        other => other,
    }
}

#[cfg(not(windows))]
fn os_type() -> &'static str {
    if cfg!(target_os = "macos") {
        "Darwin"
    } else {
        "Linux"
    }
}

#[cfg(windows)]
fn os_type() -> &'static str {
    "Windows_NT"
}

fn home() -> String {
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default()
}

fn tmp() -> String {
    std::env::var("TEMP")
        .or_else(|_| std::env::var("TMP"))
        .or_else(|_| std::env::var("TMPDIR"))
        .unwrap_or_else(|_| "/tmp".into())
}

fn username() -> String {
    std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "aetox".into())
}

#[cfg(not(windows))]
fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .unwrap_or_else(|| "localhost".into())
}

#[cfg(windows)]
fn hostname() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "localhost".into())
}

#[cfg(not(windows))]
fn release() -> String {
    std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

#[cfg(not(windows))]
fn version() -> String {
    std::fs::read_to_string("/proc/version")
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

#[cfg(not(windows))]
fn machine() -> String {
    std::env::consts::ARCH.to_string()
}

#[cfg(not(windows))]
fn cpu_model() -> String {
    std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|t| {
            t.lines()
                .find(|l| l.starts_with("model name") || l.starts_with("Hardware"))
                .and_then(|l| l.split_once(':'))
                .map(|(_, v)| v.trim().to_string())
        })
        .unwrap_or_default()
}

#[cfg(not(windows))]
fn memory() -> (u64, u64) {
    let mut total = 0;
    let mut avail = 0;
    if let Ok(text) = std::fs::read_to_string("/proc/meminfo") {
        for line in text.lines() {
            let mut it = line.split_whitespace();
            match it.next() {
                Some("MemTotal:") => total = it.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) * 1024,
                Some("MemAvailable:") => avail = it.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) * 1024,
                _ => {}
            }
        }
    }
    (total, avail)
}

#[cfg(not(windows))]
fn uptime() -> f64 {
    std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|t| t.split_whitespace().next().and_then(|v| v.parse::<f64>().ok()))
        .unwrap_or(0.0)
}

#[cfg(not(windows))]
fn loadavg() -> [f64; 3] {
    let mut out = [0.0, 0.0, 0.0];
    if let Ok(t) = std::fs::read_to_string("/proc/loadavg") {
        for (i, v) in t.split_whitespace().take(3).enumerate() {
            out[i] = v.parse().unwrap_or(0.0);
        }
    }
    out
}

// ---- Windows -------------------------------------------------------------

#[cfg(windows)]
#[repr(C)]
struct OsVersionInfoW {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform_id: u32,
    csd: [u16; 128],
}

#[cfg(windows)]
#[repr(C)]
struct MemStatusEx {
    length: u32,
    memory_load: u32,
    total_phys: u64,
    avail_phys: u64,
    total_page_file: u64,
    avail_page_file: u64,
    total_virtual: u64,
    avail_virtual: u64,
    avail_extended_virtual: u64,
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GlobalMemoryStatusEx(buffer: *mut MemStatusEx) -> i32;
    fn GetTickCount64() -> u64;
}

#[cfg(windows)]
#[link(name = "ntdll")]
extern "system" {
    fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
}

#[cfg(windows)]
fn win_version() -> (u32, u32, u32) {
    let mut info = OsVersionInfoW {
        size: std::mem::size_of::<OsVersionInfoW>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform_id: 0,
        csd: [0; 128],
    };
    // RtlGetVersion, unlike GetVersionExW, is not subject to the manifest's
    // compatibility lies: it reports the build the machine is really on.
    let status = unsafe { RtlGetVersion(&mut info) };
    if status == 0 {
        (info.major, info.minor, info.build)
    } else {
        (0, 0, 0)
    }
}

#[cfg(windows)]
fn release() -> String {
    let (a, b, c) = win_version();
    format!("{a}.{b}.{c}")
}

#[cfg(windows)]
fn version() -> String {
    release()
}

#[cfg(windows)]
fn machine() -> String {
    std::env::var("PROCESSOR_ARCHITECTURE").unwrap_or_else(|_| arch().to_string())
}

#[cfg(windows)]
fn cpu_model() -> String {
    std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_default()
}

#[cfg(windows)]
fn memory() -> (u64, u64) {
    let mut m = MemStatusEx {
        length: std::mem::size_of::<MemStatusEx>() as u32,
        memory_load: 0,
        total_phys: 0,
        avail_phys: 0,
        total_page_file: 0,
        avail_page_file: 0,
        total_virtual: 0,
        avail_virtual: 0,
        avail_extended_virtual: 0,
    };
    let ok = unsafe { GlobalMemoryStatusEx(&mut m) };
    if ok == 0 {
        (0, 0)
    } else {
        (m.total_phys, m.avail_phys)
    }
}

#[cfg(windows)]
fn uptime() -> f64 {
    unsafe { GetTickCount64() as f64 / 1000.0 }
}

#[cfg(windows)]
fn loadavg() -> [f64; 3] {
    // Windows has no load average; Node returns zeros there too.
    [0.0, 0.0, 0.0]
}

// ---- process.report -------------------------------------------------------

/// The `header` of `process.report.getReport()`, in Node's shape and from this
/// machine's own facts.
///
/// The fields are the process's (`reportVersion`, `event`, `trigger`,
/// `processId`, `cwd`, `commandLine`), the build's (`nodejsVersion`,
/// `nodeVersion`, `wordSize`, `arch`, `platform`) and the operating system's
/// (`osName`, `osRelease`, `osVersion`, `osMachine`). One more is the C
/// library's: `glibcVersionRuntime` is there when the process is linked against
/// glibc and **absent** when it is not — musl, and Windows, which has no glibc
/// at all. Node answers the same way, and the absence is load-bearing rather
/// than tidy: rollup chooses its native binding with that key
/// (`'glibcVersionRuntime' in header`), so a header that answers nothing makes
/// it load the musl build on a glibc machine, where it cannot run.
pub fn report_header() -> Value {
    let cwd = std::env::current_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let mut h = serde_json::Map::new();
    h.insert("reportVersion".into(), json!(5));
    h.insert("event".into(), json!("JavaScript API"));
    h.insert("trigger".into(), json!("GetReport"));
    h.insert("filename".into(), Value::Null);
    h.insert("processId".into(), json!(std::process::id()));
    h.insert("threadId".into(), json!(0));
    h.insert("cwd".into(), json!(cwd));
    h.insert(
        "commandLine".into(),
        json!(std::env::args().collect::<Vec<String>>()),
    );
    // `process.version` answers v22.22.1, which is the Node API level this
    // runtime answers as. The two must not disagree: a package compares them.
    h.insert(
        "nodejsVersion".into(),
        json!(format!("v{}", crate::native::NODE_VERSION)),
    );
    // The runtime's own release, which is not that number: `aetox-rt --version`
    // prints this one.
    h.insert("nodeVersion".into(), json!(env!("CARGO_PKG_VERSION")));
    h.insert("wordSize".into(), json!(std::mem::size_of::<usize>() * 8));
    h.insert("arch".into(), json!(arch()));
    h.insert("platform".into(), json!(crate::native::PLATFORM));
    h.insert("osName".into(), json!(os_type()));
    h.insert("osRelease".into(), json!(release()));
    h.insert("osVersion".into(), json!(version()));
    h.insert("osMachine".into(), json!(machine()));
    if let Some(v) = glibc_version() {
        h.insert("glibcVersionRuntime".into(), json!(v));
    }
    Value::Object(h)
}

/// The glibc the process is linked against, as `gnu_get_libc_version` spells it
/// ("2.43"), or nothing where there is no glibc to ask: a musl build has no
/// such symbol, and Windows has no such library. Nothing is assumed from the
/// target name that the C library does not itself answer.
#[cfg(all(unix, target_env = "gnu"))]
fn glibc_version() -> Option<String> {
    extern "C" {
        fn gnu_get_libc_version() -> *const std::os::raw::c_char;
    }
    // SAFETY: the call returns a pointer to a NUL-terminated string the C
    // library owns for the life of the process, and never null on glibc.
    let p = unsafe { gnu_get_libc_version() };
    if p.is_null() {
        return None;
    }
    let s = unsafe { std::ffi::CStr::from_ptr(p) }
        .to_string_lossy()
        .into_owned();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

#[cfg(not(all(unix, target_env = "gnu")))]
fn glibc_version() -> Option<String> {
    None
}
