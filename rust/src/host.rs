//! Job state and the job lifecycle.

use crate::proto::{Deterministic, JobSpec};
use serde_json::json;
use std::io::Write;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// The script every job runs before its own: `js/prelude.js`, a separator,
/// then the node-compat prelude. Both the text and its load order are
/// `nodecompat::PRELUDE` -- one file per module under `js/node/`, which is
/// what this used to spell as a single `js/nodecompat.js`.
///
/// It is compiled in as ASCII (`build.rs`), so V8 can read it where it lies: an
/// external string, on whose text no isolate spends heap or time. As a V8 string
/// it was half of the startup snapshot, copied into every isolate restored from
/// it.
static PRELUDE: v8::OneByteConst = unsafe {
    // SAFETY: `ascii_js` wrote the file.
    v8::String::create_external_onebyte_const_unchecked(include_bytes!(concat!(
        env!("OUT_DIR"),
        "/prelude.ascii.js"
    )))
};

/// `PRELUDE` for the places that compile it, and for the external reference
/// table: a snapshot names the text by its place there.
pub fn prelude_resource() -> &'static v8::OneByteConst {
    &PRELUDE
}

#[cfg(test)]
pub fn prelude_source() -> &'static str {
    PRELUDE.as_ref()
}

/// Jobs this process has run. The second one is where the prelude's context is
/// snapshotted, so a one-file run never pays for a blob it cannot amortise.
pub static JOBS: AtomicU32 = AtomicU32::new(0);

/// What the run cost, for the accounting the floor's budget line rests on:
/// `job-total` is entry to terminal event sent, `teardown` is the isolate drop
/// that follows it. Both print once at exit under AETOX_TIMING.
pub static JOBTOTAL_NS: AtomicU64 = AtomicU64::new(0);
pub static TEARDOWN_NS: AtomicU64 = AtomicU64::new(0);
/// Jobs this process has run, a realm's second job included: `JOBS` counts the
/// isolates that were made, and a session makes one for many jobs.
pub static JOBRUNS: AtomicU64 = AtomicU64::new(0);

/// The prelude's context as a startup blob, built once and shared by every job.
/// `None` is a real answer — V8 can refuse — and a job then runs on the compile
/// path instead of failing. An `embedded-snapshot` build carries the blob the
/// build script made instead, so this one is only for the source path.
#[cfg(not(feature = "embedded-snapshot"))]
static SNAPSHOT: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();

/// The blob `--make-snapshot` wrote at build time. A one-file run has no
/// second job to amortise a blob built in the process, so without this the
/// first job always pays the prelude's compile and run.
#[cfg(feature = "embedded-snapshot")]
static EMBEDDED: &[u8] = include_bytes!("../assets/prelude.snapshot");

pub(crate) fn snapshot_bytes() -> Option<&'static [u8]> {
    // The A/B the snapshot's budget line is measured with: set AETOX_NO_SNAPSHOT
    // and every job runs the prelude from source again, on the same binary.
    if std::env::var_os("AETOX_NO_SNAPSHOT").is_some() {
        return None;
    }
    #[cfg(feature = "embedded-snapshot")]
    {
        Some(EMBEDDED)
    }
    #[cfg(not(feature = "embedded-snapshot"))]
    {
    SNAPSHOT
        .get_or_init(|| {
            let blob = crate::snapshot::create_with(
                prelude_resource(),
                crate::native::external_references(),
                crate::native::install_bridge,
            )?;
            Some(crate::snapshot::bytes(&blob))
        })
        .as_deref()
    }
}

/// Map the blob's pages ahead of the thread that is about to read them all, one
/// fault at a time.
pub fn touch_snapshot() {
    #[cfg(feature = "embedded-snapshot")]
    for page in EMBEDDED.chunks(4096) {
        std::hint::black_box(unsafe { std::ptr::read_volatile(page.as_ptr()) });
    }
}

pub enum Ev {
    Line(String),
    Done,
}

pub struct Cancel {
    pub cancelled: AtomicBool,
    pub timed_out: AtomicBool,
    /// The job is out of its heap and stops: the terminal event is
    /// `job.killed reason=heap`. Set by the near-heap-limit callback, which is
    /// the only place that knows V8 has stopped being able to grow.
    pub heap_out: AtomicBool,
    /// Near-heap-limit reports taken while the job was already told it is out of
    /// heap: room for it to reach the code that receives the sentence, then the
    /// terminate it would otherwise never get.
    pub heap_after: AtomicU32,
    /// Extra heap room the near-heap-limit callback has handed V8, in bytes.
    /// A job that has been granted a whole ceiling's worth on top of its ceiling
    /// needs more than the ceiling: that is the one that is stopped.
    pub heap_granted: AtomicUsize,
    /// The out-of-heap line has been said once already, so the event stream does
    /// not repeat it for every boundary that asks.
    pub heap_said: AtomicBool,
    pub handle: Mutex<Option<v8::IsolateHandle>>,
}

impl Cancel {
    pub fn new() -> Arc<Cancel> {
        Arc::new(Cancel {
            cancelled: AtomicBool::new(false),
            timed_out: AtomicBool::new(false),
            heap_out: AtomicBool::new(false),
            heap_granted: AtomicUsize::new(0),
            heap_after: AtomicU32::new(0),
            heap_said: AtomicBool::new(false),
            handle: Mutex::new(None),
        })
    }
    pub fn stop(&self) {
        if let Ok(h) = self.handle.lock() {
            if let Some(h) = h.as_ref() {
                h.terminate_execution();
            }
        }
    }
}

pub struct Pending {
    pub resolver: v8::Global<v8::PromiseResolver>,
    pub ns: v8::Global<v8::Value>,
    pub promise: v8::Global<v8::Promise>,
}

pub struct Timer {
    pub deadline: f64,
    pub seq: u64,
    pub id: u64,
    pub repeat: bool,
    pub interval: f64,
    /// A timer of a test's fake clock (`vi.useFakeTimers`). It never comes due
    /// by itself: the event loop skips it, and only a tick moves the clock and
    /// fires it, in `(deadline, seq)` order — which is what makes
    /// `advanceTimersByTime` the whole of its progress.
    pub fake: bool,
    /// `timer.unref()`: it fires if the job is still there, and does not keep it
    /// there. `AbortSignal.timeout` is one of these.
    pub unref: bool,
}

/// Which of a job's readers see the fake clock (`Job::fake_on`).
///
/// One virtual instant, read by as much of the job as the test asked for: a
/// `vi.useFakeTimers({toFake})` that leaves `Date` out still fakes the timers,
/// and the clock they run on is the same number.
pub const FAKE_WALL: u8 = 1;
pub const FAKE_PERF: u8 = 2;
/// A fake clock is installed at all: what `fakeTick`/`fakeNext` test, and what
/// `N.fakeNow` answers with instead of the job's real clock.
pub const FAKE_TIMERS: u8 = 4;

// ---- sockets -------------------------------------------------------------
//
// The shape Bun uses, translated to std. A socket thread does blocking IO and
// never touches V8; it pushes what happened onto a queue the JS thread owns.
// `pump()` is the only reader of that queue, so every call into JS still
// happens on the isolate thread, in the one place the event loop already was.
//
// `kind` is one of: open, data, end, close, error, listen, connection, lookup.

pub struct NetEvent {
    pub id: u32,
    pub kind: &'static str,
    pub data: Vec<u8>,
}

/// What the JS thread tells a socket's writer to do. The channel is unbounded,
/// so a write that arrives before the connect finished is queued, not lost —
/// which is exactly Node's contract for `socket.write()` before 'connect'.
pub enum SockCmd {
    Data(Vec<u8>),
    End,
    Close,
}

pub struct SockEntry {
    pub tx: Mutex<Option<mpsc::Sender<SockCmd>>>,
    /// A listener stops accepting when this is set; `netClose` sets it.
    pub stop: AtomicBool,
    /// Whether this entry's one place in the live count has been given back —
    /// by `unref()` or by its own close, whichever came first. One atomic swap
    /// decides it, so neither an `unref` and a close, nor two `unref`s, can
    /// drift the count.
    pub released: AtomicBool,
    /// What this handle is, in one phrase — `child process 12345`, a peer, a
    /// path. A job kept alive by a handle nobody can name is an evening spent
    /// guessing, which is what `sockets open: 1` on its own was.
    pub label: Mutex<String>,
    /// Optional reactor wake hook, installed when a plain TCP socket joins the
    /// shared poll loop. `send` calls it after queueing a command so the
    /// reactor wakes at once instead of waiting for its next poll return.
    /// TLS and other socket users leave it `None`; their own pump thread
    /// drains the same channel.
    pub wake: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl SockEntry {
    pub fn new() -> Arc<SockEntry> {
        Arc::new(SockEntry {
            tx: Mutex::new(None),
            stop: AtomicBool::new(false),
            released: AtomicBool::new(false),
            label: Mutex::new(String::new()),
            wake: Mutex::new(None),
        })
    }
    pub fn set_label(&self, label: &str) {
        if let Ok(mut l) = self.label.lock() {
            *l = label.to_string();
        }
    }
    pub fn label(&self) -> String {
        self.label.lock().map(|l| l.clone()).unwrap_or_default()
    }
    pub fn set_tx(&self, tx: mpsc::Sender<SockCmd>) {
        if let Ok(mut slot) = self.tx.lock() {
            *slot = Some(tx);
        }
    }
    pub fn set_wake(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        if let Ok(mut slot) = self.wake.lock() {
            *slot = Some(wake);
        }
    }
    /// A socket that is still connecting has no writer thread yet, but the
    /// channel exists from the moment the socket does, so `socket.write()`
    /// before 'connect' is queued and leaves in order — that is Node's
    /// contract, and every HTTP client depends on it.
    pub fn send(&self, cmd: SockCmd) {
        let sent = if let Ok(slot) = self.tx.lock() {
            match slot.as_ref() {
                Some(tx) => tx.send(cmd).is_ok(),
                None => false,
            }
        } else {
            false
        };
        if sent {
            let wake = self.wake.lock().ok().and_then(|w| w.clone());
            if let Some(w) = wake {
                w();
            }
        }
    }
}

/// One bound UDP socket. Unlike a TCP socket there is no writer thread and no
/// command channel: `send_to` takes `&self`, so the isolate thread writes
/// straight through the same handle the reader thread reads from, and `close`
/// is the flag alone — UDP has no shutdown to perform.
pub struct UdpEntry {
    pub sock: Arc<std::net::UdpSocket>,
    pub closed: AtomicBool,
    pub label: Mutex<String>,
}

impl UdpEntry {
    pub fn new(sock: std::net::UdpSocket) -> Arc<UdpEntry> {
        Arc::new(UdpEntry {
            sock: Arc::new(sock),
            closed: AtomicBool::new(false),
            label: Mutex::new(String::new()),
        })
    }
    pub fn set_label(&self, label: &str) {
        if let Ok(mut l) = self.label.lock() {
            *l = label.to_string();
        }
    }
    pub fn label(&self) -> String {
        self.label.lock().map(|l| l.clone()).unwrap_or_default()
    }
}

/// One HTTP/2 session, held by the queue the same way a socket is: the driver
/// thread owns the connection and the TLS state, and the JS thread only posts
/// commands into `tx` and reads events off the net queue. `stop` is what
/// `session.close()` and job end set; the driver notices it at its next turn.
pub struct H2Entry {
    pub tx: Mutex<Option<mpsc::Sender<crate::http2::H2Cmd>>>,
    pub stop: AtomicBool,
    pub released: AtomicBool,
    pub label: Mutex<String>,
}

impl H2Entry {
    pub fn new() -> Arc<H2Entry> {
        Arc::new(H2Entry {
            tx: Mutex::new(None),
            stop: AtomicBool::new(false),
            released: AtomicBool::new(false),
            label: Mutex::new(String::new()),
        })
    }
    pub fn set_label(&self, label: &str) {
        if let Ok(mut l) = self.label.lock() {
            *l = label.to_string();
        }
    }
    pub fn label(&self) -> String {
        self.label.lock().map(|l| l.clone()).unwrap_or_default()
    }
    pub fn set_tx(&self, tx: mpsc::Sender<crate::http2::H2Cmd>) {
        if let Ok(mut slot) = self.tx.lock() {
            *slot = Some(tx);
        }
    }
    pub fn send(&self, cmd: crate::http2::H2Cmd) {
        if let Ok(slot) = self.tx.lock() {
            if let Some(tx) = slot.as_ref() {
                let _ = tx.send(cmd);
            }
        }
    }
}

pub struct NetState {
    pub queue: Mutex<VecDeque<NetEvent>>,
    /// Wakes the event loop the moment an event is queued, so the 2 ms poll is
    /// a ceiling and not a latency floor.
    pub cv: Condvar,
    /// Sockets (and in-flight lookups) still open. `pump()` keeps looping while
    /// this is above zero even with no timers left.
    pub live: AtomicU64,
    pub socks: Mutex<HashMap<u32, Arc<SockEntry>>>,
    pub udp: Mutex<HashMap<u32, Arc<UdpEntry>>>,
    pub h2: Mutex<HashMap<u32, Arc<H2Entry>>>,
    next: AtomicU32,
}

impl NetState {
    fn new() -> Arc<NetState> {
        Arc::new(NetState {
            queue: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            live: AtomicU64::new(0),
            socks: Mutex::new(HashMap::new()),
            udp: Mutex::new(HashMap::new()),
            h2: Mutex::new(HashMap::new()),
            next: AtomicU32::new(0),
        })
    }
    pub fn push(&self, id: u32, kind: &'static str, data: Vec<u8>) {
        if let Ok(mut q) = self.queue.lock() {
            q.push_back(NetEvent { id, kind, data });
        }
        self.cv.notify_all();
    }
    pub fn pop(&self) -> Option<NetEvent> {
        self.queue.lock().ok().and_then(|mut q| q.pop_front())
    }
    pub fn queued(&self) -> bool {
        self.queue.lock().map(|q| !q.is_empty()).unwrap_or(false)
    }
    pub fn new_id(&self) -> u32 {
        self.next.fetch_add(1, Ordering::SeqCst) + 1
    }
    pub fn opened(&self) {
        self.live.fetch_add(1, Ordering::SeqCst);
    }
    pub fn closed(&self) {
        self.live.fetch_sub(1, Ordering::SeqCst);
        self.cv.notify_all();
    }
    pub fn live(&self) -> u64 {
        self.live.load(Ordering::SeqCst)
    }
    pub fn register(&self, id: u32, e: Arc<SockEntry>) {
        if let Ok(mut m) = self.socks.lock() {
            m.insert(id, e);
        }
    }
    pub fn get(&self, id: u32) -> Option<Arc<SockEntry>> {
        self.socks.lock().ok().and_then(|m| m.get(&id).cloned())
    }
    pub fn forget(&self, id: u32) {
        if let Ok(mut m) = self.socks.lock() {
            m.remove(&id);
        }
    }
    pub fn udp_register(&self, id: u32, e: Arc<UdpEntry>) {
        if let Ok(mut m) = self.udp.lock() {
            m.insert(id, e);
        }
    }
    pub fn udp_get(&self, id: u32) -> Option<Arc<UdpEntry>> {
        self.udp.lock().ok().and_then(|m| m.get(&id).cloned())
    }
    pub fn udp_forget(&self, id: u32) {
        if let Ok(mut m) = self.udp.lock() {
            m.remove(&id);
        }
    }
    pub fn h2_register(&self, id: u32, e: Arc<H2Entry>) {
        if let Ok(mut m) = self.h2.lock() {
            m.insert(id, e);
        }
    }
    pub fn h2_get(&self, id: u32) -> Option<Arc<H2Entry>> {
        self.h2.lock().ok().and_then(|m| m.get(&id).cloned())
    }
    pub fn h2_forget(&self, id: u32) {
        if let Ok(mut m) = self.h2.lock() {
            m.remove(&id);
        }
    }
    /// Every live handle with its label, for the wait report. A bound UDP
    /// socket is a live handle like any other, so a job kept alive by one names
    /// it here instead of hanging with no explanation.
    pub fn labels(&self) -> Vec<(u32, String)> {
        let mut out: Vec<(u32, String)> = match self.socks.lock() {
            Ok(m) => m.iter().map(|(id, e)| (*id, e.label())).collect(),
            Err(_) => Vec::new(),
        };
        if let Ok(m) = self.udp.lock() {
            out.extend(m.iter().map(|(id, e)| (*id, e.label())));
        }
        if let Ok(m) = self.h2.lock() {
            out.extend(m.iter().map(|(id, e)| (*id, e.label())));
        }
        out
    }
    /// Block on the queue for at most `ms`, returning early when an event is
    /// pushed. This is the "waker": the event loop sleeps, the socket thread
    /// calls `push`, the loop wakes with the event already in the queue.
    pub fn wait(&self, ms: u64) {
        let Ok(q) = self.queue.lock() else {
            return;
        };
        // An event that arrived between the drain and here is already the
        // reason to go round again: waiting for one that has been queued is
        // two wasted milliseconds per request, and a service round trip is
        // made of exactly this window.
        if !q.is_empty() {
            return;
        }
        let _ = self
            .cv
            .wait_timeout(q, Duration::from_millis(ms.max(1)));
    }
    /// Job end: nothing the job opened may outlive it, or a `test` run of many
    /// files in one host leaks a thread per socket.
    pub fn close_all(&self) {
        let entries: Vec<Arc<SockEntry>> = match self.socks.lock() {
            Ok(m) => m.values().cloned().collect(),
            Err(_) => Vec::new(),
        };
        for e in entries {
            e.stop.store(true, Ordering::SeqCst);
            e.send(SockCmd::Close);
        }
        let sessions: Vec<Arc<H2Entry>> = match self.h2.lock() {
            Ok(m) => m.values().cloned().collect(),
            Err(_) => Vec::new(),
        };
        for e in sessions {
            e.stop.store(true, Ordering::SeqCst);
            e.send(crate::http2::H2Cmd::Close);
        }
        self.cv.notify_all();
        for _ in 0..200 {
            if self.live() == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

// ---- asynchronous file operations -----------------------------------------
//
// The same boundary the sockets use, drawn around a call that finishes instead
// of one that stays open: the job thread issues an operation, a thread does the
// blocking work and never touches V8, and the answer comes back as an event on
// a queue only the job thread reads. `pump()` drains it in the loop, so every
// call into JS still happens on the isolate thread.
//
// What differs from a socket is the lifetime. `live` counts operations in
// flight, not open descriptors: an fd nobody touches is not a reason to keep a
// job running in Node either, while a read in flight is exactly that. The
// descriptor table below is the one thing a job owns for longer than one
// operation, and it is keyed by job id, so a number one job holds means nothing
// to another.

pub struct IoEvent {
    pub id: u32,
    pub kind: &'static str,
    pub data: Vec<u8>,
}

/// One writer for both fds: a job's isolate thread and the process's own lines
/// (a killed reason, an addon's parting message) can be written from different
/// threads, and two interleaved `write` calls on one fd would tear a chunk in
/// half. Bytes go out as they are: no line buffering, no re-encoding.
pub static RAW_WRITE_LOCK: Mutex<()> = Mutex::new(());
/// A program of a raw `run` has printed something, and it cannot be taken back.
pub static RAW_WROTE: AtomicBool = AtomicBool::new(false);

pub fn raw_write(fd: i32, bytes: &[u8]) {
    use std::io::Write;
    let _g = RAW_WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    RAW_WROTE.store(true, Ordering::SeqCst);
    if fd == 1 {
        let mut out = crate::out::stdout();
        let _ = out.write_all(bytes);
        let _ = out.flush();
    } else {
        let _ = crate::out::stderr().write_all(bytes);
    }
}

pub struct IoState {
    queue: Mutex<VecDeque<IoEvent>>,
    cv: Condvar,
    live: AtomicU64,
    next: AtomicU32,
}

impl IoState {
    fn new() -> Arc<IoState> {
        Arc::new(IoState {
            queue: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            live: AtomicU64::new(0),
            next: AtomicU32::new(0),
        })
    }
    pub fn push(&self, id: u32, kind: &'static str, data: Vec<u8>) {
        if let Ok(mut q) = self.queue.lock() {
            q.push_back(IoEvent { id, kind, data });
        }
        self.cv.notify_all();
    }
    pub fn pop(&self) -> Option<IoEvent> {
        self.queue.lock().ok().and_then(|mut q| q.pop_front())
    }
    pub fn queued(&self) -> bool {
        self.queue.lock().map(|q| !q.is_empty()).unwrap_or(false)
    }
    pub fn new_id(&self) -> u32 {
        self.next.fetch_add(1, Ordering::SeqCst) + 1
    }
    /// One operation started. A counter, not a `bool`: two reads on one fd are
    /// two reasons the loop must keep turning.
    pub fn opened(&self) {
        self.live.fetch_add(1, Ordering::SeqCst);
    }
    pub fn closed(&self) {
        self.live.fetch_sub(1, Ordering::SeqCst);
        self.cv.notify_all();
    }
    pub fn live(&self) -> u64 {
        self.live.load(Ordering::SeqCst)
    }
    /// Block until an answer is queued, at most `ms`.
    pub fn wait(&self, ms: u64) {
        let q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        // Same window as `NetState::wait`: an answer already in the queue is
        // not a reason to sleep.
        if !q.is_empty() {
            return;
        }
        let _ = self.cv.wait_timeout(q, Duration::from_millis(ms.max(1)));
    }
    /// Job end: the operations in flight are the job's threads, and one that
    /// outlives its isolate would push at a queue nobody reads. Nothing here
    /// can cancel a `read_at` already inside the kernel, so this waits for the
    /// counter the way `close_all` waits for sockets.
    pub fn close_all(&self) {
        self.cv.notify_all();
        for _ in 0..500 {
            if self.live() == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// One open descriptor, numbered the way `fs.open` numbers them. The read
/// cursor is ours: every access is positional (`pread`/`pwrite`), so two
/// operations in flight on one fd never share the handle's own cursor, and a
/// `position = null` read means "where this descriptor is now", which is a
/// number kept here.
pub struct FdEntry {
    pub file: std::fs::File,
    pub pos: Mutex<u64>,
    /// The path it was opened by, for the error messages of the operations
    /// that come after (`read` on a closed fd still names its file).
    pub path: PathBuf,
    /// Opened 'a': every write appends whatever position the caller gave.
    pub append: bool,
}

pub struct Job {
    pub id: u64,
    pub cwd: PathBuf,
    pub store: PathBuf,
    pub cwd_real: PathBuf,
    pub entry_dir: Option<PathBuf>,
    /// The file this job was started with, resolved — set by `module::execute`
    /// before the graph is loaded, because the entry's own source is not a
    /// module the table names until then. `vi.resetModules` is the only reader:
    /// it keeps that one module, since a module cannot be evaluated a second
    /// time while its first evaluation is still on the stack.
    pub entry_file: RefCell<Option<PathBuf>>,
    pub argv: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub allow_fs: Vec<PathBuf>,
    /// `--allow-fs=*` (and so `-A`): every path, with no root to compare
    /// against. Kept beside the roots rather than as one, because a root of
    /// `/` or of a drive letter is not the same statement on Windows.
    pub allow_fs_any: bool,
    pub allow_net: Vec<String>,
    pub allow_env: Vec<String>,
    pub allow_run: Vec<String>,
    /// Real paths of the granted native addons (a file or a folder), plus `*`.
    pub allow_native: Vec<PathBuf>,
    pub allow_native_any: bool,
    pub heap_max: usize,
    pub clock_base: Cell<f64>,
    pub clock: Cell<f64>,
    pub deterministic: bool,
    pub rng: Cell<u32>,
    pub cancel: Arc<Cancel>,
    pub tx: mpsc::Sender<Ev>,
    pub exit_code: Cell<Option<i32>>,
    pub heap_peak: Cell<usize>,
    pub modules: RefCell<HashMap<PathBuf, v8::Global<v8::Module>>>,
    pub cjs: RefCell<HashMap<PathBuf, v8::Global<v8::Object>>>,
    /// `require.cache`: the same modules by their file names, for the program.
    pub cjs_seen: RefCell<Option<v8::Global<v8::Object>>>,
    /// The CommonJS files running now, innermost last: who asks is a module's parent.
    pub cjs_running: RefCell<Vec<v8::Global<v8::Object>>>,
    /// `require.main`, when the program is CommonJS.
    pub cjs_main: RefCell<Option<v8::Global<v8::Object>>>,
    pub cjs_by_sid: RefCell<HashMap<u32, (PathBuf, v8::Global<v8::Value>)>>,
    /// Whether this job's module tables outlive it (a session's realm). Only
    /// such a job pays for the two fields below.
    pub keeps_realm: Cell<bool>,
    pub stamps: RefCell<HashMap<PathBuf, FileStamp>>,
    /// Paths that exist and were refused to this job, in the order asked.
    pub refused: RefCell<Vec<String>>,
    /// What this runtime could not give the job, caught by the program or not:
    /// a module it does not have, a native addon it was not allowed to load. A
    /// package that catches such an error throws one of its own instead.
    pub limits_hit: RefCell<Vec<String>>,
    /// The job reached outside itself: a connection, a program, native code.
    pub acted: Cell<bool>,
    /// The generation of the file system when the job began.
    pub fs_gen: u64,
    pub tainted: Cell<bool>,
    /// What the session's rehearsal linked, until a call imports of it.
    pub linked: RefCell<Vec<Linked>>,
    /// Package modules this job compiled from their files, to be packed when it
    /// has ended (`modcache`).
    pub compiled: RefCell<Vec<Compiled>>,
    /// The packages this call's own files imported (`ahead::remember`).
    pub imports: RefCell<Vec<crate::ahead::Import>>,
    /// This job is a session's rehearsal: it loads packages as far as linking
    /// them, from the pack, and stops when a call comes. The count is the bytes
    /// it has loaded.
    pub rehearsed: Cell<Option<usize>>,
    /// Which file a module is, by V8's hash of it: a graph asks once per import.
    pub by_hash: RefCell<HashMap<i32, PathBuf>>,
    pub pending: RefCell<Vec<Pending>>,
    pub mod_ids: RefCell<HashMap<i32, PathBuf>>,
    pub abs_by_display: RefCell<HashMap<String, PathBuf>>,
    pub next_sid: Cell<i32>,
    pub timers: RefCell<Vec<Timer>>,
    pub timer_seq: Cell<u64>,
    /// The job's virtual clock while a test holds one: the instant it stands
    /// at, in epoch milliseconds, and which readers see it (`FAKE_WALL`,
    /// `FAKE_PERF`). A `Timer` carries its own `fake` flag, so a timer armed
    /// before `vi.useFakeTimers` keeps running on the real clock. Off by
    /// default, which is the only state a job that never calls it ever sees.
    pub fake_on: Cell<u8>,
    pub fake_now: Cell<f64>,
    pub fake_base: Cell<f64>,
    pub started: Instant,
    pub compile_ms: Cell<f64>,
    pub module_count: Cell<u32>,
    /// Events delivered to JS since the loop started: sockets, file answers,
    /// worker messages, addon completions. The loop's "nothing settling"
    /// clock resets on this, because a build that is reading and transforming
    /// is making progress even while no dynamic import is settling — a report
    /// that calls that a wait is a report that cries wolf.
    pub pumped: Cell<u64>,
    pub resolve_ms: Cell<f64>,
    pub resolve_count: Cell<u32>,
    pub read_ms: Cell<f64>,
    pub load_ms: Cell<f64>,
    pub ansi_clock: Cell<f64>,
    pub isolate: Cell<*mut v8::Isolate>,
    pub net: Arc<NetState>,
    /// File operations in flight. Same queue shape as `net`, and drained in the
    /// same turn of the loop, but it is not a socket: an operation is finite,
    /// and what `live()` counts is the operations, not the descriptors.
    pub io: Arc<IoState>,
    /// Completions an addon's async work and threadsafe functions post. Same
    /// shape as `net`: a worker thread queues, the job thread drains in
    /// `pump`, and `live()` keeps the loop alive while anything is outstanding.
    pub napi: Arc<crate::napi::async_work::State>,
    /// The grants this job was started with, kept whole so a worker inherits
    /// exactly them (`worker.rs` builds the worker's spec from this).
    pub allow: crate::proto::Allow,
    /// `MessageChannel` endpoints this job drains.
    pub ports: RefCell<HashMap<u64, Arc<crate::worker::Endpoint>>>,
    /// Workers this job owns: their events are this job's to deliver.
    pub workers: RefCell<HashMap<u64, Arc<crate::worker::Handle>>>,
    /// This job's own handle when the job *is* a worker: `parentPort`.
    pub self_worker: RefCell<Option<Arc<crate::worker::Handle>>>,
    /// `cluster` sets this in a worker: every worker binds the same port and
    /// the process keeps one listening socket for it.
    pub shared_ports: Cell<bool>,
    /// Raw output mode: the program's bytes go to fd 1/2 as they are written,
    /// with no line splitting and no re-encoding, the way Node's own stdout
    /// behaves (process.html "A note on process I/O"). False under `--json`
    /// and in `--host` mode, where the event stream *is* the interface.
    pub raw: bool,
    /// The id the stdin reader thread pushes under; 0 until one is started.
    pub stdin_id: Cell<u32>,
    /// Whether reading stdin currently holds the loop open. Node's stdin is a
    /// paused stream until `resume()`, and a paused one is not a reason to keep
    /// a process alive.
    pub stdin_ref: Cell<bool>,
}

// One job per thread. A worker (`worker.rs`) is a second isolate on a second
// thread in the same process, so the pointer everything reaches through
// `job()` is per-thread: the CLI's job lives on one thread and every worker's
// on its own, and neither can see the other's.
thread_local! {
    static JOB: Cell<*mut Job> = const { Cell::new(std::ptr::null_mut()) };
}

pub fn job() -> &'static Job {
    let p = JOB.with(|c| c.get());
    assert!(!p.is_null(), "no job installed");
    unsafe { &*p }
}

/// Install this thread's job. `run_job` and a worker thread both come through
/// here; nothing else may set it.
pub fn install_job(jp: *mut Job) {
    JOB.with(|c| c.set(jp));
}

pub fn clear_job() {
    JOB.with(|c| c.set(std::ptr::null_mut()));
}

/// The isolate the running job owns, or null when none is installed. The heap
/// guard's interrupt runs on the isolate's own thread and gets a raw pointer,
/// not a scope; this is the way back to the isolate it belongs to.
pub fn current_isolate() -> *mut v8::Isolate {
    let p = JOB.with(|c| c.get());
    if p.is_null() {
        return std::ptr::null_mut();
    }
    unsafe { (*p).isolate.get() }
}


/// The directory a job runs in: its own `cwd` when it names one, else the
/// host's, normalised once. The realm key and the `Job` both read it from
/// here, so a job cannot be filed under one directory and run in another.
pub fn job_cwd(spec: &JobSpec) -> PathBuf {
    let cwd = match &spec.cwd {
        Some(c) if !c.is_empty() => {
            let p = PathBuf::from(c);
            if p.is_absolute() {
                p
            } else {
                std::env::current_dir().unwrap_or_default().join(p)
            }
        }
        _ => std::env::current_dir().unwrap_or_default(),
    };
    norm(&cwd)
}

fn entry_at(entry: &str, cwd: &Path) -> PathBuf {
    let e = PathBuf::from(entry);
    if e.is_absolute() {
        e
    } else {
        cwd.join(e)
    }
}

/// Ask the filesystem now what `Job::new` will ask it (`cached_real`).
pub fn prime_paths(entry: &str, cwd: &Path) {
    cached_real(cwd);
    cached_real(&entry_at(entry, cwd));
}

impl Job {
    pub(crate) fn new(
        spec: &JobSpec,
        id: u64,
        cancel: Arc<Cancel>,
        tx: mpsc::Sender<Ev>,
    ) -> Box<Job> {
        let cwd = job_cwd(spec);
        let allow_fs_any = spec.allow.fs.iter().any(|g| g == "*");
        let allow_fs = spec
            .allow
            .fs
            .iter()
            .filter(|g| g.as_str() != "*")
            .map(|p| {
                let p = PathBuf::from(p);
                let p = if p.is_absolute() {
                    norm(&p)
                } else {
                    norm(&cwd.join(p))
                };
                cached_real(&p).unwrap_or(p)
            })
            .collect();
        let limits = spec.limits.clone().unwrap_or_default();
        let det: Option<Deterministic> = spec.deterministic;
        let seed = det.map(|d| d.seed as u32).unwrap_or_else(|| {
            let n = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(12345);
            n ^ (std::process::id() << 7) ^ 0x9E37_79B9
        });
        let clock_base = det.map(|d| d.clock_ms).unwrap_or(0.0);
        // Node's argv is [execPath, entry, ...args], and a script written for
        // node reads its own arguments from argv.slice(2). Without the first
        // element every such script receives the entry path as its first
        // argument instead — a silent wrong answer that the harness components
        // hit on 7 Dec. The name is the product's, not the host binary's path:
        // argv[0] is printed by real scripts, and a machine path there would
        // put a local directory into output that F12 compares verbatim.
        let mut argv = Vec::new();
        argv.push("aetox-rt".to_string());
        argv.push(spec.entry.clone());
        argv.extend(spec.argv.iter().cloned());
        // The entry is the program the caller chose to run, so its own
        // directory stays readable: a run of ../proj/main.ts still resolves
        // its siblings, while an import of any other path outside the cwd
        // and the grants is refused.
        let entry_dir = {
            let e = entry_at(&spec.entry, &cwd);
            // The entry's directory is a grant root, like the cwd and the fs
            // grants below it, and it is memoised the same way: a session asks
            // for the same entry fifty times and `canonicalize` opens the file
            // on Windows (~100 µs measured here). A file that is *opened* is
            // still proved against its path at the open, which is what keeps a
            // swapped link refused.
            cached_real(&e).and_then(|p| p.parent().map(|d| d.to_path_buf()))
        };
        Box::new(Job {
            id,
            cwd: cwd.clone(),
            cwd_real: cached_real(&cwd).unwrap_or_else(|| cwd.clone()),
            entry_dir,
            store: cwd.join(".aetox-rt").join("store"),
            argv,
            env: spec.env.clone(),
            allow_fs,
            allow_net: spec.allow.net.clone(),
            allow_env: spec.allow.env.clone(),
            allow_run: spec.allow.run.clone(),
            // Resolved the way the fs grants are: the real path is what a
            // grant is compared against, so a link cannot smuggle a .node
            // past it.
            allow_native: spec
                .allow
                .native
                .iter()
                .filter(|g| g.as_str() != "*")
                .map(|p| {
                    let p = PathBuf::from(p);
                    let p = if p.is_absolute() {
                        norm(&p)
                    } else {
                        norm(&cwd.join(p))
                    };
                    cached_real(&p).unwrap_or(p)
                })
                .collect(),
            allow_fs_any,
            allow_native_any: spec.allow.native.iter().any(|g| g == "*"),
            heap_max: (limits.heap_mb as usize).saturating_mul(1024 * 1024),
            clock_base: Cell::new(clock_base),
            clock: Cell::new(clock_base),
            deterministic: det.is_some(),
            rng: Cell::new(seed),
            cancel,
            tx,
            exit_code: Cell::new(None),
            heap_peak: Cell::new(0),
            entry_file: RefCell::new(None),
            modules: RefCell::new(HashMap::new()),
            cjs: RefCell::new(HashMap::new()),
            cjs_seen: RefCell::new(None),
            cjs_running: RefCell::new(Vec::new()),
            cjs_main: RefCell::new(None),
            cjs_by_sid: RefCell::new(HashMap::new()),
            keeps_realm: Cell::new(false),
            stamps: RefCell::new(HashMap::new()),
            refused: RefCell::new(Vec::new()),
            limits_hit: RefCell::new(Vec::new()),
            acted: Cell::new(false),
            fs_gen: crate::loader::FS_GEN.load(Ordering::Relaxed),
            tainted: Cell::new(false),
            linked: RefCell::new(Vec::new()),
            compiled: RefCell::new(Vec::new()),
            imports: RefCell::new(Vec::new()),
            rehearsed: Cell::new(None),
            by_hash: RefCell::new(HashMap::new()),
            pending: RefCell::new(Vec::new()),
            mod_ids: RefCell::new(HashMap::new()),
            abs_by_display: RefCell::new(HashMap::new()),
            next_sid: Cell::new(1),
            timers: RefCell::new(Vec::new()),
            timer_seq: Cell::new(0),
            fake_on: Cell::new(0),
            fake_now: Cell::new(0.0),
            fake_base: Cell::new(clock_base),
            started: Instant::now(),
            compile_ms: Cell::new(0.0),
            module_count: Cell::new(0),
            pumped: Cell::new(0),
            resolve_ms: Cell::new(0.0),
            resolve_count: Cell::new(0),
            read_ms: Cell::new(0.0),
            load_ms: Cell::new(0.0),
            ansi_clock: Cell::new(0.0),
            isolate: Cell::new(std::ptr::null_mut()),
            net: NetState::new(),
            io: IoState::new(),
            napi: crate::napi::async_work::State::new(),
            allow: spec.allow.clone(),
            ports: RefCell::new(HashMap::new()),
            workers: RefCell::new(HashMap::new()),
            self_worker: RefCell::new(None),
            shared_ports: Cell::new(false),
            raw: spec.raw,
            stdin_id: Cell::new(0),
            stdin_ref: Cell::new(false),
        })
    }

    pub fn net_live(&self) -> u64 {
        self.net.live()
    }

    // ---- clock -----------------------------------------------------------
    /// The wall clock a test can see: the fake one while `Date` is faked
    /// (`N.now`, and through it the prelude's `Date` and `new Date()`), the
    /// real one otherwise. One clock serves every reader, so a fake
    /// `advanceTimersByTime` moves `Date.now()` and `performance.now()` with
    /// the timers rather than beside them.
    pub fn now_ms(&self) -> f64 {
        if self.fake_on.get() & FAKE_WALL != 0 {
            return self.fake_now.get();
        }
        self.real_now_ms()
    }
    /// The same clock with the fake one left out. This is what the event loop
    /// schedules and fires by: a frozen wall clock (`vi.setSystemTime` alone
    /// freezes it with every timer still real) must not stop a real timer from
    /// coming due, and must not turn the loop's sleep into a spin.
    pub fn real_now_ms(&self) -> f64 {
        if self.deterministic {
            self.clock.get()
        } else {
            self.started.elapsed().as_secs_f64() * 1000.0 + self.clock_base.get()
        }
    }
    pub fn perf_ms(&self) -> f64 {
        if self.fake_on.get() & FAKE_PERF != 0 {
            return self.fake_now.get() - self.fake_base.get();
        }
        if self.deterministic {
            self.clock.get() - self.clock_base.get()
        } else {
            self.started.elapsed().as_secs_f64() * 1000.0
        }
    }
    pub fn advance_to(&self, t: f64) {
        if t > self.clock.get() {
            self.clock.set(t);
        }
        self.ansi_clock.set(t);
    }
    pub fn sleep_real(&self, ms: f64) {
        if ms > 0.0 {
            std::thread::sleep(Duration::from_secs_f64((ms / 1000.0).min(0.25)));
        }
    }

    // ---- prng ------------------------------------------------------------
    pub fn next_u32(&self) -> u32 {
        let mut a = self.rng.get();
        a = a.wrapping_add(0x6D2B_79F5);
        self.rng.set(a);
        let mut t = a;
        t = (t ^ (t >> 15)).wrapping_mul(1 | t);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        t ^ (t >> 14)
    }
    pub fn next_f64(&self) -> f64 {
        (self.next_u32() as f64) / 4_294_967_296.0
    }

    // ---- what a second run would repeat ------------------------------------
    fn reached(&self, allowed: bool) {
        if allowed {
            self.acted.set(true);
        }
    }
    /// Whether the job changed anything that running it again would change twice.
    pub fn had_effects(&self) -> bool {
        self.acted.get() || crate::loader::FS_GEN.load(Ordering::Relaxed) != self.fs_gen
    }
    /// Notes an error that is this runtime's and not the program's.
    pub fn note_limit(&self, code: &str) {
        let what = match code.strip_prefix("unimplemented:") {
            Some(w) => w,
            None if code.starts_with("denied: native ") => code,
            None => return,
        };
        let mut all = self.limits_hit.borrow_mut();
        if all.len() < 10 && !all.iter().any(|w| w == what) {
            all.push(what.to_string());
        }
    }

    // ---- permissions -----------------------------------------------------
    /// One audit line per decision: the job, what was asked for, and which
    /// grant answered. No file, no work — the check is one OnceLock read.
    pub fn audit(&self, kind: &str, target: &str, allowed: bool, rule: &str) {
        if !audit_open() {
            return;
        }
        let ts = self.clock.get().round() as i64;
        let line = json!({
            "ts_ms": ts,
            "job": self.id,
            "kind": kind,
            "target": target,
            "decision": if allowed { "allow" } else { "deny" },
            "rule": rule,
        });
        audit_write(&line.to_string());
    }
    /// The fs grant that covers `rp`, or none. `*` answers `*`. The audit log's
    /// own file is never covered: a job that could rewrite the log would be
    /// rewriting the evidence about itself.
    fn fs_grant(&self, rp: &Path) -> Option<&Path> {
        if audit_real().is_some_and(|a| a == rp) {
            return None;
        }
        if self.allow_fs_any {
            return Some(Path::new("*"));
        }
        self.allow_fs
            .iter()
            .find(|a| rp == *a || rp.starts_with(a))
            .map(|p| p.as_path())
    }
    fn audit_fs(&self, p: &Path, hit: Option<&Path>) {
        let rule = hit.map(|h| h.display().to_string()).unwrap_or_default();
        self.audit("fs", &p.display().to_string(), hit.is_some(), &rule);
    }
    /// Allowed when the path's real form sits under a granted root. The typed
    /// path is not enough: a link inside a granted tree reaches anything the
    /// process can read, which is the hole every such gate has had.
    pub fn allow_path(&self, p: &Path) -> bool {
        let hit = real_path_cached(p).and_then(|rp| self.fs_grant(&rp));
        self.audit_fs(p, hit);
        hit.is_some()
    }
    pub fn allow_real(&self, rp: &Path) -> bool {
        let hit = self.fs_grant(rp);
        self.audit_fs(rp, hit);
        hit.is_some()
    }
    /// Remembers a refused path that is really there, so that a failing test can
    /// say what it was not allowed to read (`__aetox.refused`).
    pub fn note_refused(&self, p: &Path) {
        let s = p.display().to_string();
        let mut all = self.refused.borrow_mut();
        if all.len() < 20 && !all.contains(&s) && p.exists() {
            all.push(s);
        }
    }
    /// The refusal a job gets when it reaches outside its grants. The path alone
    /// does not say which grant is missing, so the roots it was given are
    /// appended: that is the line the caller has to change.
    pub fn denied(&self, kind: &str, what: &str) -> String {
        if kind == "fs" {
            self.note_refused(Path::new(what));
        }
        let allowed: Vec<String> = match kind {
            "fs" => {
                if self.allow_fs_any {
                    vec!["* (every path)".to_string()]
                } else {
                    self.allow_fs.iter().map(|p| p.display().to_string()).collect()
                }
            }
            "net" => self.allow_net.clone(),
            "run" => self.allow_run.clone(),
            "native" => {
                let mut v: Vec<String> =
                    self.allow_native.iter().map(|p| p.display().to_string()).collect();
                if self.allow_native_any {
                    v.insert(0, "*".to_string());
                }
                v
            }
            _ => self.allow_env.clone(),
        };
        if allowed.is_empty() {
            format!("denied: {} {} (allowed: nothing — no {} grant)", kind, what, kind)
        } else {
            format!("denied: {} {} (allowed: {})", kind, what, allowed.join(", "))
        }
    }
    /// A regular file that is no link, asked once per job: the answer is its
    /// stamp, which the loader needs next.
    pub fn known_plain(&self, p: &Path) -> bool {
        if self.modules.borrow().contains_key(p) || self.stamps.borrow().contains_key(p) {
            return true;
        }
        match plain_stamp(p) {
            Some(s) => {
                self.stamps.borrow_mut().insert(p.to_path_buf(), s);
                true
            }
            None => false,
        }
    }
    /// Module sources come from the job's cwd, its granted roots, or the
    /// directory of the entry the caller asked to run. The loader is the
    /// largest reader in the runtime; before this gate it could read any file
    /// the process could and run it.
    pub fn allow_module(&self, p: &Path) -> bool {
        // A file already seen to be no link is where its directory is.
        let known = self
            .stamps
            .borrow()
            .contains_key(p)
            .then(|| Some(real_path_cached_dir(p.parent()?)?.join(p.file_name()?)))
            .flatten();
        match known.or_else(|| real_path_cached(p)) {
            Some(rp) => {
                rp.starts_with(&self.cwd_real)
                    || self.fs_grant(&rp).is_some()
                    || self
                        .entry_dir
                        .as_ref()
                        .is_some_and(|d| rp.starts_with(d))
            }
            None => false,
        }
    }
    /// A native addon is granted by path: `*`, or a file, or a folder holding
    /// it. The comparison is on the real path, so a grant for a directory
    /// covers the addons inside it and nothing a link points at outside.
    pub fn allow_native(&self, p: &Path) -> bool {
        let hit = if self.allow_native_any {
            Some(Path::new("*"))
        } else {
            real_path_cached(p).and_then(|rp| {
                self.allow_native
                    .iter()
                    .find(|a| rp == **a || rp.starts_with(*a))
                    .map(|a| a.as_path())
            })
        };
        self.reached(hit.is_some());
        let rule = hit.map(|h| h.display().to_string()).unwrap_or_default();
        self.audit("native", &p.display().to_string(), hit.is_some(), &rule);
        hit.is_some()
    }
    pub fn resolve_path(&self, s: &str) -> PathBuf {
        let p = PathBuf::from(s);
        let p = if p.is_absolute() { p } else { self.cwd.join(p) };
        // `norm` rebuilds the path one component at a time, which costs an
        // allocation per component on every fs call. It only has work to do
        // when there is something to normalise, and every path `path.join`
        // produces is already in that form (measured: this is the difference
        // between 8.7 and 7 µs for one `statSync`).
        if s.contains("..") || s.contains("/.") || s.contains("\\.") || s.contains("//") {
            return norm(&p);
        }
        p
    }
    /// One connect checks two spellings — `host` and `host:port` — and that is
    /// one decision: two `allow_host` calls wrote two audit lines for it.
    pub fn allow_connect(&self, host: &str, hostport: &str) -> bool {
        let hit = self.allow_net.iter().find(|g| {
            g.as_str() == "*" || g.as_str() == host || g.as_str() == hostport
        });
        self.reached(hit.is_some());
        self.audit(
            "net",
            hostport,
            hit.is_some(),
            hit.map(|s| s.as_str()).unwrap_or(""),
        );
        hit.is_some()
    }
    pub fn allow_host(&self, host: &str) -> bool {
        // `*` is the grant `-A` makes; `HOST` and `HOST:PORT` are the scoped
        // ones, and both arrive here as the host alone (the port is checked by
        // the caller that has one).
        let hit = self
            .allow_net
            .iter()
            .find(|g| g.as_str() == "*" || g.as_str() == host);
        self.reached(hit.is_some());
        self.audit("net", host, hit.is_some(), hit.map(|s| s.as_str()).unwrap_or(""));
        hit.is_some()
    }
    /// A grant names a program, not a path: `node`, `git`, or `*`. The base
    /// name is compared without its extension, so `--allow-run=node` covers
    /// node.exe on Windows, and case folds there because the filesystem does.
    pub fn allow_run(&self, exe: &str) -> bool {
        let base = Path::new(exe)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| exe.to_string());
        let hit = self.allow_run.iter().find(|g| {
            g.as_str() == "*"
                || if cfg!(windows) {
                    g.eq_ignore_ascii_case(&base)
                } else {
                    g.as_str() == base
                }
        });
        self.reached(hit.is_some());
        self.audit("run", exe, hit.is_some(), hit.map(|s| s.as_str()).unwrap_or(""));
        hit.is_some()
    }
    pub fn allow_env_key(&self, k: &str) -> bool {
        // "*" is the grant a test runner asks for: a project's own tests read
        // whatever name they like, the way they do under vitest, and the spec
        // still says so in one token.
        let hit = self
            .allow_env
            .iter()
            .find(|e| e.as_str() == k || e.as_str() == "*");
        self.audit("env", k, hit.is_some(), hit.map(|s| s.as_str()).unwrap_or(""));
        hit.is_some()
    }

    // ---- events ----------------------------------------------------------
    pub fn send(&self, v: serde_json::Value) {
        let line = serde_json::to_string(&with_runtime(v)).unwrap_or_else(|_| "{}".into());
        let _ = self.tx.send(Ev::Line(line));
    }
    /// A program's stdout. In raw mode the bytes are the answer: they go to
    /// fd 1 unchanged, exactly once per write, and nothing splits them.
    pub fn out_lines(&self, text: &str) {
        if self.raw {
            // `N.print` is a line, not a write: `console.log` builds its text
            // without one and the event stream used to add it back per
            // segment. So a line goes out as a line — one write, ending in
            // the newline the program's `console.log` meant.
            let mut buf = Vec::with_capacity(text.len() + 2);
            for seg in text.split('\n') {
                buf.extend_from_slice(seg.as_bytes());
                buf.push(b'\n');
            }
            raw_write(1, &buf);
            return;
        }
        for seg in text.split('\n') {
            self.send(json!({"v":0,"ev":"out","id":self.id,"text":seg}));
        }
    }
    pub fn err_lines(&self, text: &str) {
        if self.raw {
            let mut buf = Vec::with_capacity(text.len() + 2);
            for seg in text.split('\n') {
                buf.extend_from_slice(seg.as_bytes());
                buf.push(b'\n');
            }
            raw_write(2, &buf);
            return;
        }
        for seg in text.split('\n') {
            self.send(json!({"v":0,"ev":"err","id":self.id,"text":seg}));
        }
    }
    /// A write whose bytes are already bytes: a Buffer from
    /// `process.stdout.write`. Raw mode hands them to the fd; the event stream
    /// has only text, so there they are decoded the way a JSON line can carry
    /// them (lossily, which is why raw is the default).
    pub fn out_bytes(&self, b: &[u8]) {
        if self.raw {
            raw_write(1, b);
        } else {
            let text = String::from_utf8_lossy(b);
            self.out_lines(text.strip_suffix('\n').unwrap_or(&text));
        }
    }
    pub fn err_bytes(&self, b: &[u8]) {
        if self.raw {
            raw_write(2, b);
        } else {
            let text = String::from_utf8_lossy(b);
            self.err_lines(text.strip_suffix('\n').unwrap_or(&text));
        }
    }
    pub fn ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }
    pub fn sample_heap(&self, _scope: &v8::PinScope) {
        // V8's own queued foreground work, run once per turn of the event loop.
        //
        // Asynchronous WebAssembly compilation does not finish on the thread
        // that started it: V8 compiles on a platform worker and posts a
        // completion task to the platform's foreground task runner, and the
        // promise settles when that task runs. Nothing in this host ran those
        // tasks, so `WebAssembly.instantiate()` never resolved — sync
        // compilation worked and the async form hung, which is
        // es-module-lexer's `init`, which is every module Vite transforms.
        // (`fixtures/vite/probe-wasm.mjs` is that comparison, and
        // verify/vite.ps1 runs it.) `sample_heap` is the one hook that runs on
        // every turn of `pump()` in module.rs, so the pump lives here.
        let platform = v8::V8::get_current_platform();
        let iso: &v8::Isolate = self.iso();
        v8::Platform::pump_message_loop(&platform, iso, false);
        let st = self.iso().get_heap_statistics();
        let used = st.used_heap_size();
        if used > self.heap_peak.get() {
            self.heap_peak.set(used);
        }
    }
    pub fn iso(&self) -> &'static mut v8::Isolate {
        unsafe { &mut *self.isolate.get() }
    }
    /// The ceiling this job is held to: `--max-heap`, never below the 8 MB
    /// floor the isolate is built with.
    pub fn heap_ceiling(&self) -> usize {
        self.heap_max.max(8 * 1024 * 1024)
    }
    pub fn peak_mb(&self) -> u64 {
        let b = self.heap_peak.get();
        if b == 0 {
            return 1;
        }
        b.div_ceil(1024 * 1024) as u64
    }

    pub fn error_event(&self, c: Caught) -> serde_json::Value {
        let loc = match c.file {
            Some(f) => json!({"file": f, "line": c.line, "col": c.col}),
            None => serde_json::Value::Null,
        };
        let hit = self.limits_hit.borrow();
        let kind = match crate::cli::protocol::failure_kind(&c.code, &c.message) {
            "code" if !hit.is_empty() => "unsure",
            k => k,
        };
        let mut v = json!({"v":0,"ev":"job.error","id":self.id,"code":c.code,
               "message":c.message,"loc":loc,"ms":self.ms(),"kind":kind});
        if !hit.is_empty() {
            v["runtime_limits"] = json!(*hit);
        }
        if self.had_effects() {
            v["effects"] = json!(true);
        }
        v
    }
}

#[derive(Debug, Clone)]
pub struct Caught {
    pub code: String,
    pub message: String,
    pub file: Option<String>,
    pub line: u32,
    pub col: u32,
}

impl Caught {
    pub fn plain(msg: String) -> Caught {
        Caught {
            code: "error".into(),
            message: msg,
            file: None,
            line: 0,
            col: 0,
        }
    }
    pub fn internal(msg: String) -> Caught {
        Caught {
            code: "internal".into(),
            message: msg,
            file: None,
            line: 0,
            col: 0,
        }
    }
}

#[cfg(windows)]
pub fn file_url(p: &Path) -> String {
    // Windows paths need forward slashes and a drive letter behind three
    // slashes: D:\\work\\a.ts -> file:///D:/work/a.ts. A UNC path keeps its
    // server as the URL host: \\\\host\\share -> file://host/share.
    let s = p.to_string_lossy().replace('\\', "/");
    if let Some(rest) = s.strip_prefix("//") {
        return format!("file://{rest}");
    }
    format!("file:///{}", s.trim_start_matches('/'))
}

#[cfg(not(windows))]
pub fn file_url(p: &Path) -> String {
    format!("file://{}", p.display())
}

/// `real_path` for a grant root, memoised for the process.
///
/// A `test` run is one job per file and every job canonicalises the same cwd
/// and the same granted roots; on Windows that is a handful of stat calls each
/// time, and it was 1 ms of every floor-corpus file's ~5 ms. Only successes are
/// cached, and only roots — a path an operation is about to open still gets
/// resolved fresh, so the link-swap check keeps its meaning.
fn cached_real(p: &Path) -> Option<PathBuf> {
    use std::sync::OnceLock;
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, PathBuf>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(m) = cache.lock() {
        if let Some(hit) = m.get(p) {
            return Some(hit.clone());
        }
    }
    let real = real_path(p)?;
    if let Ok(mut m) = cache.lock() {
        m.insert(p.to_path_buf(), real.clone());
    }
    Some(real)
}

/// The real path of `p`, remembered until something writes.
///
/// `std::fs::canonicalize` on Windows opens the file and asks for its final
/// path: ~100 µs, against ~7 µs for the metadata call it is guarding. Vite's
/// build makes tens of thousands of these (measured: `fs.statSync` 137 µs here
/// against node's 7 µs, and the build 10× slower than node's), so the answer is
/// kept and dropped whenever the job writes anything (`loader::fs_changed`,
/// which every write, mkdir, rm and rename already bumps).
///
/// What that does not weaken: an operation that *opens* a file still proves the
/// handle it got is the file this path names (`same_file` in native.rs), so a
/// link swapped between the cached answer and the open is refused at the open.
/// What it does change: `stat`/`exists` answer from the cache, so a link swapped
/// from outside the process inside one write-free window can make a `stat`
/// report the old target. It is a deliberate trade — see the report.
pub fn real_path_cached(p: &Path) -> Option<PathBuf> {
    real_path_and_attr(p).0
}

/// `real_path_cached` of a directory, which is asked for once per directory and
/// not once per file in it.
pub fn real_path_cached_dir(dir: &Path) -> Option<PathBuf> {
    if let Some(hit) = cache_get(dir) {
        return Some(hit);
    }
    let real = real_path(dir)?;
    cache_put(dir, &real);
    Some(real)
}

/// What a `stat` needs, from the cheapest call that answers it.
///
/// `std::fs::metadata` opens the file and asks the handle; measured on this
/// tree that is 39-40 µs per call against 4.2 µs for the attribute query
/// (`.aetox-rt/bench/stat.rs`, 4494 paths, two rounds each). `link` is what the
/// directory cache below needs before it may answer "this file sits where its
/// directory sits".
#[derive(Clone, Copy)]
pub struct Attr {
    pub len: u64,
    pub dir: bool,
    pub mtime_ms: f64,
    pub mode: u32,
    /// A reparse point. Only Windows asks: there `real_path_and_attr` answers a
    /// file's real path from its directory, and a leaf that is itself a link
    /// must go through `canonicalize` instead. Unix resolves with
    /// `canonicalize` either way, which follows links by itself, so the field
    /// is filled false and read by nothing there.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub link: bool,
}

#[cfg(windows)]
pub fn attr_of(p: &Path) -> Option<Attr> {
    use std::os::windows::ffi::OsStrExt;
    // GetFileAttributesExW, not std::fs::metadata: the latter is CreateFileW
    // plus GetFileInformationByHandle, and this runtime asks for a stat
    // several times per module Vite resolves.
    #[repr(C)]
    struct Raw {
        attributes: u32,
        creation: [u32; 2],
        access: [u32; 2],
        write: [u32; 2],
        size_high: u32,
        size_low: u32,
    }
    extern "system" {
        fn GetFileAttributesExW(name: *const u16, level: i32, info: *mut Raw) -> i32;
    }
    const REPARSE_POINT: u32 = 0x400;
    const DIRECTORY: u32 = 0x10;
    const READONLY: u32 = 0x1;
    let wide: Vec<u16> = p.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut out = std::mem::MaybeUninit::<Raw>::uninit();
    if unsafe { GetFileAttributesExW(wide.as_ptr(), 0, out.as_mut_ptr()) } == 0 {
        return None;
    }
    let raw = unsafe { out.assume_init() };
    let ticks = ((raw.write[1] as u64) << 32) | raw.write[0] as u64;
    let dir = raw.attributes & DIRECTORY != 0;
    // As libuv answers it: the one bit Windows has is whether it may be written.
    let mode = if raw.attributes & READONLY == 0 || dir { 0o666 } else { 0o444 };
    Some(Attr {
        len: ((raw.size_high as u64) << 32) | raw.size_low as u64,
        dir,
        mtime_ms: (ticks as f64 / 10_000.0) - 11_644_473_600_000.0,
        mode,
        link: raw.attributes & REPARSE_POINT != 0,
    })
}

#[cfg(unix)]
pub fn attr_of(p: &Path) -> Option<Attr> {
    use std::os::unix::fs::MetadataExt;
    let md = std::fs::metadata(p).ok()?;
    let mtime_ms = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0);
    Some(Attr {
        len: md.len(),
        dir: md.is_dir(),
        mtime_ms,
        mode: md.mode(),
        link: false,
    })
}

type RealCache = std::sync::OnceLock<Mutex<(u64, HashMap<PathBuf, PathBuf>)>>;

fn real_cache() -> &'static RealCache {
    static CACHE: RealCache = std::sync::OnceLock::new();
    &CACHE
}

fn cache_get(p: &Path) -> Option<PathBuf> {
    let cache = real_cache().get_or_init(|| Mutex::new((0, HashMap::new())));
    let gen = crate::loader::FS_GEN.load(std::sync::atomic::Ordering::Relaxed);
    let mut g = cache.lock().ok()?;
    if g.0 != gen {
        g.0 = gen;
        g.1.clear();
    }
    g.1.get(p).cloned()
}

fn cache_put(p: &Path, real: &Path) {
    let Some(cache) = real_cache().get() else {
        return;
    };
    let Ok(mut g) = cache.lock() else { return };
    if g.1.len() > 1 << 16 {
        g.1.clear();
    }
    g.1.insert(p.to_path_buf(), real.to_path_buf());
}

/// The path an open should use: the real one, because the typed path may be a
/// link and following it at the open would be a second resolution after the
/// grant was checked.
///
/// No attribute query here, unlike `real_path_and_attr`: a link at the leaf is
/// found by `attr_of` when the directory cache has to decide, and a plain file
/// in a known directory needs no syscall at all.
#[cfg(windows)]
pub fn real_for_read(p: &Path) -> Option<PathBuf> {
    if let (Some(parent), Some(name)) = (p.parent(), p.file_name()) {
        if let Some(dir) = dir_real(parent) {
            let cand = dir.join(name);
            // A leaf that is itself a link must be resolved, or opening it would
            // follow it — which is the one thing this path exists to avoid.
            return match attr_of(&cand) {
                Some(attr) if attr.link => real_path(&cand),
                _ => Some(cand),
            };
        }
    }
    real_path_cached(p)
}

#[cfg(not(windows))]
pub fn real_for_read(p: &Path) -> Option<PathBuf> {
    real_path_cached(p)
}

/// The real path of `p` and, when the answer came without opening the file,
/// its attributes — so a `stat` costs one syscall instead of two.
///
/// On Windows the directory is the part that pays: `canonicalize` on a file is
/// ~60 µs (it opens it), while a plain file in a directory already resolved is
/// that directory plus its name, provided the file itself is not a reparse
/// point. Each directory is canonicalized once per write-free window instead of
/// each file, which is what a build over ~2,600 modules needs.
#[cfg(windows)]
pub fn real_path_and_attr(p: &Path) -> (Option<PathBuf>, Option<Attr>) {
    // The attribute query comes first, not a cache lookup: a `stat` answers
    // with what is on disk now, and the cache only stands in for the expensive
    // half (resolving the directory), never for the file's own state.
    if let (Some(parent), Some(name)) = (p.parent(), p.file_name()) {
        if let Some(dir) = dir_real(parent) {
            let cand = dir.join(name);
            match attr_of(&cand) {
                Some(attr) if !attr.link => {
                    cache_put(p, &cand);
                    return (Some(cand), Some(attr));
                }
                // Not there yet: this is where a create would land, which is
                // what `real_path` answers for a missing file too.
                None => {
                    cache_put(p, &cand);
                    return (Some(cand), None);
                }
                Some(_) => {}
            }
        }
    }
    match real_path(p) {
        Some(real) => {
            cache_put(p, &real);
            (Some(real), None)
        }
        None => (None, None),
    }
}

#[cfg(windows)]
fn dir_real(dir: &Path) -> Option<PathBuf> {
    real_path_cached_dir(dir)
}

/// On unix `canonicalize` is one cheap syscall chain (statx/lstat per
/// component, no file open), and it resolves a symlinked *file* whose directory
/// cache would otherwise answer with the link's own name. Same answer, same
/// cost as before: no directory cache here.
#[cfg(not(windows))]
pub fn real_path_and_attr(p: &Path) -> (Option<PathBuf>, Option<Attr>) {
    if let Some(hit) = cache_get(p) {
        return (Some(hit), None);
    }
    match real_path(p) {
        Some(real) => {
            cache_put(p, &real);
            (Some(real), None)
        }
        None => (None, None),
    }
}

/// The real path of `p`, with symlinks and junctions resolved. When `p` does
/// not exist yet, the deepest existing ancestor is resolved and the rest is
/// appended, so a write to a new file is checked against the directory it
/// will land in instead of being refused for not existing.
pub fn real_path(p: &Path) -> Option<PathBuf> {
    if let Ok(c) = std::fs::canonicalize(p) {
        return Some(c);
    }
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = p;
    loop {
        let parent = cur.parent()?;
        if let Some(name) = cur.file_name() {
            rest.push(name.to_os_string());
        }
        if let Ok(c) = std::fs::canonicalize(parent) {
            let mut out = c;
            for n in rest.iter().rev() {
                out.push(n);
            }
            return Some(out);
        }
        cur = parent;
    }
}

pub fn norm(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

// ---- v8 value helpers ----------------------------------------------------

pub fn js_str(scope: &v8::PinScope, v: v8::Local<v8::Value>) -> String {
    v.to_string(scope)
        .map(|s| s.to_rust_string_lossy(scope))
        .unwrap_or_default()
}

pub fn get_prop<'s>(
    scope: &v8::PinScope<'s, '_>,
    obj: v8::Local<'s, v8::Object>,
    key: &str,
) -> Option<v8::Local<'s, v8::Value>> {
    let k = v8::String::new(scope, key)?;
    obj.get(scope, k.into())
}

pub fn throw_code(scope: &mut v8::PinScope, code: &str, msg: &str) {
    throw_full(scope, code, msg, None);
}

pub fn throw_full(
    scope: &mut v8::PinScope,
    code: &str,
    msg: &str,
    loc: Option<(String, u32, u32)>,
) {
    if code.starts_with("unimplemented:") || code.starts_with("denied: native ") {
        job().note_limit(code);
    }
    let m = match v8::String::new(scope, msg) {
        Some(m) => m,
        None => return,
    };
    let err = v8::Exception::error(scope, m);
    if let Ok(obj) = v8::Local::<v8::Object>::try_from(err) {
        if let Some(k) = v8::String::new(scope, "code") {
            if let Some(v) = v8::String::new(scope, code) {
                let _ = obj.set(scope, k.into(), v.into());
            }
        }
        if let Some((file, line, col)) = loc {
            if let Some(k) = v8::String::new(scope, "__aetoxLoc") {
                let o = v8::Object::new(scope);
                if let Some(f) = v8::String::new(scope, &file) {
                    if let Some(fk) = v8::String::new(scope, "file") {
                        let _ = o.set(scope, fk.into(), f.into());
                    }
                }
                if let Some(lk) = v8::String::new(scope, "line") {
                    let _ = o.set(scope, lk.into(), v8::Number::new(scope, line as f64).into());
                }
                if let Some(ck) = v8::String::new(scope, "col") {
                    let _ = o.set(scope, ck.into(), v8::Number::new(scope, col as f64).into());
                }
                let _ = obj.set(scope, k.into(), o.into());
            }
        }
    }
    scope.throw_exception(err);
}

// ---- heap guard ----------------------------------------------------------

struct HeapGuard {
    handle: v8::IsolateHandle,
    cancel: Arc<Cancel>,
    /// What `--max-heap` asked for, which is what a job is held to even after
    /// the callback has raised V8's own limit to give it room.
    ceiling: usize,
    /// The context the job runs in. The interrupt gets an isolate pointer and
    /// no scope, so the one thing it cannot look up is kept here.
    ctx: Option<v8::Global<v8::Context>>,
}

thread_local! {
    static GUARD: RefCell<Option<HeapGuard>> = const { RefCell::new(None) };
}

/// The first JS frame that named a source file at the moment the job was
/// stopped.
///
/// The stack is only readable on the isolate's own thread, inside the
/// interrupt, and the `job.killed` event is built on that same thread once the
/// termination has unwound — a thread-local is the one place the two can meet.
/// The watchdog that asks for the stop cannot receive it: it is not the thread
/// V8 runs the callback on.
#[derive(Clone)]
pub struct KillFrame {
    pub file: String,
    pub line: usize,
    pub col: usize,
}

thread_local! {
    static KILL_FRAME: RefCell<Option<KillFrame>> = const { RefCell::new(None) };
}

/// The line the stopped job was at, or `None` when the stack had no frame a
/// person could open (`<no script>`, or line 0 all the way down).
pub fn kill_frame() -> Option<KillFrame> {
    KILL_FRAME.with(|f| f.borrow().clone())
}

/// Forget a captured frame. Called when a job starts, so a frame from the job
/// before it cannot be handed to this one's kill.
pub fn clear_kill_frame() {
    KILL_FRAME.with(|f| {
        *f.borrow_mut() = None;
    });
}

/// Keep the first real frame of a dump. A second dump in the same job does not
/// replace it: the first is the innermost frame, which is the line that ran.
fn note_kill_frame(file: &str, line: usize, col: usize) {
    KILL_FRAME.with(|f| {
        let mut slot = f.borrow_mut();
        if slot.is_none() {
            *slot = Some(KillFrame {
                file: file.to_string(),
                line,
                col,
            });
        }
    });
}

/// What an interrupt runs on the isolate's own thread, where the stack is:
/// report it, then let the termination through so the job still ends.
pub unsafe extern "C" fn stack_then_stop(_raw: v8::UnsafeRawIsolatePtr, _data: *mut std::ffi::c_void) {
    let p = current_isolate();
    if p.is_null() {
        return;
    }
    let iso = unsafe { &mut *p };
    dump_stack(iso);
    iso.terminate_execution();
}

/// Run `f` with the job's context entered, from a callback V8 handed an
/// isolate and no scope. The promise-reject hook is the one that needs it: it
/// runs while JS is executing, so the context is the job's own, and the reject
/// reason can be read the way `describe` reads a thrown value.
pub fn with_job_context<R>(f: impl FnOnce(&mut v8::PinScope) -> R) -> Option<R> {
    let p = current_isolate();
    if p.is_null() {
        return None;
    }
    let iso = unsafe { &mut *p };
    let pinned = std::pin::pin!(v8::HandleScope::new(iso));
    let scope = &mut pinned.init();
    let ctx = GUARD.with(|g| {
        g.borrow()
            .as_ref()
            .and_then(|gg| gg.ctx.as_ref().map(|c| v8::Local::new(&*scope, c)))
    });
    let ctx = ctx?;
    let scope = &mut v8::ContextScope::new(scope, ctx);
    Some(f(scope))
}

/// The JS stack at the moment the job was stopped, one frame per line.
///
/// Written to stderr on purpose: stdout carries the JSON event stream a caller
/// parses, and a human-readable line in the middle of it is a line that caller
/// cannot read. The job still ends with its usual `job.killed` event, which
/// carries the first real frame kept here as its `loc`.
fn dump_stack(iso: &mut v8::Isolate) {
    let pinned = std::pin::pin!(v8::HandleScope::new(iso));
    let scope = &mut pinned.init();
    let ctx = GUARD.with(|g| {
        g.borrow()
            .as_ref()
            .and_then(|gg| gg.ctx.as_ref().map(|c| v8::Local::new(&*scope, c)))
    });
    let Some(ctx) = ctx else {
        eprintln!("aetox-rt: job stopped with no context");
        return;
    };
    let scope = &mut v8::ContextScope::new(scope, ctx);
    let Some(stack) = v8::StackTrace::current_stack_trace(scope, 40) else {
        eprintln!("aetox-rt: job stopped with no JS frame on the stack");
        return;
    };
    eprintln!(
        "aetox-rt: job stopped here ({} frames):",
        stack.get_frame_count()
    );
    for i in 0..stack.get_frame_count() {
        let Some(frame) = stack.get_frame(scope, i) else {
            continue;
        };
        let script = frame
            .get_script_name(scope)
            .map(|s| s.to_rust_string_lossy(scope))
            .unwrap_or_else(|| "<no script>".to_string());
        let func = frame
            .get_function_name(scope)
            .map(|s| s.to_rust_string_lossy(scope))
            .unwrap_or_else(|| "<anonymous>".to_string());
        let line = frame.get_line_number();
        let col = frame.get_column();
        // Kept for the event that follows: a V8 frame with no script, or line 0,
        // is not a line a person can open, so it is walked past rather than
        // reported as the answer.
        if script != "<no script>" && line > 0 {
            note_kill_frame(&script, line, col);
        }
        eprintln!("    at {func} ({script}:{line}:{col})");
    }
}

/// V8 saying "the heap is at its ceiling and cannot grow": the answer it expects
/// is room, and this host used to answer with a kill.
///
/// V8 keeps whatever a ceiling leaves it — a job that imports 179 packages runs
/// its whole loop inside one microtask checkpoint, so nothing collects while it
/// allocates, and the heap fills to whatever limit it is given. Measured on
/// `fixtures/nodecompat/packages.mjs`: at an 8 GB ceiling the job peaked at
/// 3.4 GB and one collection at the end of it took the heap from 2613 MB to
/// 120 MB — the work itself needs 120 MB, and everything above that is garbage
/// V8 had no reason to collect. Reporting that as out-of-memory is what killed
/// jobs that had already printed their result (`.aetox-rt/tmp/smoke-aetox-2g.txt`:
/// `job.killed reason=heap` at 60.5 s with the summary on stdout).
///
/// So the limit is raised a step at a time, which is what keeps V8 from aborting
/// the whole process, and the job is called out of heap only when it has been
/// given half a ceiling of room on top of its ceiling and is still asking. That
/// bounds the peak at 1.5x `--max-heap` — the measured overshoot for this job is
/// 0.18x — and keeps the ceiling meaningful.
///
/// Collecting from here instead is not an option: a nested collection is a GC
/// inside the GC that reported the limit, and it took the process down with it.
/// `LowMemoryNotification` from a host callback is a no-op for the same reason —
/// it frees nothing while this loop is running (measured 447 MB in, 447 MB out).
unsafe extern "C" fn near_limit(_data: *mut std::ffi::c_void, cur: usize, _init: usize) -> usize {
    let used = {
        let p = current_isolate();
        if p.is_null() {
            None
        } else {
            Some(unsafe { (*p).get_heap_statistics().used_heap_size() })
        }
    };
    // 0: room granted, 1: the job has been told, 2: stop it now.
    let mut act = 0u8;
    let mut stop: Option<(v8::IsolateHandle, Arc<Cancel>)> = None;
    let mut next = cur;
    GUARD.with(|g| {
        if let Some(guard) = g.borrow().as_ref() {
            let ceiling = guard.ceiling;
            let bump = (ceiling / 16).clamp(8 << 20, 64 << 20);
            let granted = guard
                .cancel
                .heap_granted
                .fetch_add(bump, Ordering::SeqCst)
                + bump;
            if guard.cancel.heap_out.load(Ordering::SeqCst) {
                // Told once. Room for the job to reach the code that receives
                // the sentence, twice, and then the stop: a job that allocates
                // without ever calling back into the host is not waiting to be
                // told anything. The limit is raised either way — V8 aborts the
                // whole process on a callback that leaves it no room, and a
                // killed job is what this host owes the caller.
                next = cur + bump;
                if guard.cancel.heap_after.fetch_add(1, Ordering::SeqCst) >= 2 {
                    act = 2;
                    stop = Some((guard.handle.clone(), guard.cancel.clone()));
                }
            } else if granted > ceiling / 2 {
                guard.cancel.heap_out.store(true, Ordering::SeqCst);
                act = 1;
                stop = Some((guard.handle.clone(), guard.cancel.clone()));
                next = cur + bump;
            } else {
                next = cur + bump;
            }
        }
    });
    if let Some((handle, cancel)) = stop {
        if act == 1 {
            let ceiling = GUARD.with(|g| g.borrow().as_ref().map(|x| x.ceiling).unwrap_or(0));
            heap_say(&cancel, &heap_text(used, ceiling));
        } else {
            handle.terminate_execution();
        }
    }
    if std::env::var_os("AETOX_HEAP_TRACE").is_some() {
        eprintln!(
            "aetox-rt: near-heap-limit: cur={} MB, used={} MB, {}",
            mb(cur),
            mb(used.unwrap_or(0)),
            match act {
                0 => "given room",
                1 => "out of heap, telling the job",
                _ => "stopped",
            }
        );
    }
    next
}

/// Tell the running job, through the exception its own `catch` will see, that it
/// ran out of heap — and stop it at the next thing it tries to load.
///
/// This is what makes the failure a sentence instead of `Error: null`: V8's
/// `terminate_execution` leaves a rejection with no message, which is the whole
/// of what a job used to be able to say about why it died (the 64 MB smoke run
/// printed `fail jsdom null`). A host callback is a place a real `Error` can be
/// thrown into the running JS, and an import is the one every displaced job goes
/// through.
pub fn heap_stop_js(scope: &mut v8::PinScope, j: &Job) -> bool {
    use std::sync::atomic::Ordering::SeqCst;
    if !j.cancel.heap_out.load(SeqCst) {
        return false;
    }
    // Every further import says the same thing, so a job that keeps going gets
    // the sentence where it looks for it instead of a rejection with no message.
    let used = j.iso().get_heap_statistics().used_heap_size();
    let msg = heap_text(Some(used), j.heap_ceiling());
    heap_stopped(j, Some(used));
    throw_full(scope, "ERR_AETOX_HEAP_LIMIT", &msg, None);
    true
}

fn mb(bytes: usize) -> usize {
    bytes.div_ceil(1024 * 1024)
}

/// The one sentence a job stopped for its heap says, in its event stream and in
/// the error its own `catch` receives.
fn heap_text(used: Option<usize>, ceiling: usize) -> String {
    match used {
        Some(used) => format!(
            "JavaScript heap out of memory: {} MB in use of the {} MB heap limit (--max-heap={}MB)",
            mb(used),
            mb(ceiling),
            mb(ceiling)
        ),
        None => format!(
            "JavaScript heap out of memory: still allocating past the {} MB heap limit (--max-heap={}MB)",
            mb(ceiling),
            mb(ceiling)
        ),
    }
}

/// Say it once, on the job's own stream. The near-heap-limit callback has no
/// `Job` of its own — it reaches the one installed on this thread, the way
/// `current_isolate` does.
fn heap_say(cancel: &Cancel, text: &str) {
    if cancel.heap_said.swap(true, Ordering::SeqCst) {
        return;
    }
    let line = format!("aetox-rt: {}", text);
    let jp = JOB.with(|c| c.get());
    if jp.is_null() {
        eprintln!("{line}");
        return;
    }
    unsafe { (*jp).err_lines(&line) };
}

/// Say that the job ran out of heap, once, with the numbers in it.
///
/// The terminal event stays `job.killed reason=heap`, which is what the runner
/// and the CLI parse; this line is the part a person reads, and it is why a job
/// stopped for its heap no longer surfaces as `Error: null`.
pub fn heap_stopped(j: &Job, used: Option<usize>) {
    heap_say(&j.cancel, &heap_text(used, j.heap_ceiling()));
}

/// The event-loop half of the heap guard, for the jobs that come back to it.
///
/// Runs where no JS is on the stack — a turn of `pump`, or the moment the entry
/// module has finished. Returns true when the job is out of heap and must stop.
pub fn heap_check(j: &Job) -> bool {
    use std::sync::atomic::Ordering::SeqCst;
    if !j.cancel.heap_out.load(SeqCst) {
        return false;
    }
    let used = j.iso().get_heap_statistics().used_heap_size();
    heap_stopped(j, Some(used));
    j.iso().cancel_terminate_execution();
    true
}

/// Give a freshly built isolate the two guards a job always has: the handle a
/// cancel (or a `terminate()`) reaches through, and the near-heap-limit
/// callback that stops the job instead of letting V8 abort the process. A
/// worker thread calls this too — its isolate is stopped the same way, only
/// from the parent's `worker.terminate()`.
pub(crate) fn guard_isolate(
    isolate: &mut v8::OwnedIsolate,
    cancel: Arc<Cancel>,
    ceiling: usize,
) -> v8::IsolateHandle {
    let handle = isolate.thread_safe_handle();
    if let Ok(mut g) = cancel.handle.lock() {
        *g = Some(handle.clone());
    }
    GUARD.with(|g| {
        *g.borrow_mut() = Some(HeapGuard {
            handle: handle.clone(),
            cancel,
            ceiling,
            ctx: None,
        })
    });
    isolate.add_near_heap_limit_callback(near_limit, std::ptr::null_mut());
    handle
}

// ------------------------------------------------------------------ run

/// Who ran the job, on every `job.*` line: a bug report that cannot name the
/// runtime and its version is a report nobody can reproduce (AETOX-RT-CORE
/// §7.4). `out`/`err` are the user's own bytes and are left alone.
pub const RUNTIME: &str = concat!("aetox-rt ", env!("CARGO_PKG_VERSION"));

pub fn with_runtime(mut v: serde_json::Value) -> serde_json::Value {
    let job_event = v
        .get("ev")
        .and_then(|e| e.as_str())
        .map(|e| e.starts_with("job."))
        .unwrap_or(false);
    if job_event {
        if let Some(o) = v.as_object_mut() {
            o.insert("runtime".into(), serde_json::json!(RUNTIME));
        }
    }
    v
}

thread_local! {
    /// The instant the last `timing` line on this thread was taken. A stage's
    /// own cost is the gap since the one before it, which is the number that
    /// says where a call's milliseconds are; the cumulative figure alone makes
    /// every stage look like the sum of everything before it.
    static TIMING_LAST: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
}

pub fn timing(label: &str, t0: std::time::Instant) {
    if std::env::var_os("AETOX_TIMING").is_some() {
        let now = std::time::Instant::now();
        let prev = TIMING_LAST.with(|c| c.replace(Some(now))).unwrap_or(t0);
        eprintln!(
            "timing {:<12} {:7.2} ms  (+{:6.2})",
            label,
            t0.elapsed().as_secs_f64() * 1000.0,
            now.duration_since(prev).as_secs_f64() * 1000.0
        );
    }
}

/// Start a job's timeline: the first `timing` of the job then reports its own
/// cost rather than the gap since the previous job's last stage.
pub fn timing_mark(t: std::time::Instant) {
    TIMING_LAST.with(|c| c.set(Some(t)));
}



// ---- the audit log -------------------------------------------------------
//
// One JSONL line per grant decision, in the order they were made, in a file the
// host opens once and holds for the life of the process:
//
//   {"ts_ms":1700000000000,"job":1,"kind":"fs","target":"…","decision":"allow","rule":"…"}
//
// `rule` is the grant that matched, and "" when the answer was no. `--audit=`
// on the host line, or the `audit` field of a job spec, names the file; the
// first one wins, so a job cannot point the log somewhere else mid-run.
//
// The fd is the host's and a job cannot write it even with a grant that covers
// the path (`fs_grant` refuses it): a log a job can rewrite is not evidence.

struct AuditFile {
    path: PathBuf,
    real: PathBuf,
    file: Mutex<std::fs::File>,
}

static AUDIT: std::sync::OnceLock<Option<AuditFile>> = std::sync::OnceLock::new();

/// Open the audit file, once. A path that cannot be opened is a stderr line and
/// no log — a job does not fail because a log path is wrong.
pub fn audit_configure(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    let p = PathBuf::from(path);
    let p = if p.is_absolute() {
        p
    } else {
        std::env::current_dir().unwrap_or_default().join(&p)
    };
    let slot = AUDIT.get_or_init(|| {
        match std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&p)
        {
            Ok(f) => {
                let real = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
                Some(AuditFile {
                    path: p.clone(),
                    real,
                    file: Mutex::new(f),
                })
            }
            Err(e) => {
                eprintln!("aetox-rtd: audit {}: {}", p.display(), e);
                None
            }
        }
    });
    match slot {
        Some(a) => {
            if a.path != p {
                eprintln!(
                    "aetox-rtd: audit already open at {}; {} ignored",
                    a.path.display(),
                    p.display()
                );
            }
            true
        }
        None => false,
    }
}

/// The file a job may not write, if a log is open.
fn audit_real() -> Option<&'static Path> {
    AUDIT.get()
        .and_then(|o| o.as_ref())
        .map(|a| a.real.as_path())
}

fn audit_open() -> bool {
    matches!(AUDIT.get(), Some(Some(_)))
}

fn audit_write(line: &str) {
    if let Some(Some(a)) = AUDIT.get() {
        if let Ok(mut f) = a.file.lock() {
            // Append and flush per line: a run that is killed still leaves the
            // decisions it made, which is the whole point of the file.
            let _ = f.write_all(line.as_bytes());
            let _ = f.write_all(b"\n");
            let _ = f.flush();
        }
    }
}

// ---- the prewarm pool ----------------------------------------------------
//
// `{"op":"prewarm","n":k}` arms it. Until that line arrives nothing below
// runs, and a one-file run pays exactly what it paid before — a pool that
// warmed itself on start is the ~26 ms blob a `run <file>` must not buy.
//
// A slot is a thread that already holds an isolate restored from the prelude's
// blob, parked on a channel. It has to be a thread: `v8::OwnedIsolate` is not
// `Send` in crate 158 (the only `unsafe impl Send` in `isolate.rs` is
// `IsolateHandleInner`, and `isolate_group.rs` has its own), so a
// `Mutex<Vec<(usize, OwnedIsolate)>>` in a static does not compile. Letting the
// thread make the isolate and keep it also keeps V8's own rule — an isolate is
// used by one thread — rather than asserting it away.
//
// A slot is never put back after its job. The context, the global and every
// table the script installed live inside that isolate; handing it to the next
// job would leak one job's state — and one job's grants — into another. The
// thread runs one job, drops the isolate with the job's teardown, and exits; the
// replacement is built beside the running job, so the job pays nothing for it.

/// One job handed to a slot thread that already holds an isolate.
struct Queued {
    spec: Box<JobSpec>,
    id: u64,
    cancel: Arc<Cancel>,
    tx: mpsc::Sender<Ev>,
}

struct Slot {
    /// The heap ceiling the isolate was built with. A job is served from the
    /// pool only when its own ceiling is this exact number.
    heap_max: usize,
    tx: mpsc::Sender<Queued>,
}

static POOL: Mutex<Vec<Slot>> = Mutex::new(Vec::new());
/// Slots the pool keeps. 0 until the first `prewarm`, and every job takes the
/// compile path while it is 0.
static POOL_TARGET: AtomicUsize = AtomicUsize::new(0);
/// `--max-pool`, the ceiling on one `prewarm` line (4).
static POOL_CAP: AtomicUsize = AtomicUsize::new(4);
/// The ceiling a prewarmed isolate is built for: the host's `--max-heap` when it
/// was given one, else the protocol's own default (`Limits::default`).
static POOL_HEAP: AtomicUsize = AtomicUsize::new(512 * 1024 * 1024);

pub fn set_max_pool(n: usize) {
    POOL_CAP.store(n.max(1), Ordering::SeqCst);
}

pub fn set_pool_heap(mb: u64) {
    POOL_HEAP.store(
        (mb as usize).saturating_mul(1024 * 1024).max(8 * 1024 * 1024),
        Ordering::SeqCst,
    );
}

/// The ceiling a job is held to, from its spec alone: `spec.limits.heap_mb`,
/// never below the 8 MB floor `Job::heap_ceiling` applies. The pool needs it
/// before a `Job` exists, and one copy is what keeps the two from drifting.
pub fn heap_ceiling_for(spec: &JobSpec) -> usize {
    let mb = spec.limits.clone().unwrap_or_default().heap_mb;
    (mb as usize)
        .saturating_mul(1024 * 1024)
        .max(8 * 1024 * 1024)
}

fn pool_lock() -> std::sync::MutexGuard<'static, Vec<Slot>> {
    // A panic in one job must not empty the pool for the rest of the process.
    POOL.lock().unwrap_or_else(|e| e.into_inner())
}

fn pool_len() -> usize {
    pool_lock().len()
}

/// A slot thread with its isolate already made. Blocks until the isolate exists,
/// because the `prewarmed` answer is a promise the next job can lean on.
fn make_slot(heap_max: usize) -> Option<Slot> {
    let bytes = snapshot_bytes()?;
    let heap_init = (heap_max / 8).max(1024 * 1024);
    let (tx, rx) = mpsc::channel::<Queued>();
    let (ready_tx, ready_rx) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        let mut owned = crate::snapshot::isolate_bytes(
            bytes,
            crate::native::external_references(),
            heap_init,
            heap_max,
        );
        let ctx = new_context(&mut owned);
        let _ = ready_tx.send(());
        if let Ok(q) = rx.recv() {
            if std::env::var_os("AETOX_TIMING").is_some() {
                eprintln!("timing pool-serve job {}", q.id);
            }
            run_job_with(Some((owned, ctx)), *q.spec, q.id, q.cancel, q.tx);
        } else {
            drop(ctx);
            drop(owned);
        }
    });
    ready_rx.recv().ok()?;
    Some(Slot { heap_max, tx })
}

/// Take one slot with this ceiling, if the pool has one.
fn take_slot(heap_max: usize) -> Option<Slot> {
    let mut g = pool_lock();
    let i = g.iter().position(|s| s.heap_max == heap_max)?;
    Some(g.remove(i))
}

/// Put one back beside the job that took it: the job does not wait for it.
fn refill(heap_max: usize) {
    if POOL_TARGET.load(Ordering::SeqCst) == 0 {
        return;
    }
    std::thread::spawn(move || {
        let target = POOL_TARGET.load(Ordering::SeqCst);
        if target == 0 || pool_len() >= target {
            return;
        }
        if let Some(s) = make_slot(heap_max) {
            let mut g = pool_lock();
            if g.len() < target {
                g.push(s);
            }
        }
    });
}

/// Fill the pool to `min(n, --max-pool)` and answer with what it holds.
pub fn prewarm(n: usize) -> usize {
    let target = n.min(POOL_CAP.load(Ordering::SeqCst).max(1));
    POOL_TARGET.store(target, Ordering::SeqCst);
    let heap_max = POOL_HEAP.load(Ordering::SeqCst);
    {
        // A smaller `prewarm` than the pool already holds drops the extras: a
        // slot whose Sender goes away wakes with Err and takes its isolate with
        // it, so the threads do not pile up across calls.
        let mut g = pool_lock();
        while g.len() > target {
            g.pop();
        }
    }
    // Side by side: the first job is waiting for the first of them, not for all.
    // V8 refusing the blob leaves the pool empty, and every job compiles the
    // prelude itself, which is where it was before.
    let making: Vec<_> = (pool_len()..target).map(|_| std::thread::spawn(move || make_slot(heap_max))).collect();
    for m in making {
        if let Ok(Some(s)) = m.join() {
            pool_lock().push(s);
        }
    }
    pool_len().min(target)
}

pub fn run_job(spec: JobSpec, id: u64, cancel: Arc<Cancel>, tx: mpsc::Sender<Ev>) {
    if POOL_TARGET.load(Ordering::SeqCst) > 0 {
        let heap_max = heap_ceiling_for(&spec);
        if std::env::var_os("AETOX_TIMING").is_some() {
            let held: Vec<usize> = pool_lock().iter().map(|s| s.heap_max).collect();
            eprintln!(
                "timing pool-look  job {} wants {} pool {:?} (target {})",
                id,
                heap_max,
                held,
                POOL_TARGET.load(Ordering::SeqCst)
            );
        }
        if let Some(slot) = take_slot(heap_max) {
            refill(heap_max);
            let q = Queued {
                spec: Box::new(spec),
                id,
                cancel,
                tx,
            };
            match slot.tx.send(q) {
                Ok(()) => return,
                // The slot's thread went away between the take and the send.
                // Nothing ran, so the job takes the ordinary path.
                Err(mpsc::SendError(q)) => return run_job_with(None, *q.spec, q.id, q.cancel, q.tx),
            }
        }
    }
    run_job_with(None, spec, id, cancel, tx)
}

// ---- the realm: one isolate kept across the jobs of a session -------------
//
// A one-file run and a session ask different questions of this runtime. A run
// wants one isolate, one job, and the memory back afterwards; a session asks
// the same file fifty times an hour and, without a realm, pays for V8's
// startup, the prelude and the module graph on every call. `stateful` on a job
// says which question it is — the host line's `--stateful` (or `AETOX_STATEFUL`)
// is the default a CLI sets for a session, and the field itself wins over it.
//
// A realm is kept under the key `(cwd, allow, heap_max)`: the directory the
// graph resolves against, what its code may touch, and the ceiling V8 fixes
// when the isolate is made. A job whose key differs gets a realm of its own;
// the process keeps two and retires the one used longest ago.
//
// What a kept realm promises, and what it does not:
//
//   * every call runs its entry, and every project file behind it, from what is
//     on disk now. A session is an agent that edits a file and runs it again:
//     answering the second run from the first one's module table reports `ok`
//     for code that never ran (`module::settle_realm`);
//   * a package — `node_modules` or the store — that is already evaluated is not
//     loaded again, unless one of its files changed, it reached back into a
//     project file, or one of them failed part way. Any of those empties the
//     whole table, because a kept module holds its own imports by reference and
//     cannot be given a new one;
//   * `globalThis` and the built-in prototypes are the realm's, so what one call
//     writes there the next one sees. A caller that wants neither asks for
//     `stateful: false` (`aetox-rt mcp --clean`);
//   * a job stopped by its timeout is stopped with `TerminateExecution`, which
//     V8 cannot undo: the realm goes with it and the next call builds a new one
//     with an empty module graph. That is the same loss a killed `vm` context
//     has in node, and it is not claimed otherwise;
//   * the ceiling is the realm's, fixed when it was built. A stateful job's
//     `max_heap_mb` is therefore the session's peak, not a per-call one, and a
//     second ceiling is a second realm;
//   * everything that is a descriptor stays per job and is torn down as it
//     always was: sockets, files, children, workers, timers. A realm keeps
//     code, never a handle.

/// A file's size and modification time: what says a kept module is still the
/// file on disk.
/// The third number is when the file came to be (Windows) or its inode last
/// changed (elsewhere). npm's archives give every file one modification time,
/// so a version bump that leaves a file's length alone leaves the first two
/// numbers alone as well.
pub type FileStamp = (u64, u64, u64);

pub fn file_stamp(p: &Path) -> Option<FileStamp> {
    stamp_and_kind(p).map(|(s, _)| s)
}

/// Whether anything about the file is younger than a second.
pub fn stamped_just_now(s: &FileStamp) -> bool {
    let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) else { return true };
    // The units each `stamp_and_kind` below answers in: 100 ns since 1601 on
    // Windows, ns since 1970 elsewhere.
    #[cfg(windows)]
    let (now, second) = ((now.as_nanos() / 100) as u64 + 116_444_736_000_000_000, 10_000_000);
    #[cfg(not(windows))]
    let (now, second) = (now.as_nanos() as u64, 1_000_000_000);
    s.1.max(s.2) > now.saturating_sub(second)
}

/// The stamp of a regular file that is not a link; nothing for anything else.
pub fn plain_stamp(p: &Path) -> Option<FileStamp> {
    stamp_and_kind(p).filter(|(_, plain)| *plain).map(|(s, _)| s)
}

#[cfg(not(windows))]
fn stamp_and_kind(p: &Path) -> Option<(FileStamp, bool)> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::symlink_metadata(p).ok()?;
    let ns = |s: i64, n: i64| (s as u64).wrapping_mul(1_000_000_000).wrapping_add(n as u64);
    Some(((m.len(), ns(m.mtime(), m.mtime_nsec()), ns(m.ctime(), m.ctime_nsec())), m.is_file()))
}

/// A session asks this of every package file on every call, and
/// `std::fs::metadata` opens each one to answer: 5 ms for zod's modules, most of
/// the call. This query opens nothing. The loader's paths have their links
/// followed already, which is the one thing it would not do.
#[cfg(windows)]
fn stamp_and_kind(p: &Path) -> Option<(FileStamp, bool)> {
    const DIRECTORY: u32 = 0x10;
    const REPARSE_POINT: u32 = 0x400;
    use std::os::windows::ffi::OsStrExt;
    #[repr(C)]
    #[derive(Default)]
    struct AttributeData {
        attributes: u32,
        created: [u32; 2],
        accessed: [u32; 2],
        written: [u32; 2],
        size_high: u32,
        size_low: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileAttributesExW(name: *const u16, level: i32, out: *mut AttributeData) -> i32;
    }
    let name: Vec<u16> = p.as_os_str().encode_wide().chain([0]).collect();
    let mut d = AttributeData::default();
    if unsafe { GetFileAttributesExW(name.as_ptr(), 0, &mut d) } == 0 {
        return None;
    }
    let wide = |high: u32, low: u32| (u64::from(high) << 32) | u64::from(low);
    let stamp = (wide(d.size_high, d.size_low), wide(d.written[1], d.written[0]), wide(d.created[1], d.created[0]));
    Some((stamp, d.attributes & (DIRECTORY | REPARSE_POINT) == 0))
}

/// A package module V8 compiled from its file: what `modcache` stores of it.
pub struct Compiled {
    pub abs: PathBuf,
    pub stamps: crate::modcache::Stamps,
    pub text: String,
    pub script: CompiledScript,
}

pub enum CompiledScript {
    Esm(v8::Global<v8::UnboundModuleScript>),
    Cjs(v8::Global<v8::UnboundScript>),
}

/// Turn what a job compiled into entries. After the job's answer, so nobody
/// waits for it; after its code ran, so the bytecode has the functions it used.
fn pack(iso: &mut v8::OwnedIsolate, made: Vec<Compiled>, store: &Path) {
    let units = {
        let scope = std::pin::pin!(v8::HandleScope::new(iso));
        let scope = &mut scope.init();
        made.into_iter()
            .filter_map(|c| {
                use crate::modcache::Kind;
                let (kind, code) = match &c.script {
                    CompiledScript::Esm(s) => (Kind::Esm, v8::Local::new(scope, s).create_code_cache()?),
                    CompiledScript::Cjs(s) => (Kind::Cjs, v8::Local::new(scope, s).create_code_cache()?),
                };
                Some((c.abs, kind, c.stamps, crate::modcache::Unit { text: c.text, code: code.to_vec() }))
            })
            .collect()
    };
    crate::modcache::put(units, store);
}

/// One graph of packages linked and not run (`module::rehearse`), with what says
/// they are still the files on disk. Two graphs share no module.
pub struct Linked {
    pub modules: HashMap<PathBuf, v8::Global<v8::Module>>,
    pub mod_ids: HashMap<i32, PathBuf>,
    pub stamps: Arc<HashMap<PathBuf, FileStamp>>,
}

/// The module tables a realm keeps between jobs. Every map here holds V8
/// globals, so all of them are dropped before the isolate they point into.
#[derive(Default)]
pub struct RealmTables {
    modules: HashMap<PathBuf, v8::Global<v8::Module>>,
    cjs: HashMap<PathBuf, v8::Global<v8::Object>>,
    cjs_by_sid: HashMap<u32, (PathBuf, v8::Global<v8::Value>)>,
    /// What each kept package file looked like when it was read.
    stamps: HashMap<PathBuf, FileStamp>,
    /// The packages in the table cannot be trusted for another call.
    tainted: bool,
    linked: Vec<Linked>,
    /// Script id to file: a stack trace from a cached module in a later call
    /// still names the line the person wrote.
    mod_ids: HashMap<i32, PathBuf>,
    abs_by_display: HashMap<String, PathBuf>,
    /// A job's script ids start at 1; a realm's table carries the ids it has
    /// already used, so the counter has to carry on or two scripts would share
    /// an id and a trace would point at the wrong file.
    next_sid: i32,
}

/// One realm, whole. The field order is the drop order and it is load-bearing:
/// the tables and the context are V8 globals and must go before the isolate.
pub struct Realm {
    tables: RealmTables,
    ctx: v8::Global<v8::Context>,
    iso: v8::OwnedIsolate,
}

/// The three things that make a realm legal for a job. Two jobs that differ in
/// any of them are two realms: the cwd is what the graph resolves against, the
/// grants are what its code may touch, and the ceiling is fixed at isolate
/// creation.
#[derive(Clone, PartialEq, Eq)]
struct RealmKey {
    cwd: String,
    allow: String,
    heap_max: usize,
}

fn realm_key(spec: &JobSpec) -> RealmKey {
    let a = &spec.allow;
    let one = |v: &Vec<String>| v.join("\u{1f}");
    RealmKey {
        cwd: job_cwd(spec).display().to_string(),
        allow: format!(
            "{}\u{1e}{}\u{1e}{}\u{1e}{}\u{1e}{}",
            one(&a.fs),
            one(&a.net),
            one(&a.env),
            one(&a.run),
            one(&a.native)
        ),
        heap_max: heap_ceiling_for(spec),
    }
}

/// A realm's thread and when it was last asked for. The isolate lives on that
/// thread — V8 is used by one thread at a time — so the registry holds a
/// channel and never an isolate, which is also why a retired realm is a
/// dropped Sender and not a value somebody has to go and free.
struct RealmSlot {
    key: RealmKey,
    tx: mpsc::Sender<Queued>,
    used: u64,
}

static REALMS: Mutex<Vec<RealmSlot>> = Mutex::new(Vec::new());
/// How many realms a process keeps, `--max-realms`: two, so a session that
/// alternates between two projects does not rebuild V8 per call, and a third
/// costs the least recently used one.
static REALM_CAP: AtomicUsize = AtomicUsize::new(2);
/// The order realms were last used in.
static REALM_USE: AtomicU64 = AtomicU64::new(0);
/// The host line's default for "is this job a session job"; a job's own field
/// wins, so one host can serve both kinds.
static STATE_DEFAULT: AtomicBool = AtomicBool::new(false);

pub fn set_realm_cap(n: usize) {
    REALM_CAP.store(n.max(1), Ordering::SeqCst);
}

pub fn set_stateful_default(on: bool) {
    STATE_DEFAULT.store(on, Ordering::SeqCst);
}

pub fn stateful_default() -> bool {
    STATE_DEFAULT.load(Ordering::SeqCst)
}

/// Whether this job keeps its realm. A field the caller sent decides; a job
/// that says nothing takes the host line's default.
fn stateful(spec: &JobSpec) -> bool {
    spec.stateful.unwrap_or_else(stateful_default)
}

fn realms_lock() -> std::sync::MutexGuard<'static, Vec<RealmSlot>> {
    REALMS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The sender of the realm this key names: the one already kept, else a new
/// thread, with the least recently used realm retired to make room.
fn realm_for(key: RealmKey, warm: Option<&JobSpec>) -> mpsc::Sender<Queued> {
    let mut g = realms_lock();
    let stamp = REALM_USE.fetch_add(1, Ordering::SeqCst) + 1;
    if let Some(i) = g.iter().position(|s| s.key == key) {
        g[i].used = stamp;
        return g[i].tx.clone();
    }
    let cap = REALM_CAP.load(Ordering::SeqCst).max(1);
    while g.len() >= cap {
        let Some(i) = g
            .iter()
            .enumerate()
            .min_by_key(|(_, s)| s.used)
            .map(|(i, _)| i)
        else {
            break;
        };
        // Dropping the Sender ends that realm's thread: its `recv` answers
        // Err, the loop exits, and `Realm`'s field order takes the globals
        // down before the isolate.
        g.remove(i);
    }
    let heap_max = key.heap_max;
    let (tx, rx) = mpsc::channel::<Queued>();
    let warm = warm.cloned();
    std::thread::spawn(move || realm_thread(rx, heap_max, warm));
    g.push(RealmSlot {
        key,
        tx: tx.clone(),
        used: stamp,
    });
    tx
}

/// Forget a realm whose thread is gone: the next job for its key builds one.
fn forget_realm(key: &RealmKey) {
    realms_lock().retain(|s| &s.key != key);
}

fn new_context(iso: &mut v8::OwnedIsolate) -> v8::Global<v8::Context> {
    let scope = std::pin::pin!(v8::HandleScope::new(iso));
    let scope = &mut scope.init();
    let context = v8::Context::new(scope, Default::default());
    v8::Global::new(scope, context)
}

/// Build the realm a session's calls will ask for, before the first one does.
/// Its thread makes the isolate; nobody waits for it.
pub fn warm_realm(spec: &JobSpec) {
    drop(realm_for(realm_key(spec), Some(spec)));
}

/// Jobs handed to a realm that its thread has not taken up yet: what a rehearsal
/// looks at to know it is in somebody's way.
static WAITING: AtomicUsize = AtomicUsize::new(0);

pub fn somebody_waits() -> bool {
    WAITING.load(Ordering::SeqCst) > 0
}

/// One realm's whole life: build the isolate, then serve jobs on this thread
/// until the sender goes away or a job leaves V8 terminated.
fn realm_thread(rx: mpsc::Receiver<Queued>, heap_max: usize, warm: Option<JobSpec>) {
    let Some(mut realm) = make_realm(heap_max) else {
        return;
    };
    if let Some(spec) = warm {
        let mut fit = rehearse(&mut realm, spec.clone());
        if fit && !somebody_waits() {
            // All of V8's startup is in memory now and a call needs a third of
            // it. Going through the motions once more, with the rest given back,
            // leaves what a call touches.
            crate::ahead::rest();
            fit = rehearse(&mut realm, spec);
        }
        if !fit {
            // Its isolate was stopped. A call may be in the channel already, so
            // this thread stays and serves it from another.
            match make_realm(heap_max) {
                Some(r) => realm = r,
                None => return,
            }
        }
    }
    while let Ok(q) = rx.recv() {
        WAITING.fetch_sub(1, Ordering::SeqCst);
        let t_job = Instant::now();
        timing_mark(t_job);
        let keep = run_in(
            &mut realm.iso,
            Some(&realm.ctx),
            Some(&mut realm.tables),
            *q.spec,
            q.id,
            q.cancel,
            q.tx,
            true,
            t_job,
        );
        if !keep {
            break;
        }
    }
}

/// Run the job that is nobody's, for what it leaves warm. Its events go to a
/// channel nobody reads. Answers whether the realm can still be used.
fn rehearse(realm: &mut Realm, mut spec: JobSpec) -> bool {
    spec.entry = crate::ahead::REHEARSAL.into();
    let t_job = Instant::now();
    timing_mark(t_job);
    let (tx, _) = mpsc::channel();
    run_in(&mut realm.iso, Some(&realm.ctx), Some(&mut realm.tables), spec, 0, Cancel::new(), tx, true, t_job)
}

fn make_realm(heap_max: usize) -> Option<Realm> {
    let bytes = snapshot_bytes()?;
    let heap_init = (heap_max / 8).max(1024 * 1024);
    let mut iso = crate::snapshot::isolate_bytes(
        bytes,
        crate::native::external_references(),
        heap_init,
        heap_max,
    );
    // Per isolate, once: the callbacks a module reaches through, and the two
    // profilers, which belong to an isolate and would be detached by the next
    // job's teardown.
    iso.add_near_heap_limit_callback(near_limit, std::ptr::null_mut());
    iso.set_host_initialize_import_meta_object_callback(crate::module::import_meta_cb);
    iso.set_host_import_module_dynamically_callback(crate::module::dyn_import_cb);
    iso.set_promise_reject_callback(crate::module::promise_reject_cb);
    crate::inspector::attach(&mut iso);
    crate::coverage::attach(&mut iso);
    let ctx = new_context(&mut iso);
    Some(Realm {
        tables: RealmTables::default(),
        ctx,
        iso,
    })
}

/// Hand a job to the realm its key names. A realm whose thread is gone (it was
/// retired, or it died with a terminated job) is replaced; if even a fresh one
/// cannot take the job, it runs the way it would without a session — slower,
/// never skipped.
fn run_job_realm(spec: JobSpec, id: u64, cancel: Arc<Cancel>, tx: mpsc::Sender<Ev>) {
    let key = realm_key(&spec);
    let first = realm_for(key.clone(), None);
    WAITING.fetch_add(1, Ordering::SeqCst);
    let q = Queued {
        spec: Box::new(spec),
        id,
        cancel,
        tx,
    };
    match first.send(q) {
        Ok(()) => crate::ahead::look_at_linked(id),
        Err(mpsc::SendError(q)) => {
            forget_realm(&key);
            match realm_for(key, None).send(q) {
                Ok(()) => {}
                Err(mpsc::SendError(q)) => {
                    WAITING.fetch_sub(1, Ordering::SeqCst);
                    run_job_with(None, *q.spec, q.id, q.cancel, q.tx)
                }
            }
        }
    }
}

/// Start one job: a session job goes to its realm's thread and this thread is
/// free again at once; every other job gets a thread of its own, which is what
/// a one-file run has always done.
pub fn start_job(id: u64, spec: JobSpec, cancel: Arc<Cancel>, tx: mpsc::Sender<Ev>) {
    if stateful(&spec) {
        run_job_realm(spec, id, cancel, tx);
        return;
    }
    std::thread::spawn(move || run_job(spec, id, cancel, tx));
}

/// Everything a job owes before a line of its code runs: the audit file, the
/// per-job tables, the `Job` itself and the `job.start` event the caller waits
/// for. Answers the pointer this thread's job is installed under.
fn open_job(
    spec: &JobSpec,
    id: u64,
    cancel: Arc<Cancel>,
    tx: mpsc::Sender<Ev>,
    t_job: Instant,
) -> *mut Job {
    // The audit log a spec names is opened before anything in the job can make
    // a decision; the host line's `--audit=` has usually opened it already.
    if let Some(p) = &spec.audit {
        audit_configure(p);
    }
    crate::loader::clear_probes();
    // Only a session says which kind of realm it wants (`JobSpec::stateful`), and
    // only between a session's jobs does somebody else change the tree.
    if spec.stateful.is_some() {
        crate::loader::new_call();
    }
    crate::vm::clear();
    crate::module::clear_rejects();
    // A frame kept for the previous job on this thread is the previous job's
    // line. The kill of this one must not read it.
    clear_kill_frame();
    let boxed = Job::new(spec, id, cancel, tx.clone());
    timing("job-new", t_job);
    if spec.deterministic.is_none() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64() * 1000.0)
            .unwrap_or(0.0);
        boxed.clock.set(now);
        boxed.clock_base.set(now);
    }
    let jp: *mut Job = Box::into_raw(boxed);
    install_job(jp);
    tx.send(Ev::Line(
        json!({"v":0,"ev":"job.start","id":id}).to_string(),
    ))
    .ok();
    timing("job.start", t_job);
    jp
}

// Eight inputs from four layers — the isolate, the realm, the job's spec, and
// the channel/timing it answers on — and a struct would rename them without
// removing one.
#[allow(clippy::too_many_arguments)]
/// One job on an isolate that already exists, in `ctx_global` when somebody made
/// a context for it ahead of time. `iso` is the job's own when `tables` is
/// `None`, and a session's when it is `Some`: the realm's tables seed this job's
/// module table, and what the job adds goes back to them.
///
/// Answers whether the isolate can take another job. A terminated isolate
/// cannot: `TerminateExecution` leaves every script in it dead, so the caller
/// drops the realm and the next call builds a new one.
fn run_in(
    iso: &mut v8::OwnedIsolate,
    ctx_global: Option<&v8::Global<v8::Context>>,
    mut tables: Option<&mut RealmTables>,
    spec: JobSpec,
    id: u64,
    cancel: Arc<Cancel>,
    tx: mpsc::Sender<Ev>,
    from_snapshot: bool,
    t_job: Instant,
) -> bool {
    JOBRUNS.fetch_add(1, Ordering::SeqCst);
    let jp = open_job(&spec, id, cancel.clone(), tx.clone(), t_job);
    let limits = spec.limits.clone().unwrap_or_default();
    let heap_max = unsafe { &*jp }.heap_ceiling();
    let key = tables.is_some().then(|| realm_key(&spec));
    // The realm's tables become this job's, and the job's are what the realm is
    // set back from at the end.
    if let Some(t) = tables.as_deref_mut() {
        let j = unsafe { &*jp };
        *j.modules.borrow_mut() = std::mem::take(&mut t.modules);
        *j.cjs.borrow_mut() = std::mem::take(&mut t.cjs);
        *j.cjs_by_sid.borrow_mut() = std::mem::take(&mut t.cjs_by_sid);
        *j.stamps.borrow_mut() = std::mem::take(&mut t.stamps);
        j.tainted.set(t.tainted);
        *j.linked.borrow_mut() = std::mem::take(&mut t.linked);
        j.keeps_realm.set(true);
        *j.mod_ids.borrow_mut() = std::mem::take(&mut t.mod_ids);
        *j.abs_by_display.borrow_mut() = std::mem::take(&mut t.abs_by_display);
        j.next_sid.set(t.next_sid);
        timing("seed", t_job);
    }

    let iso_ptr: *mut v8::Isolate = &mut **iso;
    unsafe { &*jp }.isolate.set(iso_ptr);
    let handle = iso.thread_safe_handle();
    if let Ok(mut g) = cancel.handle.lock() {
        *g = Some(handle.clone());
    }
    GUARD.with(|g| {
        *g.borrow_mut() = Some(HeapGuard {
            handle: handle.clone(),
            cancel: cancel.clone(),
            ceiling: heap_max,
            ctx: None,
        })
    });
    crate::napi::async_work::install(unsafe { &*jp }.napi.clone());

    // The host's own time limit, enforced off the isolate thread.
    let limit = crate::watchdog::arm(limits.timeout_ms, &cancel, &handle);

    let outcome: Option<serde_json::Value>;
    {
        let scope = std::pin::pin!(v8::HandleScope::new(iso));
        let scope = &mut scope.init();
        let context = match ctx_global {
            // The realm's context, re-entered: the prelude and every module
            // in the table are already in it.
            Some(g) => v8::Local::new(scope, g),
            None => v8::Context::new(scope, Default::default()),
        };
        GUARD.with(|g| {
            if let Some(gg) = g.borrow_mut().as_mut() {
                gg.ctx = Some(v8::Global::new(scope, context));
            }
        });
        timing("context", t_job);
        crate::inspector::context_created(scope, context);
        crate::coverage::context_created(scope, context);
        crate::coverage::start();
        let scope = &mut v8::ContextScope::new(scope, context);
        // `--inspect-brk` holds the program here, before the entry module is
        // even compiled, so the debugger that attaches sees the first line.
        crate::inspector::wait_for_debugger(scope, limits.timeout_ms);
        outcome = run(scope, &spec, id, from_snapshot);
        // The numbers are taken while the scope the program ran in is still
        // open: after this block the isolate is on its way out.
        crate::coverage::finish(scope);
        timing("execute", t_job);
    }

    // A profiler that was attached once for the realm must not be detached by
    // one job in the middle of it; a job's own isolate detaches as it always
    // has, before it is dropped.
    if key.is_none() {
        crate::inspector::detach();
        crate::coverage::detach();
    }
    drop(limit);
    if let Ok(mut g) = cancel.handle.lock() {
        *g = None;
    }
    GUARD.with(|g| *g.borrow_mut() = None);
    {
        let j = unsafe { &*jp };
        // Every socket this job opened is closed here, after the loop has
        // stopped draining: a job that ends with a server still listening must
        // not leave a thread (or a bound port) behind for the next job.
        j.net.close_all();
        // File operations in flight finish before the isolate goes: one that
        // outlived it would push at a queue with no reader, and one holding an
        // fd keeps a handle open for the next job in this process.
        crate::native::cancel_fetches(j.id);
        j.io.close_all();
        crate::native::close_job_fds(j.id);
        // A codec a job opened and never finished holds its dictionaries; the
        // ids are process-wide, so one process running many jobs would keep one
        // per forgotten stream.
        crate::zlib::free_all();
        // Nothing an addon owns outlives its isolate: pending async work is
        // cancelled (its worker stops calling back in), then every env runs its
        // cleanup hooks and finalizers while V8 is still alive.
        let left = crate::napi::job_end();
        if left > 0 {
            j.err_lines(&format!(
                "aetox-rt: native: async work still pending at job end ({} cancelled)",
                left
            ));
        }
        crate::native::kill_children();
        // A worker thread of this job would otherwise outlive it, spinning in
        // an isolate nobody drains.
        crate::worker::kill_all(j);
        j.pending.borrow_mut().clear();
        if let Some(t) = tables {
            // What the job added is the realm's from here: the modules it
            // loaded, the ids their scripts got, the display name a stack
            // trace in the next call will need.
            t.modules = std::mem::take(&mut *j.modules.borrow_mut());
            t.cjs = std::mem::take(&mut *j.cjs.borrow_mut());
            t.cjs_by_sid = std::mem::take(&mut *j.cjs_by_sid.borrow_mut());
            t.stamps = std::mem::take(&mut *j.stamps.borrow_mut());
            t.tainted = j.tainted.get();
            t.linked = std::mem::take(&mut *j.linked.borrow_mut());
            t.mod_ids = std::mem::take(&mut *j.mod_ids.borrow_mut());
            t.abs_by_display = std::mem::take(&mut *j.abs_by_display.borrow_mut());
            t.next_sid = j.next_sid.get();
        } else {
            j.modules.borrow_mut().clear();
        }
    }
    let (made, store, imports) = {
        let j = unsafe { &*jp };
        let imports = std::mem::take(&mut *j.imports.borrow_mut());
        (std::mem::take(&mut *j.compiled.borrow_mut()), j.store.clone(), (j.cwd.clone(), imports))
    };
    clear_job();
    timing("job-end", t_job);
    unsafe {
        drop(Box::from_raw(jp));
    }
    // A terminated job takes its realm with it. Both flags are set by the code
    // that asks V8 to stop, so neither can be a job that simply ended: a job
    // that timed out or was cancelled, and a job the heap guard stopped, left
    // scripts in the isolate that can never run again.
    let keep = !(cancel.timed_out.load(Ordering::SeqCst)
        || cancel.heap_out.load(Ordering::SeqCst)
        || cancel.cancelled.load(Ordering::SeqCst));
    // Forgotten before `Done`: that event is what lets the next job start, and
    // one handed to a realm on its way out is a job nobody runs or answers.
    if let (false, Some(k)) = (keep, &key) {
        forget_realm(k);
    }
    // A terminated isolate can run nothing more, this included.
    let packs = keep && !made.is_empty();
    if packs {
        crate::modcache::expect();
    }
    let t_resp = std::time::Instant::now();
    if let Some(ev) = outcome {
        tx.send(Ev::Line(with_runtime(ev).to_string())).ok();
    }
    tx.send(Ev::Done).ok();
    timing("respond", t_resp);
    JOBTOTAL_NS.fetch_add(t_job.elapsed().as_nanos() as u64, Ordering::SeqCst);
    if packs {
        pack(iso, made, &store);
        timing("pack", t_resp);
    }
    if !imports.1.is_empty() {
        crate::ahead::remember(&imports.0, imports.1);
    }

    keep
}

/// One job on one isolate of its own. `owned` is a prewarmed isolate from the
/// pool; `None` makes one here, which is the only path a process without
/// `prewarm` takes.
pub fn run_job_with(
    warm: Option<(v8::OwnedIsolate, v8::Global<v8::Context>)>,
    spec: JobSpec,
    id: u64,
    cancel: Arc<Cancel>,
    tx: mpsc::Sender<Ev>,
) {
    let t_job = std::time::Instant::now();
    timing_mark(t_job);
    let heap_max = heap_ceiling_for(&spec);
    let heap_init = (heap_max / 8).max(1024 * 1024);

    // The prelude's context is the same in every job, so once one job has paid
    // for it the process keeps it as a V8 startup blob and every later job
    // starts from that: 1.8-2.1 ms per job against 4.6-5.7 ms measured, blob and
    // numbers in docs/reports/2026-12-08-prelude-snapshot.md. The first job
    // stays on the old path on purpose — a one-file run must not pay the ~26 ms
    // the blob costs to build.
    let jobs = JOBS.fetch_add(1, Ordering::SeqCst) + 1;
    let blob = if jobs >= 2 || cfg!(feature = "embedded-snapshot") {
        snapshot_bytes()
    } else {
        None
    };
    let mut from_snapshot = blob.is_some();
    // Owned so the drop can be timed: `teardown` is the number the per-file
    // floor is made of, and a borrow would put it past the end of the function
    // where nothing can measure it.
    let mut ctx = None;
    let mut owned = match warm {
        // A prewarmed isolate was restored from the same blob, and its context
        // is already made: the job starts at its own file.
        Some((iso, c)) => {
            from_snapshot = true;
            ctx = Some(c);
            iso
        }
        None => match blob {
            Some(bytes) => crate::snapshot::isolate_bytes(
                bytes,
                crate::native::external_references(),
                heap_init,
                heap_max,
            ),
            None => {
                let params = v8::CreateParams::default().heap_limits(heap_init, heap_max);
                v8::Isolate::new(params)
            }
        },
    };
    // `--inspect`: the session lives on this thread, because every V8 call the
    // inspector makes has to be made from here. Nothing happens when the flag
    // was not given.
    crate::inspector::attach(&mut owned);
    // `--coverage`: the profiler's session, made here because the isolate is
    // here, and started before any script of the job compiles.
    crate::coverage::attach(&mut owned);
    owned.add_near_heap_limit_callback(near_limit, std::ptr::null_mut());
    owned.set_host_initialize_import_meta_object_callback(crate::module::import_meta_cb);
    owned.set_host_import_module_dynamically_callback(crate::module::dyn_import_cb);
    owned.set_promise_reject_callback(crate::module::promise_reject_cb);
    timing("isolate", t_job);

    run_in(
        &mut owned,
        ctx.as_ref(),
        None,
        spec,
        id,
        cancel,
        tx,
        from_snapshot,
        t_job,
    );
    let t_teardown = std::time::Instant::now();
    // A global belongs to its isolate and goes first.
    drop(ctx);
    drop(owned);
    TEARDOWN_NS.fetch_add(t_teardown.elapsed().as_nanos() as u64, Ordering::SeqCst);
    timing("drop-iso", t_teardown);
}

pub fn run(
    scope: &mut v8::PinScope,
    spec: &JobSpec,
    id: u64,
    from_snapshot: bool,
) -> Option<serde_json::Value> {
    crate::module::execute(scope, spec, id, from_snapshot)
}
