//! What the Python lane needs of Linux: a bubblewrap sandbox that this process
//! holds itself.
//!
//! - The root is empty but for the system's programs and libraries, the
//!   interpreter, its packages (all read-only) and the granted folders. Files
//!   of the job go to a file system in memory that ends with it, so nothing is
//!   left on the disk, however either process ends.
//! - Namespaces of its own: users, processes, network, IPC, host name.
//! - A seccomp filter for what namespaces do not cover: AF_VSOCK reaches the
//!   host of a virtual machine from an empty network namespace, and a session
//!   keyring is inherited.
//! - RLIMIT_DATA makes too much memory a MemoryError, as the job object does on
//!   Windows. It does not count shared memory, and it counts each process
//!   alone; `Contained::over` looks at both and says when the job has to go.
//!
//! The job is process 1 of its namespace: when it ends, the kernel ends
//! everything it started.

use super::lane::STOP;
use std::cell::{Cell, OnceCell};
use std::fs::File;
use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Sender};
use std::sync::{LazyLock, Mutex};

pub const PYTHON: &str = "python3";
pub const SANDBOX: &str = "bubblewrap";
/// Of the person's environment. Nothing else is passed on.
pub const ENV: [&str; 2] = ["LANG", "TZ"];

/// Where the job sees what is ours.
pub const BOOT: &str = "/aetox/boot.py";
pub const PYC: &str = "/aetox/pyc";
const WORK: &str = "/tmp/job";

/// Of /etc only what libraries read; the rest says things about this computer.
const ETC: [&str; 6] = ["ld.so.cache", "alternatives", "localtime", "timezone", "mime.types", "fonts"];

const RLIMIT_DATA: i32 = 2;
const RLIMIT_STACK: i32 = 3;
const RLIMIT_CORE: i32 = 4;
const F_SETFD: i32 = 2;
const POLLIN: i16 = 1;
const SIGINT: i32 = 2;
const SIGKILL: i32 = 9;
const SIGTERM: i32 = 15;
const PIDFD_SEND_SIGNAL: i64 = 424;
const PIDFD_OPEN: i64 = 434;
const CLOSE_RANGE: i64 = 436;
const CLOSE_RANGE_CLOEXEC: u32 = 4;

#[repr(C)]
struct Rlimit {
    soft: u64,
    hard: u64,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Rusage {
    user: [i64; 2],
    system: [i64; 2],
    /// The most memory of any one process, in KB.
    max_rss: i64,
    rest: [i64; 13],
}

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

extern "C" {
    fn getrlimit(what: i32, l: *mut Rlimit) -> i32;
    fn setrlimit(what: i32, l: *const Rlimit) -> i32;
    fn fcntl(fd: i32, cmd: i32, arg: i32) -> i32;
    fn syscall(n: i64, ...) -> i64;
    fn poll(fds: *mut PollFd, n: u64, ms: i32) -> i32;
    fn wait4(pid: i32, status: *mut i32, options: i32, usage: *mut Rusage) -> i32;
    fn signal(sig: i32, f: extern "C" fn(i32)) -> usize;
}

extern "C" fn on_signal(_: i32) {
    STOP.store(true, Ordering::SeqCst);
}

pub fn on_stop() {
    unsafe {
        signal(SIGINT, on_signal);
        signal(SIGTERM, on_signal);
    }
}

/// A killed lane leaves nothing here.
pub fn sweep() {}

/// The roots of this computer, and the places where a file is a door: sockets
/// in /run and /tmp, devices, /proc.
pub fn too_wide(real: &Path) -> bool {
    let home = std::env::var_os("HOME").and_then(|h| std::fs::canonicalize(h).ok());
    let whole = ["/usr", "/etc", "/var", "/root", "/boot", "/opt", "/srv", "/mnt", "/media", "/home", "/tmp", "/var/tmp"];
    let closed = ["/proc", "/sys", "/dev", "/run", "/bin", "/sbin", "/lib", "/lib64", "/aetox"];
    whole.iter().map(PathBuf::from).chain(home).any(|d| d.starts_with(real))
        // A drive of Windows under WSL, or a disk.
        || real.parent() == Some(Path::new("/mnt"))
        || closed.iter().any(|d| real.starts_with(d))
}

/// Zero is no limit.
#[derive(Clone, Copy)]
pub struct Limits {
    pub memory: u64,
    pub processes: u32,
}

/// Folders of the person that the jobs of one lane read and write.
pub struct Grants(Vec<PathBuf>);

impl Grants {
    pub fn new(_id: u64, dirs: &[PathBuf]) -> Result<Grants, String> {
        Ok(Grants(dirs.to_vec()))
    }
}

/// What has to be undone after the process has ended: nothing.
pub struct Scratch;

pub struct Start<'a> {
    pub exe: &'a Path,
    pub boot: &'a Path,
    pub args: Vec<String>,
    /// What the interpreter reads, as (here, in the sandbox).
    pub see: &'a [(PathBuf, PathBuf)],
    pub cwd: Option<&'a Path>,
    pub env: &'a [String],
    pub limits: &'a Limits,
    pub grants: &'a Grants,
}

/// The sandbox around `see`, which opens folders in the words of bwrap: a root with
/// nothing but the system in it, and a /tmp that ends with the program.
fn around(see: &[String], net: bool, cwd: &str, memory: u64, filter: i32) -> Vec<String> {
    let mut a: Vec<String> = ["--unshare-user", "--unshare-pid", "--unshare-ipc", "--unshare-uts", "--unshare-cgroup-try"]
        .iter()
        .chain(if net { &[][..] } else { &["--unshare-net"][..] })
        .chain(&["--die-with-parent", "--new-session", "--as-pid-1", "--tmpfs", "/"])
        .map(|s| s.to_string())
        .collect();
    let mut add = |x: &[&str]| a.extend(x.iter().map(|s| s.to_string()));
    add(&["--ro-bind", "/usr", "/usr"]);
    for d in ["/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32"] {
        match std::fs::read_link(d) {
            Ok(to) => add(&["--symlink", &to.to_string_lossy(), d]),
            Err(_) if Path::new(d).is_dir() => add(&["--ro-bind", d, d]),
            Err(_) => {}
        }
    }
    for f in ETC {
        let f = format!("/etc/{}", f);
        add(&["--ro-bind-try", &f, &f]);
    }
    let size = memory.to_string();
    let sized: &[&str] = if memory > 0 { &["--size", &size] } else { &[] };
    add(&["--dev", "/dev"]);
    add(sized);
    add(&["--tmpfs", "/dev/shm", "--remount-ro", "/dev", "--proc", "/proc"]);
    add(sized);
    add(&["--tmpfs", "/tmp", "--dir", WORK]);
    a.extend(see.iter().cloned());
    a.extend(["--remount-ro", "/", "--chdir", cwd, "--seccomp", &filter.to_string(), "--"].map(String::from));
    a
}

fn line(s: &Start) -> (Vec<String>, Vec<String>) {
    let mut see: Vec<String> = Vec::new();
    let mut add = |x: &[&str]| see.extend(x.iter().map(|s| s.to_string()));
    for g in &s.grants.0 {
        let g = g.to_string_lossy();
        add(&["--bind", &g, &g]);
    }
    // After the grants: a project that holds its own environment is written
    // to, but not the packages that the person's next program will import.
    for (from, to) in s.see {
        add(&["--ro-bind", &from.to_string_lossy(), &to.to_string_lossy()]);
    }
    let mut a: Vec<String> = Vec::new();
    let mut add = |x: &[&str]| a.extend(x.iter().map(|s| s.to_string()));
    // -I: no PYTHON* variables, no user packages, not the current folder.
    // -S: the boot file adds the packages, a system's own hooks stay out.
    add(&[&s.exe.to_string_lossy(), "-I", "-S", "-B", "-X", "utf8", "-X", &format!("pycache_prefix={}", PYC)]);
    add(&[&s.boot.to_string_lossy()]);
    a.extend(s.args.iter().cloned());
    (see, a)
}

type Task = Box<dyn FnOnce() + Send>;

/// Starts processes on one thread that never ends. `--die-with-parent` means
/// the thread that started it, and those that make interpreters end at once.
fn on_starter<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    static STARTER: LazyLock<Mutex<Sender<Task>>> = LazyLock::new(|| {
        let (tx, rx) = channel::<Task>();
        std::thread::spawn(move || rx.into_iter().for_each(|t| t()));
        Mutex::new(tx)
    });
    let (tx, rx) = channel();
    let task: Task = Box::new(move || {
        let _ = tx.send(f());
    });
    STARTER.lock().unwrap().send(task).map_err(|_| "the thread that starts processes ended".to_string())?;
    rx.recv().map_err(|_| "the thread that starts processes failed".to_string())
}

pub fn start(_n: u64, s: &Start) -> Result<(Contained, Scratch), String> {
    let (see, argv) = line(s);
    let mut env = s.env.to_vec();
    env.push(format!("HOME={}", WORK));
    contain(&see, false, s.cwd.unwrap_or(Path::new(WORK)), &argv, &env, s.limits, true).map(|p| (p, Scratch))
}

/// Starts `argv` in a sandbox of its own. With `piped` its streams are in the answer;
/// without, they are this process's.
pub fn contain(see: &[String], net: bool, cwd: &Path, argv: &[String], env: &[String], limits: &Limits, piped: bool) -> Result<Contained, String> {
    let bwrap = super::super::replay::look_path("bwrap")
        .ok_or("this needs bubblewrap on Linux (no bwrap on PATH); nothing is run without a boundary")?;
    let filter = filter_pipe(limits.processes)?;
    let fd = filter.as_raw_fd();
    let mut c = Command::new(bwrap);
    c.args(around(see, net, &cwd.to_string_lossy(), limits.memory, fd)).args(argv);
    // In its environment and not in its arguments, which every user can read.
    c.env_clear().envs(env.iter().filter_map(|kv| kv.split_once('=')));
    c.current_dir("/").process_group(0);
    if piped {
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    }
    let memory = limits.memory;
    let hold = move || limit_and_close(memory, fd);
    // Only system calls, as it must be between fork and exec.
    unsafe { c.pre_exec(hold) };
    let mut child = on_starter(move || {
        let r = c.spawn();
        drop(filter);
        r
    })?
    .map_err(|e| format!("cannot start bwrap: {}", e))?;
    let pid = child.id() as i32;
    let process = pidfd(pid);
    let own = |f: Option<OwnedFd>| f.map(File::from);
    let p = Contained {
        pid,
        process: process.as_ref().ok().and_then(|p| p.try_clone().ok()),
        inner: OnceCell::new(),
        done: Cell::new(None),
        limits: *limits,
        stdin: own(child.stdin.take().map(Into::into)),
        stdout: own(child.stdout.take().map(Into::into)),
        stderr: own(child.stderr.take().map(Into::into)),
    };
    // An error here drops `p`, which ends the process.
    process.map_err(|e| format!("pidfd_open: {} (Linux 5.3 or later is needed)", e))?;
    Ok(p)
}

fn limit_and_close(memory: u64, keep: i32) -> std::io::Result<()> {
    let failed = || Err(std::io::Error::last_os_error());
    unsafe {
        if memory > 0 {
            // Never above what the person's own limit allows.
            let mut data = Rlimit { soft: 0, hard: u64::MAX };
            getrlimit(RLIMIT_DATA, &mut data);
            let memory = memory.min(data.hard);
            if setrlimit(RLIMIT_DATA, &Rlimit { soft: memory, hard: memory }) != 0 {
                return failed();
            }
        }
        // One byte: also a handler that reads core dumps from a pipe is left
        // out, which it is not with none.
        setrlimit(RLIMIT_CORE, &Rlimit { soft: 1, hard: 1 });
        // A thread's stack counts as memory in full, and its size is this
        // limit at the start. The boot file gives the main thread its 8 MB.
        let mut stack = Rlimit { soft: 0, hard: 0 };
        if memory > 0 && getrlimit(RLIMIT_STACK, &mut stack) == 0 {
            stack.soft = stack.soft.min(2 << 20);
            setrlimit(RLIMIT_STACK, &stack);
        }
        // Whatever this process was itself given stays out of the sandbox.
        if syscall(CLOSE_RANGE, 3u32, u32::MAX, CLOSE_RANGE_CLOEXEC) != 0 {
            let mut files = Rlimit { soft: 0, hard: 0 };
            if getrlimit(7, &mut files) != 0 {
                return failed();
            }
            for fd in 3..files.hard.min(1 << 20) as i32 {
                fcntl(fd, F_SETFD, 1);
            }
        }
        if fcntl(keep, F_SETFD, 0) != 0 {
            return failed();
        }
    }
    Ok(())
}

fn pidfd(pid: i32) -> std::io::Result<OwnedFd> {
    let fd = unsafe { syscall(PIDFD_OPEN, pid, 0u32) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) })
}

pub struct Contained {
    /// bwrap outside the sandbox. It ends right after the job does.
    pid: i32,
    process: Option<OwnedFd>,
    /// The job itself: its number out here, and a hold on it.
    inner: OnceCell<(i32, OwnedFd)>,
    done: Cell<Option<(i32, Rusage)>>,
    limits: Limits,
    pub stdin: Option<File>,
    pub stdout: Option<File>,
    pub stderr: Option<File>,
}

pub struct Usage {
    /// The most memory a process of the job had resident, in bytes.
    pub peak: u64,
    pub cpu_ms: u64,
}

impl Contained {
    /// The exit code, or None when it is still running after `ms`.
    pub fn wait(&self, ms: u32) -> Option<i32> {
        if self.done.get().is_none() {
            if let Some(p) = &self.process {
                let mut f = PollFd { fd: p.as_raw_fd(), events: POLLIN, revents: 0 };
                if unsafe { poll(&mut f, 1, ms as i32) } < 1 {
                    return None;
                }
            }
            let (mut status, mut usage) = (0, Rusage::default());
            while unsafe { wait4(self.pid, &mut status, 0, &mut usage) } < 0 {
                if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                    break;
                }
            }
            let s = ExitStatus::from_raw(status);
            self.done.set(Some((s.code().unwrap_or_else(|| 128 + s.signal().unwrap_or(0)), usage)));
        }
        self.done.get().map(|d| d.0)
    }

    fn inner(&self) -> Option<&(i32, OwnedFd)> {
        if self.inner.get().is_none() {
            let pid = *children(self.pid).first()?;
            let fd = pidfd(pid).ok()?;
            // Still that one, and not a later process with its number.
            if children(self.pid).first() == Some(&pid) {
                let _ = self.inner.set((pid, fd));
            }
        }
        self.inner.get()
    }

    /// Ends the process and everything it started.
    pub fn kill(&self) {
        if self.done.get().is_some() {
            return;
        }
        // The job first: then bwrap still says what it used.
        if let Some((_, fd)) = self.inner() {
            unsafe { syscall(PIDFD_SEND_SIGNAL, fd.as_raw_fd(), SIGKILL, 0usize, 0u32) };
            if self.process.is_some() && self.wait(5000).is_some() {
                return;
            }
        }
        // It is not reaped yet, so the number is still its own.
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        unsafe { kill(self.pid, SIGKILL) };
        self.wait(5000);
    }

    /// What the job and all it started hold now, in bytes; shared pages are divided.
    pub fn held(&self) -> u64 {
        let Some(first) = self.inner() else { return 0 };
        let (mut all, mut i) = (vec![first.0], 0);
        while i < all.len() {
            all.extend(children(all[i]));
            i += 1;
        }
        all.iter().map(|p| kilobytes(&format!("/proc/{}/smaps_rollup", p), &["Pss:"])).sum::<u64>() << 10
    }

    /// Why the job has to be ended, for what the limits of the kernel let by.
    pub fn over(&self) -> Option<&'static str> {
        let mut all = vec![self.inner()?.0];
        if self.limits.processes > 1 {
            let mut i = 0;
            while i < all.len() {
                all.extend(children(all[i]));
                i += 1;
                if all.len() > self.limits.processes as usize {
                    return Some("processes");
                }
            }
        }
        let sum = |file: &str, keys: &[&str]| all.iter().map(|p| kilobytes(&format!("/proc/{}/{}", p, file), keys)).sum::<u64>() << 10;
        // The first is quick and counts shared pages once for each process,
        // the second divides them.
        let over = sum("status", &["RssAnon:", "RssShmem:"]) > self.limits.memory
            && sum("smaps_rollup", &["Pss_Anon:", "Pss_Shmem:"]) > self.limits.memory;
        over.then_some("memory")
    }

    pub fn usage(&self) -> Usage {
        let u = self.done.get().map(|d| d.1).unwrap_or_default();
        let ms = |t: [i64; 2]| t[0] * 1000 + t[1] / 1000;
        Usage { peak: (u.max_rss as u64) << 10, cpu_ms: (ms(u.user) + ms(u.system)) as u64 }
    }
}

impl Drop for Contained {
    fn drop(&mut self) {
        self.kill();
    }
}

/// The processes that any thread of `pid` started.
fn children(pid: i32) -> Vec<i32> {
    let Ok(tasks) = std::fs::read_dir(format!("/proc/{}/task", pid)) else { return Vec::new() };
    let read = |t: std::fs::DirEntry| std::fs::read_to_string(t.path().join("children")).unwrap_or_default();
    tasks.flatten().flat_map(|t| read(t).split_whitespace().filter_map(|n| n.parse().ok()).collect::<Vec<_>>()).collect()
}

fn kilobytes(file: &str, keys: &[&str]) -> u64 {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let of = |l: &str| l.split_whitespace().nth(1).and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
    text.lines().filter(|l| keys.iter().any(|k| l.starts_with(k))).map(of).sum()
}

// ---------------------------------------------------------------- seccomp

#[cfg(target_arch = "x86_64")]
mod nr {
    pub const ARCH: u32 = 0xC000_003E;
    pub const CLONE: u32 = 56;
    /// fork, vfork
    pub const FORK: &[u32] = &[57, 58];
    pub const SOCKET: u32 = 41;
    /// memfd_create, shmget: memory that no limit counts.
    pub const MISSING: &[u32] = &[319, 29];
    /// ptrace; keyctl, add_key, request_key; bpf, perf_event_open, userfaultfd;
    /// unshare, setns, mount, umount2, pivot_root, chroot; open_by_handle_at
    pub const DENIED: &[u32] = &[101, 250, 248, 249, 321, 298, 323, 272, 308, 165, 166, 155, 161, 304];
}

#[cfg(target_arch = "aarch64")]
mod nr {
    pub const ARCH: u32 = 0xC000_00B7;
    pub const CLONE: u32 = 220;
    pub const FORK: &[u32] = &[];
    pub const SOCKET: u32 = 198;
    pub const MISSING: &[u32] = &[279, 194];
    pub const DENIED: &[u32] = &[117, 219, 217, 218, 280, 241, 282, 97, 268, 40, 39, 41, 51, 265];
}

/// The same everywhere: io_uring_*, open_tree, move_mount, fsopen, fsconfig,
/// fsmount, fspick, mount_setattr.
const DENIED: [u32; 10] = [425, 426, 427, 428, 429, 430, 431, 432, 433, 442];
/// clone3 keeps its flags where a filter cannot read them. Without it the C
/// library calls clone.
const CLONE3: u32 = 435;
const CLONE_THREAD: u32 = 0x0001_0000;
/// Every CLONE_NEW* that clone takes.
const CLONE_NEW: u32 = 0x7E02_0000;
const EPERM: u32 = 1;
const ENOSYS: u32 = 38;
const EAFNOSUPPORT: u32 = 97;

/// A classic BPF program: (code, jump if true, jump if false, value).
fn filter(processes: u32) -> Vec<(u16, u8, u8, u32)> {
    const LOAD: u16 = 0x20;
    const EQUAL: u16 = 0x15;
    const AT_LEAST: u16 = 0x35;
    const ANY_BIT: u16 = 0x45;
    const RETURN: u16 = 0x06;
    const ALLOW: u32 = 0x7FFF_0000;
    const KILL: u32 = 0x8000_0000;
    let no = |errno: u32| (RETURN, 0, 0, 0x0005_0000 | errno);
    // struct seccomp_data: the number at 0, the architecture at 4, the low half
    // of the first argument at 16.
    let mut f = vec![(LOAD, 0, 0, 4), (EQUAL, 1, 0, nr::ARCH), (RETURN, 0, 0, KILL), (LOAD, 0, 0, 0)];
    // The second set of numbers of x86-64.
    f.extend([(AT_LEAST, 0, 1, 0x4000_0000), no(ENOSYS)]);
    let mut refuse = |n: u32, errno: u32| f.extend([(EQUAL, 0, 1, n), no(errno)]);
    nr::DENIED.iter().chain(&DENIED).for_each(|n| refuse(*n, EPERM));
    nr::MISSING.iter().chain(&[CLONE3]).for_each(|n| refuse(*n, ENOSYS));
    if processes == 1 {
        nr::FORK.iter().for_each(|n| refuse(*n, EPERM));
    }
    let mut clone = vec![(LOAD, 0, 0, 16), (ANY_BIT, 0, 1, CLONE_NEW), no(EPERM)];
    if processes == 1 {
        clone.extend([(ANY_BIT, 1, 0, CLONE_THREAD), no(EPERM)]);
    }
    clone.push((RETURN, 0, 0, ALLOW));
    f.push((EQUAL, 0, clone.len() as u8, nr::CLONE));
    f.extend(clone);
    // Unix, IPv4, IPv6 and netlink belong to the network namespace.
    f.extend([(EQUAL, 0, 6, nr::SOCKET), (LOAD, 0, 0, 16), (EQUAL, 4, 0, 1), (EQUAL, 3, 0, 2), (EQUAL, 2, 0, 10), (EQUAL, 1, 0, 16)]);
    f.push(no(EAFNOSUPPORT));
    f.push((RETURN, 0, 0, ALLOW));
    f
}

/// The filter in a pipe that bwrap reads. It is far smaller than a pipe holds.
fn filter_pipe(processes: u32) -> Result<OwnedFd, String> {
    let bytes: Vec<u8> = filter(processes)
        .into_iter()
        .flat_map(|(code, t, f, k)| [&code.to_ne_bytes()[..], &[t, f], &k.to_ne_bytes()].concat())
        .collect();
    let (r, mut w) = std::io::pipe().map_err(|e| format!("pipe: {}", e))?;
    w.write_all(&bytes).map_err(|e| format!("pipe: {}", e))?;
    Ok(r.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the filter answers, as the kernel would run it.
    fn ask(processes: u32, arch: u32, n: u32, arg: u32) -> u32 {
        let (f, mut at, mut a) = (filter(processes), 0usize, 0u32);
        loop {
            let (code, t, no, k) = f[at];
            at += 1;
            let yes = match code {
                0x20 => {
                    a = match k { 0 => n, 4 => arch, 16 => arg, _ => panic!("load {k}") };
                    continue;
                }
                0x15 => a == k,
                0x35 => a >= k,
                0x45 => a & k != 0,
                0x06 => return k,
                _ => panic!("code {code:#x}"),
            };
            at += if yes { t } else { no } as usize;
        }
    }

    #[test]
    fn the_filter_refuses_what_namespaces_let_by() {
        const ALLOW: u32 = 0x7FFF_0000;
        let one = |n, arg| ask(1, nr::ARCH, n, arg);
        assert_eq!(ask(1, 0x4000_0003, 1, 0), 0x8000_0000, "another architecture");
        assert_eq!(one(0x4000_0000 | nr::SOCKET, 40), 0x0005_0000 | ENOSYS);
        for (family, ok) in [(1, true), (2, true), (10, true), (16, true), (40, false), (38, false), (17, false)] {
            assert_eq!(one(nr::SOCKET, family) == ALLOW, ok, "socket {family}");
        }
        for n in nr::DENIED.iter().chain(&DENIED).chain(nr::MISSING).chain(&[CLONE3]).chain(nr::FORK) {
            assert_ne!(one(*n, 0), ALLOW, "{n}");
        }
        let thread = 0x003D_0F00;
        assert_eq!(one(nr::CLONE, thread), ALLOW);
        assert_eq!(one(nr::CLONE, 17), 0x0005_0000 | EPERM, "a process");
        assert_eq!(ask(3, nr::ARCH, nr::CLONE, 17), ALLOW, "a process, where they are allowed");
        assert_ne!(ask(3, nr::ARCH, nr::CLONE, 0x1000_0000 | 17), ALLOW, "a namespace");
        assert_eq!(one(0, 0), ALLOW);
    }

    #[test]
    fn the_roots_of_the_computer_are_not_granted() {
        for d in ["/", "/usr", "/home", "/tmp", "/run/user/1000", "/proc/self", "/mnt/c", "/dev"] {
            assert!(too_wide(Path::new(d)), "{d}");
        }
        assert!(too_wide(&std::fs::canonicalize(std::env::var("HOME").unwrap()).unwrap()));
        assert!(!too_wide(Path::new("/tmp/project")) && !too_wide(Path::new("/mnt/d/work/project")));
    }
}
