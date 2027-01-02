//! The Windows boundary for what a job starts: an AppContainer.
//!
//! A container gets nothing from the caller's own token: a file the caller
//! owns is unreadable to it unless the container's SID is on the object's
//! DACL (`docs/notes/2026-12-11-S3-appcontainer.md` §2-§3). `wrap` builds a
//! self-exec shim — the binary is spawned again with the hidden `sandbox-exec`
//! verb and a JSON spec — so a script keeps the one argv the parent already
//! knows how to kill, and its stdio is inherited through the shim. The shim
//! creates or opens the profile the spec names, adds one ACE per granted root
//! (MODIFY for a write grant, RX for a read grant), launches the command in
//! the container with zero capabilities, waits, restores every DACL and
//! deletes the profile.
//!
//! The network is not granted. An AppContainer reaches the network only
//! through the internetClient capability, and this runtime never hands it
//! out: `AETOX_SANDBOX_NET=1` says so once and the command runs without one.

use std::ffi::c_void;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::Once;

use super::sandbox::Options;

pub mod spawn;

type Handle = *mut c_void;
type Psid = *mut c_void;

const STARTF_USESTDHANDLES: u32 = 0x0000_0100;
const EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
const CREATE_UNICODE_ENVIRONMENT: u32 = 0x0000_0400;
const STD_INPUT: u32 = 0xFFFF_FFF6;
const STD_OUTPUT: u32 = 0xFFFF_FFF5;
const STD_ERROR: u32 = 0xFFFF_FFF4;
const PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES: usize = 0x0002_0009;
const SE_FILE_OBJECT: u32 = 1;
const ERROR_ACCESS_DENIED: u32 = 5;
const DACL_SECURITY_INFORMATION: u32 = 0x0000_0004;
const GRANT_ACCESS: u32 = 1;
const SUB_CONTAINERS_AND_OBJECTS_INHERIT: u32 = 3;
const TRUSTEE_IS_SID: u32 = 0;
const TRUSTEE_IS_UNKNOWN: u32 = 0;
const FILE_GENERIC_READ: u32 = 0x0012_0089;
const FILE_GENERIC_WRITE: u32 = 0x0012_0116;
const FILE_GENERIC_EXECUTE: u32 = 0x0012_00A0;
const FILE_DELETE: u32 = 0x0001_0000;
const MODIFY: u32 = FILE_GENERIC_READ | FILE_GENERIC_WRITE | FILE_GENERIC_EXECUTE | FILE_DELETE;
const RX: u32 = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;
const HR_ALREADY_EXISTS: i32 = 0x8007_00B7u32 as i32;
const INFINITE: u32 = 0xFFFF_FFFF;

#[repr(C)]
struct TrusteeW {
    multiple_trustee: *mut c_void,
    multiple_trustee_operation: u32,
    trustee_form: u32,
    trustee_type: u32,
    name: *mut u16,
}

#[repr(C)]
struct ExplicitAccessW {
    permissions: u32,
    mode: u32,
    inheritance: u32,
    trustee: TrusteeW,
}

#[repr(C)]
struct SecurityCapabilities {
    sid: Psid,
    capabilities: *mut c_void,
    count: u32,
    reserved: u32,
}

#[repr(C)]
struct StartupInfoW {
    cb: u32,
    reserved: *mut u16,
    desktop: *mut u16,
    title: *mut u16,
    x: u32,
    y: u32,
    x_size: u32,
    y_size: u32,
    x_chars: u32,
    y_chars: u32,
    fill: u32,
    flags: u32,
    show: u16,
    reserved2: u16,
    reserved2_ptr: *mut u8,
    std_input: Handle,
    std_output: Handle,
    std_error: Handle,
}

#[repr(C)]
struct StartupInfoEx {
    info: StartupInfoW,
    attribute_list: *mut c_void,
}

#[repr(C)]
struct ProcessInformation {
    process: Handle,
    thread: Handle,
    process_id: u32,
    thread_id: u32,
}

#[link(name = "userenv")]
extern "system" {
    fn CreateAppContainerProfile(
        name: *const u16,
        display: *const u16,
        description: *const u16,
        capabilities: *const c_void,
        capability_count: u32,
        sid: *mut Psid,
    ) -> i32;
    fn DeriveAppContainerSidFromAppContainerName(name: *const u16, sid: *mut Psid) -> i32;
    fn DeleteAppContainerProfile(name: *const u16) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    fn GetNamedSecurityInfoW(
        object: *const u16,
        object_type: u32,
        security_info: u32,
        owner: *mut Psid,
        group: *mut Psid,
        dacl: *mut *mut c_void,
        sacl: *mut *mut c_void,
        sd: *mut *mut c_void,
    ) -> u32;
    fn SetNamedSecurityInfoW(
        object: *mut u16,
        object_type: u32,
        security_info: u32,
        owner: Psid,
        group: Psid,
        dacl: *mut c_void,
        sacl: *mut c_void,
    ) -> u32;
    fn SetEntriesInAclW(
        count: u32,
        entries: *const ExplicitAccessW,
        old_acl: *mut c_void,
        new_acl: *mut *mut c_void,
    ) -> u32;
    fn FreeSid(sid: Psid) -> *mut c_void;
}

#[link(name = "kernel32")]
extern "system" {
    fn LocalFree(mem: *mut c_void) -> *mut c_void;
    fn GetStdHandle(which: u32) -> Handle;
    fn InitializeProcThreadAttributeList(
        list: *mut c_void,
        count: u32,
        flags: u32,
        size: *mut usize,
    ) -> i32;
    fn UpdateProcThreadAttribute(
        list: *mut c_void,
        flags: u32,
        attribute: usize,
        value: *const c_void,
        size: usize,
        previous: *mut c_void,
        returned: *mut usize,
    ) -> i32;
    fn DeleteProcThreadAttributeList(list: *mut c_void);
    fn CreateProcessW(
        app: *const u16,
        cmdline: *mut u16,
        process_attrs: *const c_void,
        thread_attrs: *const c_void,
        inherit: i32,
        flags: u32,
        env: *const c_void,
        cwd: *const u16,
        si: *mut StartupInfoEx,
        pi: *mut ProcessInformation,
    ) -> i32;
    fn WaitForSingleObject(handle: Handle, ms: u32) -> u32;
    fn GetExitCodeProcess(handle: Handle, code: *mut u32) -> i32;
    fn CloseHandle(handle: isize) -> i32;
    fn SearchPathW(
        path: *const u16,
        file: *const u16,
        ext: *const u16,
        length: u32,
        buffer: *mut u16,
        part: *mut *mut u16,
    ) -> u32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// `std::fs::canonicalize` answers `\\?\C:\…`; the ACL APIs want the ordinary
/// spelling, and `\\?\UNC\server` is `\\server`.
fn plain_path(p: &Path) -> String {
    let s = p.to_string_lossy().into_owned();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{}", rest)
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        s
    }
}

fn note_no_net() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        eprintln!(
            "aetox-rt install: AETOX_SANDBOX_NET=1 is not honoured on windows: an AppContainer needs the internetClient capability to reach the network, which this runtime does not grant; the script runs without network"
        );
    });
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Spec {
    profile: String,
    argv: Vec<String>,
    #[serde(default)]
    write: Vec<String>,
    #[serde(default)]
    read: Vec<String>,
    #[serde(default)]
    dir: String,
    #[serde(default)]
    env: Option<Vec<String>>,
    #[serde(default)]
    net: bool,
}

struct Restore {
    path: Vec<u16>,
    sd: *mut c_void,
    dacl: *mut c_void,
}

impl Restore {
    fn undo(&mut self) {
        if self.sd.is_null() {
            return;
        }
        let e = unsafe {
            SetNamedSecurityInfoW(
                self.path.as_mut_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                self.dacl,
                null_mut(),
            )
        };
        if e != 0 {
            eprintln!(
                "aetox-rt sandbox-exec: restoring the ACL: {}",
                std::io::Error::from_raw_os_error(e as i32)
            );
        }
        unsafe { LocalFree(self.sd) };
        self.sd = null_mut();
    }
}

struct Cleanup {
    name: Vec<u16>,
    sid: Psid,
    restores: Vec<Restore>,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        for r in self.restores.iter_mut().rev() {
            r.undo();
        }
        if !self.sid.is_null() {
            unsafe { FreeSid(self.sid) };
        }
        let hr = unsafe { DeleteAppContainerProfile(self.name.as_ptr()) };
        if hr != 0 {
            eprintln!(
                "aetox-rt sandbox-exec: DeleteAppContainerProfile 0x{:08X}",
                hr as u32
            );
        }
    }
}

fn profile_sid(name: &[u16]) -> Result<Psid, String> {
    let mut sid: Psid = null_mut();
    let hr = unsafe {
        CreateAppContainerProfile(name.as_ptr(), name.as_ptr(), name.as_ptr(), null(), 0, &mut sid)
    };
    if hr == 0 {
        return Ok(sid);
    }
    if hr == HR_ALREADY_EXISTS {
        let hr2 = unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid) };
        if hr2 == 0 {
            return Ok(sid);
        }
        return Err(format!(
            "DeriveAppContainerSidFromAppContainerName 0x{:08X}",
            hr2 as u32
        ));
    }
    Err(format!("CreateAppContainerProfile 0x{:08X}", hr as u32))
}

fn grant(path: &str, mask: u32, sid: Psid) -> Result<Restore, String> {
    add_ace(path, mask, GRANT_ACCESS, sid)
}

fn add_ace(path: &str, mask: u32, mode: u32, sid: Psid) -> Result<Restore, String> {
    let real = std::fs::canonicalize(Path::new(path))
        .map_err(|e| format!("grant {}: {}", path, e))?;
    let text = plain_path(&real);
    let mut w = wide(&text);
    let mut old_dacl: *mut c_void = null_mut();
    let mut sd: *mut c_void = null_mut();
    let e = unsafe {
        GetNamedSecurityInfoW(
            w.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut old_dacl,
            null_mut(),
            &mut sd,
        )
    };
    if e != 0 {
        return Err(format!(
            "GetNamedSecurityInfoW {}: {}",
            text,
            std::io::Error::from_raw_os_error(e as i32)
        ));
    }
    let entry = ExplicitAccessW {
        permissions: mask,
        mode,
        inheritance: SUB_CONTAINERS_AND_OBJECTS_INHERIT,
        trustee: TrusteeW {
            multiple_trustee: null_mut(),
            multiple_trustee_operation: 0,
            trustee_form: TRUSTEE_IS_SID,
            trustee_type: TRUSTEE_IS_UNKNOWN,
            name: sid as *mut u16,
        },
    };
    let mut new_dacl: *mut c_void = null_mut();
    let e = unsafe { SetEntriesInAclW(1, &entry, old_dacl, &mut new_dacl) };
    if e != 0 {
        unsafe { LocalFree(sd) };
        return Err(format!(
            "SetEntriesInAclW {}: {}",
            text,
            std::io::Error::from_raw_os_error(e as i32)
        ));
    }
    let e = unsafe {
        SetNamedSecurityInfoW(
            w.as_mut_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            new_dacl,
            null_mut(),
        )
    };
    unsafe { LocalFree(new_dacl) };
    if e != 0 {
        unsafe { LocalFree(sd) };
        if e == ERROR_ACCESS_DENIED {
            // Common after a new Windows: the disk's folders keep their old owner.
            return Err(format!(
                "{text} cannot be allowed: the sandbox lets a job into a folder by adding to its permissions, and only its owner may do that. Allow a folder below it that is yours, or make this one yours in a terminal opened as administrator: takeown /F \"{text}\""
            ));
        }
        return Err(format!(
            "SetNamedSecurityInfoW {}: {}",
            text,
            std::io::Error::from_raw_os_error(e as i32)
        ));
    }
    Ok(Restore {
        path: w,
        sd,
        dacl: old_dacl,
    })
}

fn resolve_exe(exe: &str) -> Result<Vec<u16>, String> {
    let w = wide(exe);
    let mut size = 512usize;
    loop {
        let mut buf = vec![0u16; size];
        let n = unsafe {
            SearchPathW(
                null(),
                w.as_ptr(),
                null(),
                buf.len() as u32,
                buf.as_mut_ptr(),
                null_mut(),
            )
        };
        if n == 0 {
            return Err(format!("cannot find the program: {}", exe));
        }
        if (n as usize) < buf.len() {
            buf.truncate(n as usize);
            buf.push(0);
            return Ok(buf);
        }
        size = n as usize + 1;
    }
}

/// One argument the way std::process::Command quotes it on Windows: the child
/// receives the same command line an unconfined spawn would have given it.
fn quote_arg(out: &mut Vec<u16>, arg: &str, force: bool) {
    let quote = force
        || arg.is_empty()
        || arg
            .as_bytes()
            .iter()
            .any(|b| matches!(*b, b' ' | b'\t' | b'"' | b'\n' | 0x0b));
    if !quote {
        out.extend(arg.encode_utf16());
        return;
    }
    out.push(b'"' as u16);
    let mut backslashes = 0usize;
    for c in arg.encode_utf16() {
        if c == b'\\' as u16 {
            backslashes += 1;
        } else {
            let n = if c == b'"' as u16 {
                backslashes * 2 + 1
            } else {
                backslashes
            };
            for _ in 0..n {
                out.push(b'\\' as u16);
            }
            backslashes = 0;
            out.push(c);
        }
    }
    for _ in 0..backslashes * 2 {
        out.push(b'\\' as u16);
    }
    out.push(b'"' as u16);
}

fn command_line(argv: &[String]) -> Vec<u16> {
    let mut out = Vec::new();
    quote_arg(&mut out, &argv[0], true);
    for a in &argv[1..] {
        out.push(b' ' as u16);
        quote_arg(&mut out, a, false);
    }
    out.push(0);
    out
}

fn env_block(list: &[String]) -> Vec<u16> {
    let mut map: std::collections::BTreeMap<String, (String, String)> = std::collections::BTreeMap::new();
    for kv in list {
        if let Some((k, v)) = kv.split_once('=') {
            if !k.is_empty() {
                map.insert(k.to_uppercase(), (k.to_string(), v.to_string()));
            }
        }
    }
    let mut out = Vec::new();
    for (_, (k, v)) in map {
        out.extend(format!("{}={}", k, v).encode_utf16());
        out.push(0);
    }
    out.push(0);
    out
}

fn launch(
    exe: &[u16],
    cmdline: &mut [u16],
    cwd: &[u16],
    env: Option<&[u16]>,
    sid: Psid,
) -> Result<i32, String> {
    let mut size: usize = 0;
    unsafe { InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size) };
    if size == 0 {
        return Err("InitializeProcThreadAttributeList returned no size".into());
    }
    let words = (size + std::mem::size_of::<usize>() - 1) / std::mem::size_of::<usize>();
    let mut storage = vec![0usize; words];
    let list = storage.as_mut_ptr() as *mut c_void;
    let ok = unsafe { InitializeProcThreadAttributeList(list, 1, 0, &mut size) };
    if ok == 0 {
        return Err(format!(
            "InitializeProcThreadAttributeList: {}",
            std::io::Error::last_os_error()
        ));
    }
    let caps = SecurityCapabilities {
        sid,
        capabilities: null_mut(),
        count: 0,
        reserved: 0,
    };
    let ok = unsafe {
        UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
            &caps as *const SecurityCapabilities as *const c_void,
            std::mem::size_of::<SecurityCapabilities>(),
            null_mut(),
            null_mut(),
        )
    };
    if ok == 0 {
        let e = std::io::Error::last_os_error();
        unsafe { DeleteProcThreadAttributeList(list) };
        return Err(format!("UpdateProcThreadAttribute: {}", e));
    }
    let mut si = StartupInfoEx {
        info: StartupInfoW {
            cb: std::mem::size_of::<StartupInfoEx>() as u32,
            reserved: null_mut(),
            desktop: null_mut(),
            title: null_mut(),
            x: 0,
            y: 0,
            x_size: 0,
            y_size: 0,
            x_chars: 0,
            y_chars: 0,
            fill: 0,
            flags: STARTF_USESTDHANDLES,
            show: 0,
            reserved2: 0,
            reserved2_ptr: null_mut(),
            std_input: unsafe { GetStdHandle(STD_INPUT) },
            std_output: unsafe { GetStdHandle(STD_OUTPUT) },
            std_error: unsafe { GetStdHandle(STD_ERROR) },
        },
        attribute_list: list,
    };
    let mut pi = ProcessInformation {
        process: null_mut(),
        thread: null_mut(),
        process_id: 0,
        thread_id: 0,
    };
    let mut flags = EXTENDED_STARTUPINFO_PRESENT;
    let env_ptr = if let Some(b) = env {
        flags |= CREATE_UNICODE_ENVIRONMENT;
        b.as_ptr() as *const c_void
    } else {
        null()
    };
    let ok = unsafe {
        CreateProcessW(
            exe.as_ptr(),
            cmdline.as_mut_ptr(),
            null(),
            null(),
            1,
            flags,
            env_ptr,
            cwd.as_ptr(),
            &mut si,
            &mut pi,
        )
    };
    let err = std::io::Error::last_os_error();
    unsafe { DeleteProcThreadAttributeList(list) };
    if ok == 0 {
        return Err(format!("CreateProcessW: {}", err));
    }
    unsafe { WaitForSingleObject(pi.process, INFINITE) };
    let mut code: u32 = 0;
    let got = unsafe { GetExitCodeProcess(pi.process, &mut code) };
    let err = std::io::Error::last_os_error();
    unsafe {
        CloseHandle(pi.thread as isize);
        CloseHandle(pi.process as isize);
    }
    if got == 0 {
        return Err(format!("GetExitCodeProcess: {}", err));
    }
    Ok(code as i32)
}

/// Starts a program outside any sandbox that holds no handle of this one, and does
/// not wait for it. std::process always lets a child inherit, and then it keeps
/// open the pipes of whoever started this process. Without a window.
pub(super) fn start_alone(argv: &[String], cwd: &str) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let (Some(exe), mut line, cwd) = (argv.first().map(|e| wide(e)), command_line(argv), wide(cwd)) else { return };
    // Both are plain records, and all zeros is the empty one.
    let (mut si, mut pi): (StartupInfoEx, ProcessInformation) = unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
    si.info.cb = std::mem::size_of::<StartupInfoW>() as u32;
    unsafe {
        if CreateProcessW(exe.as_ptr(), line.as_mut_ptr(), null(), null(), 0, CREATE_NO_WINDOW, null(), cwd.as_ptr(), &mut si, &mut pi) != 0 {
            CloseHandle(pi.thread as isize);
            CloseHandle(pi.process as isize);
        }
    }
}

fn run(spec: &Spec) -> Result<i32, String> {
    if spec.argv.is_empty() {
        return Err("no command in the spec".into());
    }
    let name = wide(&spec.profile);
    let sid = profile_sid(&name)?;
    let mut clean = Cleanup {
        name,
        sid,
        restores: Vec::new(),
    };
    for p in &spec.read {
        clean.restores.push(grant(p, RX, sid)?);
    }
    for p in &spec.write {
        clean.restores.push(grant(p, MODIFY, sid)?);
    }
    let exe = resolve_exe(&spec.argv[0])?;
    let mut cmdline = command_line(&spec.argv);
    let cwd = {
        let d = if spec.dir.is_empty() {
            std::env::current_dir()
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .into_owned()
        } else {
            let p = Path::new(&spec.dir);
            if p.is_absolute() {
                spec.dir.clone()
            } else {
                std::env::current_dir()
                    .map_err(|e| e.to_string())?
                    .join(p)
                    .to_string_lossy()
                    .into_owned()
            }
        };
        wide(&d)
    };
    let env_buf = spec.env.as_ref().map(|list| env_block(list));
    launch(&exe, &mut cmdline, &cwd, env_buf.as_deref(), sid)
}

/// The hidden `sandbox-exec <json>` verb: the body of `wrap`.
pub fn cmd_sandbox_exec(args: &[String]) -> i32 {
    let Some(json) = args.first() else {
        eprintln!("aetox-rt: sandbox-exec: missing the spec");
        return 2;
    };
    let spec: Spec = match serde_json::from_str(json) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("aetox-rt: sandbox-exec: invalid spec: {}", e);
            return 2;
        }
    };
    if spec.net {
        note_no_net();
    }
    match run(&spec) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("aetox-rt: sandbox-exec: {}", e);
            1
        }
    }
}

/// `[exe, "sandbox-exec", json]` — a command line the caller's existing spawn
/// code already knows how to start and kill.
pub(super) fn wrap(argv: &[String], opts: &Options) -> Result<(Vec<String>, bool), String> {
    if argv.is_empty() {
        return Err("sandbox: no command to wrap".into());
    }
    if opts.net {
        note_no_net();
    }
    let exe = std::env::current_exe().map_err(|e| format!("sandbox: current_exe: {}", e))?;
    let spec = Spec {
        profile: format!("Aetox.Runtime.Scripts.{}", std::process::id()),
        argv: argv.to_vec(),
        write: opts.write.clone(),
        read: opts.read.clone(),
        dir: opts.dir.clone(),
        env: opts.env.clone(),
        net: false,
    };
    let json = serde_json::to_string(&spec).map_err(|e| e.to_string())?;
    Ok((
        vec![
            exe.to_string_lossy().into_owned(),
            "sandbox-exec".into(),
            json,
        ],
        true,
    ))
}

/// Whether this machine can run a command inside an AppContainer: a profile,
/// its SID, and one real launch in it. A profile call alone proves nothing.
pub fn available() -> Result<(), String> {
    let name = wide(&format!("Aetox.Runtime.Probe.{}", std::process::id()));
    let sid = profile_sid(&name)?;
    let _clean = Cleanup {
        name,
        sid,
        restores: Vec::new(),
    };
    let exe = resolve_exe("cmd.exe")?;
    let mut cmdline = command_line(&[
        "cmd.exe".into(),
        "/c".into(),
        "exit".into(),
        "0".into(),
    ]);
    let sysroot = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let cwd = wide(&format!(r"{}\System32", sysroot));
    let code = launch(&exe, &mut cmdline, &cwd, None, sid)?;
    if code != 0 {
        return Err(format!("the probe inside the container exited {}", code));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting_matches_the_standard_rules() {
        let mut out = Vec::new();
        quote_arg(&mut out, "plain", false);
        assert_eq!(String::from_utf16_lossy(&out), "plain");
        let mut out = Vec::new();
        quote_arg(&mut out, "a b", false);
        assert_eq!(String::from_utf16_lossy(&out), "\"a b\"");
        let mut out = Vec::new();
        quote_arg(&mut out, "a\"b", false);
        assert_eq!(String::from_utf16_lossy(&out), "\"a\\\"b\"");
        let mut out = Vec::new();
        quote_arg(&mut out, r"a\", false);
        assert_eq!(String::from_utf16_lossy(&out), r"a\");
        let mut out = Vec::new();
        quote_arg(&mut out, "a b\\", false);
        assert_eq!(String::from_utf16_lossy(&out), "\"a b\\\\\"");
    }

    #[test]
    fn profile_lifecycle() {
        let name = wide(&format!("Aetox.Runtime.Test.{}", std::process::id()));
        let first = profile_sid(&name).expect("create");
        assert!(!first.is_null());
        unsafe { FreeSid(first) };
        let second = profile_sid(&name).expect("existing");
        assert!(!second.is_null(), "second open must find the profile");
        unsafe { FreeSid(second) };
        let hr = unsafe { DeleteAppContainerProfile(name.as_ptr()) };
        assert_eq!(hr, 0, "delete hr=0x{:08X}", hr as u32);
    }
}
