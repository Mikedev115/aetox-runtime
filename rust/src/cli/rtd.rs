//! A host process this front door starts and talks to: one JSON object per line
//! over stdio (docs/RUN-01.md §4), and the RSS watchdog beside it.
//!
//! The front door and the host are one binary, so the host is this executable
//! started with `AETOX_RTD_MODE=host` unless `$AETOX_RTD` names another.

use super::protocol::Event;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The host binary: `$AETOX_RTD` when set, else this executable.
pub fn discover() -> Result<PathBuf, String> {
    if let Some(p) = std::env::var_os("AETOX_RTD") {
        let p = PathBuf::from(p);
        return match std::fs::metadata(&p) {
            Err(e) => Err(format!("AETOX_RTD={}: {}", p.display(), super::os_err(&e))),
            Ok(m) if m.is_dir() => Err(format!(
                "AETOX_RTD={} is a directory, not the host binary",
                p.display()
            )),
            Ok(_) => Ok(p),
        };
    }
    let exe = std::env::current_exe().map_err(|e| format!("host not found: {}", e))?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    Ok(PathBuf::from(plain_path(&exe.to_string_lossy())))
}

/// `canonicalize` answers `\\?\D:\…` on Windows, and `\\?\UNC\host\share` for
/// a share. Go handed the plain path to every join, compare and message built
/// from it, and the path helpers here split on one leading separator, which
/// turns `\\?\D:\x` into a nonexistent `\?\D:\x`. Strip the verbatim prefix;
/// a volume or device path (`\\?\Volume{…}`) keeps it, naming no plain path.
pub fn plain_path(s: &str) -> String {
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{}", rest);
    }
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        let b = rest.as_bytes();
        if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' {
            return rest.to_string();
        }
    }
    s.to_string()
}

pub struct Msg {
    pub raw: String,
    pub ev: Event,
}

pub enum HostEv {
    Line(Box<Msg>),
    /// The host's stdout reached its end; the read error, if it was not EOF.
    Eof(Option<String>),
    /// The sampler saw the cap crossed while armed generation `gen`.
    Trip(u64),
    /// The caller of the job no longer wants it (an MCP cancellation).
    Cancel,
}

pub struct Host {
    pub pid: u32,
    child: Arc<Mutex<Child>>,
    stdin: Mutex<Option<ChildStdin>>,
    pub rx: Receiver<HostEv>,
    pub tx: Sender<HostEv>,
    pub done: Arc<AtomicBool>,
    exit: Mutex<Option<String>>,
}

impl Host {
    /// Launches the host. Its stderr is ours, untouched.
    pub fn start(path: &std::path::Path) -> Result<Host, String> {
        let mut cmd = Command::new(path);
        cmd.env("AETOX_RTD_MODE", "host")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::process::CommandExt;
            // Its own process group, so a kill reaches everything it started.
            cmd.process_group(0);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("start {}: {}", path.display(), super::os_err(&e)))?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("piped stdout");
        let (tx, rx) = channel();
        let done = Arc::new(AtomicBool::new(false));
        let pid = child.id();
        {
            let tx = tx.clone();
            let done = done.clone();
            std::thread::spawn(move || read_loop(stdout, tx, done));
        }
        Ok(Host {
            pid,
            child: Arc::new(Mutex::new(child)),
            stdin: Mutex::new(stdin),
            rx,
            tx,
            done,
            exit: Mutex::new(None),
        })
    }

    /// Writes one operation line.
    pub fn send(&self, line: &str) -> std::io::Result<()> {
        let mut g = self.stdin.lock().unwrap();
        match g.as_mut() {
            Some(w) => {
                let mut b = Vec::with_capacity(line.len() + 1);
                b.extend_from_slice(line.as_bytes());
                b.push(b'\n');
                w.write_all(&b)?;
                w.flush()
            }
            None => Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "host stdin closed",
            )),
        }
    }

    /// SIGKILLs the host's whole process group.
    pub fn kill(&self) {
        kill_tree(self.pid, &self.child);
    }

    /// Reaps the host if it has exited within `d`; true when it has.
    pub fn wait_timeout(&self, d: Duration) -> bool {
        self.stdin.lock().unwrap().take();
        let until = Instant::now() + d;
        loop {
            if self.exit.lock().unwrap().is_some() {
                return true;
            }
            if let Ok(Some(st)) = self.child.lock().unwrap().try_wait() {
                *self.exit.lock().unwrap() = Some(exit_string(&st));
                return true;
            }
            if Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Reaps the host, however long that takes.
    pub fn wait(&self) {
        // Polled, not a blocking wait: a kill from another thread needs the
        // child's lock while this one waits.
        while !self.wait_timeout(Duration::from_secs(3600)) {}
    }

    /// How the host ended, "" while running or for a clean exit 0.
    pub fn exit_string(&self) -> String {
        self.exit.lock().unwrap().clone().unwrap_or_default()
    }

    /// Asks the host to shut down, then reaps it; kills it after `grace`.
    pub fn close(&self, grace: Duration) {
        let _ = self.send(&super::protocol::shutdown_op());
        let until = Instant::now() + grace;
        while !self.done.load(Ordering::SeqCst) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(2));
        }
        if !self.done.load(Ordering::SeqCst) {
            self.kill();
        }
        self.wait();
    }
}

fn read_loop(stdout: std::process::ChildStdout, tx: Sender<HostEv>, done: Arc<AtomicBool>) {
    let mut br = BufReader::with_capacity(64 * 1024, stdout);
    let mut buf = Vec::new();
    let err = loop {
        buf.clear();
        match br.read_until(b'\n', &mut buf) {
            Ok(0) => break None,
            Ok(_) => {
                let mut l = &buf[..];
                while let Some((&last, rest)) = l.split_last() {
                    if last == b'\n' || last == b'\r' {
                        l = rest;
                    } else {
                        break;
                    }
                }
                let line = String::from_utf8_lossy(l).into_owned();
                if line.trim().is_empty() {
                    continue;
                }
                match Event::parse(&line) {
                    Some(ev) => {
                        let _ = tx.send(HostEv::Line(Box::new(Msg { raw: line, ev })));
                    }
                    None => {
                        let shown: String = line.chars().take(200).collect();
                        let more = if line.chars().count() > 200 { "…" } else { "" };
                        eprintln!(
                            "aetox-rt: host wrote a non-JSON line on stdout (protocol §4 says stderr only): {}{}",
                            shown, more
                        );
                    }
                }
            }
            Err(e) => break Some(e.to_string()),
        }
    };
    done.store(true, Ordering::SeqCst);
    let _ = tx.send(HostEv::Eof(err));
}

/// Go's (*exec.ExitError).Error() spelling of how a process ended.
pub fn exit_string(st: &std::process::ExitStatus) -> String {
    if st.success() {
        return String::new();
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = st.signal() {
            let name = match sig {
                1 => "hangup".to_string(),
                2 => "interrupt".to_string(),
                6 => "aborted".to_string(),
                9 => "killed".to_string(),
                11 => "segmentation fault".to_string(),
                13 => "broken pipe".to_string(),
                15 => "terminated".to_string(),
                n => format!("signal {}", n),
            };
            return format!("signal: {}", name);
        }
    }
    match st.code() {
        #[cfg(windows)]
        Some(c) => format!("exit status {}", c as u32),
        #[cfg(not(windows))]
        Some(c) => format!("exit status {}", c),
        None => "exit status unknown".into(),
    }
}

#[cfg(unix)]
extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

/// Kills `pid`'s process group (Linux: the host was started in its own), or the
/// process alone where there is no group.
pub fn kill_tree(pid: u32, child: &Arc<Mutex<Child>>) {
    #[cfg(target_os = "linux")]
    {
        if unsafe { kill(-(pid as i32), 9) } == 0 {
            return;
        }
    }
    let _ = pid;
    let _ = child.lock().unwrap().kill();
}

/// Kills one process by pid (no handle), the group first on Linux.
#[allow(dead_code)]
pub fn kill_pid(pid: u32) {
    #[cfg(unix)]
    unsafe {
        #[cfg(target_os = "linux")]
        if kill(-(pid as i32), 9) == 0 {
            return;
        }
        kill(pid as i32, 9);
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

// ---------------------------------------------------------------- sampler

/// Reads the host's resident set every 2 ms. That is the RSS cap: cgroup v2 is
/// not delegated to this user in WSL, so the mechanism is a watchdog that kills
/// the host, never a kernel hard cap.
pub struct Sampler {
    peak: Arc<AtomicI64>,
    armed: Arc<AtomicBool>,
    tripped: Arc<AtomicBool>,
    gen: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    cap: Arc<AtomicI64>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl Sampler {
    /// Watches pid; cap is in bytes and 0 means observe only.
    pub fn start(pid: u32, cap: i64, tx: Sender<HostEv>) -> Sampler {
        Sampler::spawn(pid, cap, tx, false)
    }

    /// Watches pid only while a job is armed. A session's host sits idle for
    /// hours between calls, and nothing there is worth 500 reads a second.
    pub fn start_parked(pid: u32, tx: Sender<HostEv>) -> Sampler {
        Sampler::spawn(pid, 0, tx, true)
    }

    fn spawn(pid: u32, cap: i64, tx: Sender<HostEv>, parked: bool) -> Sampler {
        let cap = Arc::new(AtomicI64::new(cap));
        let peak = Arc::new(AtomicI64::new(0));
        let armed = Arc::new(AtomicBool::new(false));
        let tripped = Arc::new(AtomicBool::new(false));
        let gen = Arc::new(AtomicU64::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let handle = if supported() {
            let (cap, peak, armed, tripped, gen, stop) = (
                cap.clone(),
                peak.clone(),
                armed.clone(),
                tripped.clone(),
                gen.clone(),
                stop.clone(),
            );
            Some(std::thread::spawn(move || {
                let mut r = RssReader::new(pid);
                while !stop.load(Ordering::Relaxed) {
                    if parked && !armed.load(Ordering::SeqCst) {
                        std::thread::park();
                        continue;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                    let Some(rss) = r.read() else { continue };
                    peak.fetch_max(rss, Ordering::SeqCst);
                    let cap = cap.load(Ordering::SeqCst);
                    if cap > 0
                        && rss > cap
                        && armed.load(Ordering::SeqCst)
                        && !tripped.swap(true, Ordering::SeqCst)
                    {
                        let _ = tx.send(HostEv::Trip(gen.load(Ordering::SeqCst)));
                    }
                }
            }))
        } else {
            None
        };
        Sampler {
            peak,
            armed,
            tripped,
            gen,
            stop,
            cap,
            handle,
        }
    }

    /// `arm` with this job's own cap, in bytes.
    pub fn arm_with(&self, cap: i64) -> u64 {
        self.cap.store(cap, Ordering::SeqCst);
        self.arm()
    }

    /// Starts enforcing for the job about to run; returns its generation, so a
    /// trip left over from the job before is told apart.
    pub fn arm(&self) -> u64 {
        self.tripped.store(false, Ordering::SeqCst);
        let g = self.gen.fetch_add(1, Ordering::SeqCst) + 1;
        self.armed.store(true, Ordering::SeqCst);
        if let Some(h) = &self.handle {
            h.thread().unpark();
        }
        g
    }
    pub fn disarm(&self) {
        self.armed.store(false, Ordering::SeqCst);
    }
    pub fn tripped(&self) -> bool {
        self.tripped.load(Ordering::SeqCst)
    }
    /// The highest RSS seen, in bytes.
    pub fn peak(&self) -> i64 {
        self.peak.load(Ordering::SeqCst)
    }
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            h.thread().unpark();
            let _ = h.join();
        }
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        self.stop();
    }
}

fn supported() -> bool {
    cfg!(any(target_os = "linux", windows))
}

pub struct RssReader {
    #[allow(dead_code)]
    pid: u32,
    #[cfg(target_os = "linux")]
    path: String,
    #[cfg(target_os = "linux")]
    page: i64,
}

#[cfg(target_os = "linux")]
extern "C" {
    fn getpagesize() -> i32;
}

impl RssReader {
    pub fn new(pid: u32) -> RssReader {
        RssReader {
            pid,
            #[cfg(target_os = "linux")]
            path: format!("/proc/{}/statm", pid),
            #[cfg(target_os = "linux")]
            page: unsafe { getpagesize() } as i64,
        }
    }

    /// Resident bytes now.
    #[cfg(target_os = "linux")]
    pub fn read(&mut self) -> Option<i64> {
        use std::io::Read;
        let mut f = std::fs::File::open(&self.path).ok()?;
        let mut buf = [0u8; 512];
        let n = f.read(&mut buf).ok()?;
        let s = std::str::from_utf8(&buf[..n]).ok()?;
        let pages: i64 = s.split_whitespace().nth(1)?.parse().ok()?;
        Some(pages * self.page)
    }

    #[cfg(windows)]
    pub fn read(&mut self) -> Option<i64> {
        win::working_set(self.pid).map(|(ws, _)| ws as i64)
    }

    #[cfg(not(any(target_os = "linux", windows)))]
    pub fn read(&mut self) -> Option<i64> {
        None
    }
}

/// This process's own high-water resident set, in MB (VmHWM; the kernel's
/// PeakWorkingSetSize on Windows); 0 where neither exists.
pub fn self_peak_rss_mb() -> i64 {
    #[cfg(target_os = "linux")]
    {
        if let Ok(s) = std::fs::read_to_string("/proc/self/status") {
            for line in s.lines() {
                if let Some(rest) = line.strip_prefix("VmHWM:") {
                    if let Some(kb) = rest.split_whitespace().next().and_then(|v| v.parse::<i64>().ok()) {
                        return kb / 1024;
                    }
                    break;
                }
            }
        }
        0
    }
    #[cfg(windows)]
    {
        win::self_peak().map(|p| p as i64 / (1024 * 1024)).unwrap_or(0)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        0
    }
}

#[cfg(windows)]
pub mod win {
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn CloseHandle(h: isize) -> i32;
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(h: isize, c: *mut Counters, cb: u32) -> i32;
    }

    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

    /// (working set, peak working set) of one process, in bytes.
    pub fn working_set(pid: u32) -> Option<(usize, usize)> {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h == 0 {
                return None;
            }
            let mut c = Counters {
                cb: std::mem::size_of::<Counters>() as u32,
                ..Default::default()
            };
            let ok = K32GetProcessMemoryInfo(h, &mut c, c.cb);
            CloseHandle(h);
            if ok == 0 {
                return None;
            }
            Some((c.working_set_size, c.peak_working_set_size))
        }
    }

    pub fn self_peak() -> Option<usize> {
        unsafe {
            let mut c = Counters {
                cb: std::mem::size_of::<Counters>() as u32,
                ..Default::default()
            };
            if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) == 0 {
                return None;
            }
            Some(c.peak_working_set_size)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plain_path_strips_the_windows_verbatim_prefix() {
        assert_eq!(plain_path(r"\\?\D:\Aetox\aetox-runtime\bin\aetox-rt.exe"), r"D:\Aetox\aetox-runtime\bin\aetox-rt.exe");
        assert_eq!(plain_path(r"\\?\UNC\server\share\aetox-rt.exe"), r"\\server\share\aetox-rt.exe");
        assert_eq!(plain_path(r"\\?\Volume{7c6d5f9a-0d5c-4c0d-9a5e-9d2f2c0f7c11}\aetox-rt.exe"), r"\\?\Volume{7c6d5f9a-0d5c-4c0d-9a5e-9d2f2c0f7c11}\aetox-rt.exe");
        assert_eq!(plain_path("/mnt/d/aetox-runtime/bin/aetox-rt"), "/mnt/d/aetox-runtime/bin/aetox-rt");
    }
}
