//! A process inside an AppContainer that this process holds itself: pipes, a
//! job object with a memory and a process limit, and grants that end with the
//! container. `sandbox-exec` beside it is for a command somebody else starts.
//!
//! The job object is made with "kill on close", so nothing in it outlives this
//! process, however this process ends. A grant does outlive a killed parent: an
//! ACE for a capability that no later container holds stays on the folder.

use super::*;
use std::fs::File;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

const PROC_THREAD_ATTRIBUTE_HANDLE_LIST: usize = 0x0002_0002;
const PROC_THREAD_ATTRIBUTE_JOB_LIST: usize = 0x0002_000D;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const HANDLE_FLAG_INHERIT: u32 = 1;
const SE_GROUP_ENABLED: u32 = 4;
const JOB_EXTENDED_LIMIT: u32 = 9;
const JOB_BASIC_ACCOUNTING: u32 = 1;
const JOB_LIMIT_ACTIVE_PROCESS: u32 = 0x0000_0008;
const JOB_LIMIT_JOB_MEMORY: u32 = 0x0000_0200;
const JOB_LIMIT_DIE_ON_UNHANDLED: u32 = 0x0000_0400;
const JOB_LIMIT_KILL_ON_CLOSE: u32 = 0x0000_2000;
/// Every AppContainer, whatever its name ("ALL APPLICATION PACKAGES").
const ALL_CONTAINERS: &str = "S-1-15-2-1";

#[repr(C)]
#[derive(Default)]
struct JobLimits {
    process_time: i64,
    job_time: i64,
    flags: u32,
    min_working_set: usize,
    max_working_set: usize,
    active_processes: u32,
    affinity: usize,
    priority: u32,
    scheduling: u32,
    io: [u64; 6],
    process_memory: usize,
    job_memory: usize,
    peak_process_memory: usize,
    peak_job_memory: usize,
}

#[repr(C)]
#[derive(Default)]
struct JobAccounting {
    user: i64,
    kernel: i64,
    period_user: i64,
    period_kernel: i64,
    page_faults: u32,
    processes: u32,
    active: u32,
    terminated: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn CreatePipe(read: *mut Handle, write: *mut Handle, attrs: *const c_void, size: u32) -> i32;
    fn SetHandleInformation(handle: Handle, mask: u32, flags: u32) -> i32;
    fn CreateJobObjectW(attrs: *const c_void, name: *const u16) -> Handle;
    fn SetInformationJobObject(job: Handle, class: u32, info: *const c_void, size: u32) -> i32;
    fn QueryInformationJobObject(job: Handle, class: u32, info: *mut c_void, size: u32, got: *mut u32) -> i32;
    fn TerminateJobObject(job: Handle, code: u32) -> i32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
}

#[link(name = "advapi32")]
extern "system" {
    fn ConvertStringSidToSidW(text: *const u16, sid: *mut Psid) -> i32;
}

fn last(what: &str) -> String {
    format!("{}: {}", what, std::io::Error::last_os_error())
}

/// Lets every container read `dir` and what is made in it later. For a folder
/// of ours that is still empty; it is not undone.
pub fn open_to_containers(dir: &Path) -> Result<(), String> {
    let mut sid: Psid = null_mut();
    if unsafe { ConvertStringSidToSidW(wide(ALL_CONTAINERS).as_ptr(), &mut sid) } == 0 {
        return Err(last("ConvertStringSidToSidW"));
    }
    let r = grant(&dir.to_string_lossy(), RX, sid);
    unsafe { LocalFree(sid) };
    // The old ACL is dropped, not restored.
    r.map(|r| unsafe {
        LocalFree(r.sd);
    })
}

pub struct Limits {
    pub memory: u64,
    pub processes: u32,
}

/// Folders of the person that every container of one session may use. The ACE
/// names a capability, not a container: each job has a container of its own,
/// and rewriting the ACL of a project for every job would cost seconds.
pub struct Grants {
    sid: Psid,
    restores: Vec<Restore>,
}

impl Grants {
    pub fn new(name: &str) -> Result<Grants, String> {
        // How Windows derives the SID of a capability from its name.
        let name: Vec<u8> = name.to_uppercase().encode_utf16().flat_map(u16::to_le_bytes).collect();
        let hash = ring::digest::digest(&ring::digest::SHA256, &name);
        let mut text = String::from("S-1-15-3-1024");
        for w in hash.as_ref().chunks(4) {
            text.push_str(&format!("-{}", u32::from_le_bytes([w[0], w[1], w[2], w[3]])));
        }
        let mut sid: Psid = null_mut();
        if unsafe { ConvertStringSidToSidW(wide(&text).as_ptr(), &mut sid) } == 0 {
            return Err(last("ConvertStringSidToSidW"));
        }
        Ok(Grants { sid, restores: Vec::new() })
    }

    /// Read and write below `dir`, until this is dropped.
    pub fn allow(&mut self, dir: &str) -> Result<(), String> {
        let r = grant(dir, MODIFY, self.sid)?;
        self.restores.push(r);
        Ok(())
    }
}

impl Drop for Grants {
    fn drop(&mut self) {
        for r in self.restores.iter_mut().rev() {
            r.undo();
        }
        unsafe { LocalFree(self.sid) };
    }
}

#[repr(C)]
struct SidAndAttributes {
    sid: Psid,
    attributes: u32,
}

/// One container, with its own identity and its own profile folder.
pub struct Container(Cleanup);

impl Container {
    pub fn new(name: &str) -> Result<Container, String> {
        let name = wide(name);
        let sid = profile_sid(&name)?;
        Ok(Container(Cleanup { name, sid, restores: Vec::new() }))
    }

    /// Read and write below a folder that is deleted before the container ends,
    /// so there is no ACL to put back.
    pub fn allow_scratch(&self, dir: &Path) -> Result<(), String> {
        let r = grant(&dir.to_string_lossy(), MODIFY, self.0.sid)?;
        unsafe { LocalFree(r.sd) };
        Ok(())
    }

    pub fn spawn(&self, argv: &[String], dir: &Path, env: &[String], limits: &Limits, grants: &Grants) -> Result<Contained, String> {
        let job = job_object(limits)?;
        let (child_in, ours_in) = pipe(false)?;
        let (ours_out, child_out) = pipe(true)?;
        let (ours_err, child_err) = pipe(true)?;
        // The only capability is our own and opens the granted folders; none
        // of Windows' is here, so there is no network.
        let any = !grants.restores.is_empty();
        let mut held = [SidAndAttributes { sid: grants.sid, attributes: SE_GROUP_ENABLED }];
        let caps = SecurityCapabilities {
            sid: self.0.sid,
            // Windows refuses a pointer to a list of none.
            capabilities: if any { held.as_mut_ptr() as *mut c_void } else { null_mut() },
            count: u32::from(any),
            reserved: 0,
        };
        // Only these three are inherited: a second process started meanwhile
        // must not hold this one's pipes open, or read them.
        let handles: [Handle; 3] = [child_in.as_raw_handle(), child_out.as_raw_handle(), child_err.as_raw_handle()];
        let jobs: [Handle; 1] = [job.as_raw_handle()];
        let mut list = Attributes::new(3)?;
        list.set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &caps)?;
        list.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles)?;
        list.set(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)?;
        let mut si: StartupInfoEx = unsafe { std::mem::zeroed() };
        si.info.cb = std::mem::size_of::<StartupInfoEx>() as u32;
        si.info.flags = STARTF_USESTDHANDLES;
        si.info.std_input = handles[0];
        si.info.std_output = handles[1];
        si.info.std_error = handles[2];
        si.attribute_list = list.ptr();
        let mut pi: ProcessInformation = unsafe { std::mem::zeroed() };
        let exe = wide(&argv[0]);
        let mut cmdline = command_line(argv);
        let cwd = wide(&plain_path(dir));
        let env = env_block(env);
        let ok = unsafe {
            CreateProcessW(
                exe.as_ptr(),
                cmdline.as_mut_ptr(),
                null(),
                null(),
                1,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW,
                env.as_ptr() as *const c_void,
                cwd.as_ptr(),
                &mut si,
                &mut pi,
            )
        };
        if ok == 0 {
            return Err(last(&format!("CreateProcessW {}", argv[0])));
        }
        unsafe { CloseHandle(pi.thread as isize) };
        Ok(Contained {
            process: unsafe { OwnedHandle::from_raw_handle(pi.process) },
            job,
            stdin: Some(File::from(ours_in)),
            stdout: Some(File::from(ours_out)),
            stderr: Some(File::from(ours_err)),
        })
    }
}

// A SID and an ACL are plain memory from LocalAlloc, bound to no thread. A
// `Grants` is only read after its folders are allowed.
unsafe impl Send for Grants {}
unsafe impl Sync for Grants {}
unsafe impl Send for Container {}

/// Deletes the profile of a container whose parent was killed before it could.
pub fn forget(name: &str) {
    unsafe { DeleteAppContainerProfile(wide(name).as_ptr()) };
}

pub fn alive(pid: u32) -> bool {
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const ERROR_INVALID_PARAMETER: i32 = 87;
    let h = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
    if h == 0 {
        // Refused is alive; only an unknown number is dead.
        return std::io::Error::last_os_error().raw_os_error() != Some(ERROR_INVALID_PARAMETER);
    }
    let h = unsafe { OwnedHandle::from_raw_handle(h as Handle) };
    unsafe { WaitForSingleObject(h.as_raw_handle(), 0) != 0 }
}

pub struct Contained {
    process: OwnedHandle,
    job: OwnedHandle,
    pub stdin: Option<File>,
    pub stdout: Option<File>,
    pub stderr: Option<File>,
}

pub struct Usage {
    /// The most memory the job had committed at once, in bytes.
    pub peak: u64,
    pub cpu_ms: u64,
}

impl Contained {
    /// The exit code, or None when it is still running after `ms`.
    pub fn wait(&self, ms: u32) -> Option<i32> {
        if unsafe { WaitForSingleObject(self.process.as_raw_handle(), ms) } != 0 {
            return None;
        }
        let mut code = 0u32;
        unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &mut code) };
        Some(code as i32)
    }

    /// Ends the process and everything it started.
    pub fn kill(&self) {
        unsafe { TerminateJobObject(self.job.as_raw_handle(), 1) };
        unsafe { WaitForSingleObject(self.process.as_raw_handle(), 5000) };
    }

    pub fn usage(&self) -> Usage {
        let (mut l, mut a) = (JobLimits::default(), JobAccounting::default());
        let job = self.job.as_raw_handle();
        unsafe {
            QueryInformationJobObject(job, JOB_EXTENDED_LIMIT, &mut l as *mut _ as *mut c_void, std::mem::size_of::<JobLimits>() as u32, null_mut());
            QueryInformationJobObject(job, JOB_BASIC_ACCOUNTING, &mut a as *mut _ as *mut c_void, std::mem::size_of::<JobAccounting>() as u32, null_mut());
        }
        Usage { peak: l.peak_job_memory as u64, cpu_ms: ((a.user + a.kernel) / 10_000) as u64 }
    }
}

fn job_object(limits: &Limits) -> Result<OwnedHandle, String> {
    let h = unsafe { CreateJobObjectW(null(), null()) };
    if h.is_null() {
        return Err(last("CreateJobObjectW"));
    }
    let job = unsafe { OwnedHandle::from_raw_handle(h) };
    let info = JobLimits {
        flags: JOB_LIMIT_ACTIVE_PROCESS | JOB_LIMIT_JOB_MEMORY | JOB_LIMIT_DIE_ON_UNHANDLED | JOB_LIMIT_KILL_ON_CLOSE,
        active_processes: limits.processes,
        job_memory: limits.memory as usize,
        ..Default::default()
    };
    let ok = unsafe {
        SetInformationJobObject(h, JOB_EXTENDED_LIMIT, &info as *const _ as *const c_void, std::mem::size_of::<JobLimits>() as u32)
    };
    if ok == 0 {
        return Err(last("SetInformationJobObject"));
    }
    Ok(job)
}

/// (read end, write end). The end the child gets is inheritable, ours is not.
fn pipe(child_writes: bool) -> Result<(OwnedHandle, OwnedHandle), String> {
    let (mut r, mut w): (Handle, Handle) = (null_mut(), null_mut());
    if unsafe { CreatePipe(&mut r, &mut w, null(), 0) } == 0 {
        return Err(last("CreatePipe"));
    }
    let (r, w) = unsafe { (OwnedHandle::from_raw_handle(r), OwnedHandle::from_raw_handle(w)) };
    let child = if child_writes { &w } else { &r };
    if unsafe { SetHandleInformation(child.as_raw_handle(), HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
        return Err(last("SetHandleInformation"));
    }
    Ok((r, w))
}

struct Attributes(Vec<usize>);

impl Attributes {
    fn new(count: u32) -> Result<Attributes, String> {
        let mut size = 0usize;
        unsafe { InitializeProcThreadAttributeList(null_mut(), count, 0, &mut size) };
        let mut a = Attributes(vec![0; size.div_ceil(std::mem::size_of::<usize>())]);
        if size == 0 || unsafe { InitializeProcThreadAttributeList(a.0.as_mut_ptr() as *mut c_void, count, 0, &mut size) } == 0 {
            a.0.clear();
            return Err(last("InitializeProcThreadAttributeList"));
        }
        Ok(a)
    }
    fn ptr(&mut self) -> *mut c_void {
        self.0.as_mut_ptr() as *mut c_void
    }
    /// `value` must live until the process is made.
    fn set<T>(&mut self, attribute: usize, value: &T) -> Result<(), String> {
        let ok = unsafe {
            UpdateProcThreadAttribute(self.ptr(), 0, attribute, value as *const T as *const c_void, std::mem::size_of::<T>(), null_mut(), null_mut())
        };
        if ok == 0 { Err(last("UpdateProcThreadAttribute")) } else { Ok(()) }
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        if !self.0.is_empty() {
            unsafe { DeleteProcThreadAttributeList(self.ptr()) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_that_ended_is_dead_and_this_one_is_not() {
        assert!(alive(std::process::id()));
        let mut c = std::process::Command::new("cmd").args(["/c", "exit"]).spawn().unwrap();
        c.wait().unwrap();
        // The handle in `c` keeps the number from being given to another.
        assert!(!alive(c.id()));
    }
}
