//! `--inspect`: the Chrome DevTools Protocol endpoint a debugger attaches to.
//!
//! Two halves that never share a V8 handle. The socket half is a listener and
//! one reader thread per connection; it speaks HTTP for `/json/list` and RFC
//! 6455 for `/devtools/page/<id>`, and it knows nothing about the isolate. The
//! isolate half is created on the isolate's own thread and is the only code
//! that touches `v8::inspector`; messages reach it through a channel, and while
//! the program is running an `request_interrupt` is what makes the isolate
//! thread look at the queue — the same road the timeout takes to stop a job.
//!
//! A client that never connects costs one idle thread: no isolate call, no
//! socket write, nothing on the program's path.

use std::cell::{Cell, RefCell};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use v8::inspector::{
    Channel, ChannelImpl, StringBuffer, StringView, V8Inspector, V8InspectorClient,
    V8InspectorClientImpl, V8InspectorClientTrustLevel, V8InspectorSession,
};

/// Where `--inspect` said to listen and whether to stop before the first line.
#[derive(Debug, Clone)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub brk: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            host: "127.0.0.1".to_string(),
            port: 9229,
            brk: false,
        }
    }
}

/// `[host:]port`, with Node's defaults: no value is 9229 on loopback, a bare
/// number is a port on loopback, and `host:port` names both.
fn parse_addr(v: Option<&str>) -> (String, u16) {
    let d = Config::default();
    let Some(v) = v.map(str::trim).filter(|v| !v.is_empty()) else {
        return (d.host, d.port);
    };
    match v.rsplit_once(':') {
        Some((h, p)) => {
            let port = p.parse::<u16>().unwrap_or(d.port);
            let host = if h.is_empty() { d.host } else { h.to_string() };
            (host, port)
        }
        None => match v.parse::<u16>() {
            Ok(port) => (d.host, port),
            Err(_) => (d.host, d.port),
        },
    }
}

/// Take `--inspect[=host:port]` and `--inspect-brk[=host:port]` out of the
/// argument list wherever they appear, so both `aetox-rt --inspect run app.mjs`
/// and `aetox-rt run --inspect app.mjs` mean the same thing and neither reaches
/// the `run` parser, which would refuse an unknown flag.
pub fn take_flags(argv: &mut Vec<String>) -> Option<Config> {
    let mut cfg: Option<Config> = None;
    let mut keep: Vec<String> = Vec::with_capacity(argv.len());
    let mut it = std::mem::take(argv).into_iter();
    if let Some(prog) = it.next() {
        keep.push(prog);
    }
    for a in it {
        let (name, val) = match a.split_once('=') {
            Some((n, v)) => (n, Some(v)),
            None => (a.as_str(), None),
        };
        match name {
            "--inspect" | "--inspect-brk" => {
                let (host, port) = parse_addr(val);
                cfg = Some(Config {
                    host,
                    port,
                    brk: name == "--inspect-brk",
                });
            }
            _ => keep.push(a),
        }
    }
    *argv = keep;
    cfg
}

static CONFIG: Mutex<Option<Config>> = Mutex::new(None);

/// Remember what the command line asked for, for the `run` path to pick up.
pub fn remember(cfg: Option<Config>) {
    *CONFIG.lock().unwrap() = cfg;
}

pub fn configured() -> Option<Config> {
    CONFIG.lock().unwrap().clone()
}

// ---- the socket half ------------------------------------------------------

/// What the isolate thread and the socket threads both need: the one live
/// WebSocket, the inbound queue, and the handle used to wake the isolate.
struct Shared {
    host: String,
    port: u16,
    id: String,
    title: String,
    url: String,
    /// The writer of the connection that is currently the debugger. A message
    /// with no connection here is dropped: nothing is listening.
    out: Mutex<Option<TcpStream>>,
    /// Which connection owns `out`; a closing connection only clears its own.
    generation: AtomicU64,
    inbound: mpsc::Sender<Vec<u8>>,
    /// Set on the isolate thread once a session exists, taken back before the
    /// isolate is dropped. The lock is what makes that handover safe: the
    /// reader thread cannot be inside `request_interrupt` while it is cleared.
    isolate: Mutex<Option<v8::IsolateHandle>>,
    /// A client has said `Debugger.enable` (or asked us to run), so a pause we
    /// schedule will reach somebody.
    attached: AtomicBool,
    /// The isolate thread is already reading the queue (paused, or waiting for
    /// a debugger). No interrupt is wanted then: V8 delivers an interrupt at
    /// the next safe point, which can be outside JavaScript, and a break
    /// delivered there has no call frames to show.
    pumping: AtomicBool,
}

impl Shared {
    fn send_text(&self, payload: &[u8]) {
        let mut g = self.out.lock().unwrap();
        if let Some(s) = g.as_mut() {
            if write_frame(s, payload).is_err() {
                *g = None;
            }
        }
    }

}

struct ServerState {
    shared: Arc<Shared>,
}

static SERVER: Mutex<Option<Arc<Shared>>> = Mutex::new(None);
static INBOUND: Mutex<Option<mpsc::Receiver<Vec<u8>>>> = Mutex::new(None);

/// Bind, start accepting, and answer with the port actually bound (9229 unless
/// `--inspect=host:port` said otherwise; port 0 gets a free one).
pub fn start(cfg: &Config, entry: &str, cwd: &str) -> Result<String, String> {
    let listener = TcpListener::bind((cfg.host.as_str(), cfg.port))
        .map_err(|e| format!("{}:{}: {}", cfg.host, cfg.port, e))?;
    let port = listener
        .local_addr()
        .map(|a| a.port())
        .unwrap_or(cfg.port);
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let shared = Arc::new(Shared {
        host: cfg.host.clone(),
        port,
        id: new_id(),
        title: entry_title(entry),
        url: entry_url(entry, cwd),
        out: Mutex::new(None),
        generation: AtomicU64::new(0),
        inbound: tx,
        isolate: Mutex::new(None),
        attached: AtomicBool::new(false),
        pumping: AtomicBool::new(false),
    });
    let url = format!("ws://{}/devtools/page/{}", shared.authority(), shared.id);
    *INBOUND.lock().unwrap() = Some(rx);
    *SERVER.lock().unwrap() = Some(shared.clone());
    let state = Arc::new(ServerState { shared });
    std::thread::Builder::new()
        .name("aetox-inspect".to_string())
        .spawn(move || {
            for conn in listener.incoming() {
                match conn {
                    Ok(s) => {
                        let st = state.clone();
                        std::thread::Builder::new()
                            .name("aetox-inspect-conn".to_string())
                            .spawn(move || handle_conn(s, st))
                            .ok();
                    }
                    Err(_) => continue,
                }
            }
        })
        .map_err(|e| format!("thread: {}", e))?;
    let _ = port;
    Ok(url)
}

fn entry_title(entry: &str) -> String {
    std::path::Path::new(entry)
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_else(|| entry.to_string())
}

fn entry_url(entry: &str, cwd: &str) -> String {
    let p = std::path::Path::new(entry);
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::path::Path::new(cwd).join(p)
    };
    let abs = std::fs::canonicalize(&abs).unwrap_or(abs);
    let s = abs.to_string_lossy().replace('\\', "/");
    // `canonicalize` on Windows answers `\\?\D:\...`; the device prefix is not
    // part of a URL and shows up in DevTools as `file:////?/D:/...`.
    let s = s.strip_prefix("//?/").unwrap_or(&s).to_string();
    if s.starts_with('/') {
        format!("file://{}", s)
    } else {
        format!("file:///{}", s)
    }
}

fn handle_conn(stream: TcpStream, st: Arc<ServerState>) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(None);
    let mut carry: Vec<u8> = Vec::new();
    let Some(head) = read_head(&stream, &mut carry) else {
        return;
    };
    let mut lines = head.split("\r\n");
    let Some(request) = lines.next() else { return };
    let mut parts = request.split(' ');
    let _method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/").to_string();
    let mut upgrade = false;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("upgrade") && v.trim().eq_ignore_ascii_case("websocket")
            {
                upgrade = true;
            }
        }
    }
    if upgrade && path.starts_with("/devtools/page/") {
        websocket(stream, st, carry, &head);
    } else {
        http(stream, &path, &st.shared);
    }
}

/// Read the request head (through the blank line) and keep whatever followed it
/// in `carry`: a client that pipelines its first frame after the handshake
/// would otherwise lose it.
fn read_head(stream: &TcpStream, carry: &mut Vec<u8>) -> Option<String> {
    let mut s = stream;
    let mut buf = [0u8; 2048];
    loop {
        if let Some(end) = find(carry, b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&carry[..end]).to_string();
            carry.drain(..end + 4);
            return Some(head);
        }
        if carry.len() > 64 * 1024 {
            return None;
        }
        match s.read(&mut buf) {
            Ok(0) => return None,
            Ok(n) => carry.extend_from_slice(&buf[..n]),
            Err(_) => return None,
        }
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|&i| &hay[i..i + needle.len()] == needle)
}

fn http(mut stream: TcpStream, path: &str, sh: &Shared) {
    let path = path.split('?').next().unwrap_or(path);
    let body = match path {
        "/json" | "/json/list" | "/json/list/" => list_json(sh),
        "/json/version" | "/json/version/" => version_json(),
        _ => {
            let body = "{\"error\":\"not found\"}";
            let resp = format!(
                "HTTP/1.1 404 Not Found\r\nContent-Type: application/json; charset=UTF-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
            return;
        }
    };
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=UTF-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

fn list_json(sh: &Shared) -> String {
    let ws = format!("{}/devtools/page/{}", sh.authority(), sh.id);
    let body = serde_json::json!([{
        "description": "aetox-rt instance",
        "devtoolsFrontendUrl": format!(
            "devtools://devtools/bundled/js_app.html?experiments=true&v8only=true&ws={}",
            ws
        ),
        "devtoolsFrontendUrlCompat": format!(
            "devtools://devtools/bundled/inspector.html?experiments=true&v8only=true&ws={}",
            ws
        ),
        "faviconUrl": "https://nodejs.org/static/images/favicons/favicon.ico",
        "id": sh.id,
        "title": sh.title,
        "type": "node",
        "url": sh.url,
        "webSocketDebuggerUrl": format!("ws://{}", ws),
    }]);
    body.to_string()
}

fn version_json() -> String {
    serde_json::json!({
        "Browser": format!("aetox-rt/{}", env!("CARGO_PKG_VERSION")),
        "Protocol-Version": "1.1",
        "V8-Version": "15.8.0",
    })
    .to_string()
}

impl Shared {
    /// `host:port`, with a bare IPv6 host bracketed so the URL parses.
    fn authority(&self) -> String {
        if self.host.contains(':') && !self.host.starts_with('[') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

// ---- RFC 6455 -------------------------------------------------------------

const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// The context group the session and the job's context are registered under.
/// It must not be zero: V8's `getContext(groupId, contextId)` treats a zero
/// group as "no such context", and every lookup then fails — no breakpoints
/// resolve, a pause arrives with no call frames, and `Runtime.evaluate` has no
/// context to run in.
const CONTEXT_GROUP: i32 = 1;

fn accept_key(key: &str) -> String {
    let mut data = Vec::with_capacity(key.len() + WS_GUID.len());
    data.extend_from_slice(key.as_bytes());
    data.extend_from_slice(WS_GUID.as_bytes());
    let digest = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, &data);
    b64(digest.as_ref())
}

fn b64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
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

fn write_frame(stream: &mut TcpStream, payload: &[u8]) -> std::io::Result<()> {
    let mut hdr = Vec::with_capacity(10);
    hdr.push(0x81u8); // FIN + text
    let n = payload.len();
    if n < 126 {
        hdr.push(n as u8);
    } else if n <= u16::MAX as usize {
        hdr.push(126);
        hdr.extend_from_slice(&(n as u16).to_be_bytes());
    } else {
        hdr.push(127);
        hdr.extend_from_slice(&(n as u64).to_be_bytes());
    }
    stream.write_all(&hdr)?;
    stream.write_all(payload)?;
    stream.flush()
}

fn write_opcode(stream: &mut TcpStream, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
    let mut hdr = Vec::with_capacity(10);
    hdr.push(0x80 | opcode);
    let n = payload.len();
    if n < 126 {
        hdr.push(n as u8);
    } else if n <= u16::MAX as usize {
        hdr.push(126);
        hdr.extend_from_slice(&(n as u16).to_be_bytes());
    } else {
        hdr.push(127);
        hdr.extend_from_slice(&(n as u64).to_be_bytes());
    }
    stream.write_all(&hdr)?;
    stream.write_all(payload)?;
    stream.flush()
}

/// A connection's read side: the stream plus whatever the handshake read past.
struct Reader {
    stream: TcpStream,
    buf: Vec<u8>,
}

impl Reader {
    fn need(&mut self, n: usize) -> Option<()> {
        let mut chunk = [0u8; 8192];
        while self.buf.len() < n {
            match self.stream.read(&mut chunk) {
                Ok(0) => return None,
                Ok(k) => self.buf.extend_from_slice(&chunk[..k]),
                Err(_) => return None,
            }
        }
        Some(())
    }

    fn take(&mut self, n: usize) -> Option<Vec<u8>> {
        self.need(n)?;
        Some(self.buf.drain(..n).collect())
    }
}

/// One whole client message, or `None` when the connection is finished. Control
/// frames are answered here so the caller only ever sees text.
fn read_message(r: &mut Reader) -> Option<Vec<u8>> {
    let mut message: Vec<u8> = Vec::new();
    loop {
        let head = r.take(2)?;
        let fin = head[0] & 0x80 != 0;
        let opcode = head[0] & 0x0f;
        let masked = head[1] & 0x80 != 0;
        let len = match head[1] & 0x7f {
            126 => {
                let b = r.take(2)?;
                u16::from_be_bytes([b[0], b[1]]) as usize
            }
            127 => {
                let b = r.take(8)?;
                let mut a = [0u8; 8];
                a.copy_from_slice(&b);
                u64::from_be_bytes(a) as usize
            }
            n => n as usize,
        };
        if len > 64 * 1024 * 1024 {
            return None;
        }
        let mask = if masked {
            let m = r.take(4)?;
            [m[0], m[1], m[2], m[3]]
        } else {
            [0, 0, 0, 0]
        };
        let mut payload = r.take(len)?;
        if masked {
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i & 3];
            }
        }
        match opcode {
            0x8 => {
                let _ = write_opcode(&mut r.stream, 0x8, &payload[..payload.len().min(2)]);
                return None;
            }
            0x9 => {
                let _ = write_opcode(&mut r.stream, 0xA, &payload);
                continue;
            }
            0xA => continue,
            _ => {}
        }
        message.extend_from_slice(&payload);
        if fin {
            return Some(message);
        }
    }
}

fn websocket(stream: TcpStream, st: Arc<ServerState>, carry: Vec<u8>, head: &str) {
    let mut key = String::new();
    for line in head.split("\r\n") {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("sec-websocket-key") {
                key = v.trim().to_string();
            }
        }
    }
    if key.is_empty() {
        return;
    }
    let sh = &st.shared;
    let mut writer = match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    };
    let resp = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        accept_key(&key)
    );
    if writer.write_all(resp.as_bytes()).is_err() || writer.flush().is_err() {
        return;
    }
    let my_gen = sh.generation.fetch_add(1, Ordering::SeqCst) + 1;
    *sh.out.lock().unwrap() = Some(writer);
    // A fresh client starts from a clean slate: it has not enabled the debugger
    // yet, and it is not owed the start break another client never took.
    sh.attached.store(false, Ordering::SeqCst);

    let mut r = Reader {
        stream,
        buf: carry,
    };
    while let Some(msg) = read_message(&mut r) {
        if msg.is_empty() {
            continue;
        }
        if sh.inbound.send(msg).is_err() {
            break;
        }
        // The isolate thread is either inside V8 (and needs the interrupt to
        // look) or inside our own pump (and will read the channel itself).
        if !sh.pumping.load(Ordering::SeqCst) {
            let wake = sh.isolate.lock().unwrap().clone();
            if let Some(h) = wake {
                let _ = h.request_interrupt(wake_isolate, std::ptr::null_mut());
            }
        }
    }
    if sh.generation.load(Ordering::SeqCst) == my_gen {
        *sh.out.lock().unwrap() = None;
        sh.attached.store(false, Ordering::SeqCst);
    }
    // The debugger went away. An empty message is the signal to let a paused
    // program run again: a stopped program whose debugger vanished must not
    // stay stopped until the timeout.
    let _ = sh.inbound.send(Vec::new());
    let wake = sh.isolate.lock().unwrap().clone();
    if let Some(h) = wake {
        let _ = h.request_interrupt(wake_isolate, std::ptr::null_mut());
    }
}

fn new_id() -> String {
    let mut b = [0u8; 16];
    let rng = ring::rand::SystemRandom::new();
    if ring::rand::SecureRandom::fill(&rng, &mut b).is_err() {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(1);
        b[..8].copy_from_slice(&t.to_le_bytes());
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: Vec<String> = b.iter().map(|x| format!("{:02x}", x)).collect();
    format!(
        "{}-{}-{}-{}-{}",
        h[0..4].concat(),
        h[4..6].concat(),
        h[6..8].concat(),
        h[8..10].concat(),
        h[10..16].concat()
    )
}

// ---- the isolate half -----------------------------------------------------

/// Everything the isolate thread owns for the inspector. It lives behind a raw
/// pointer in a thread-local rather than in a `RefCell` on purpose: a protocol
/// message can pause the program, and the pause is delivered by V8 calling back
/// into `run_message_loop_on_pause` *while* that message is still being
/// dispatched. A `RefCell` borrow would panic there; an immutable view of this
/// struct cannot.
struct Owned {
    /// Declared before the inspector on purpose: Rust drops fields in
    /// declaration order, and the session points into the inspector that owns
    /// it. Dropped the other way round, V8's own lock is torn down under the
    /// session and the process dies in `mutex.cc` at exit.
    session: V8InspectorSession,
    inspector: V8Inspector,
    /// The job's context, so a message dispatched from an interrupt has one to
    /// evaluate in. Filled by `context_created`, which runs before any JS.
    ctx: RefCell<Option<v8::Global<v8::Context>>>,
    rx: mpsc::Receiver<Vec<u8>>,
    /// Set by `quit_message_loop_on_pause`: the debugger has resumed.
    quit: Cell<bool>,
    shared: Arc<Shared>,
    brk: bool,
    /// `--inspect-brk` owed a pause on the first statement of the entry module.
    start_break_owed: Cell<bool>,
    /// This session has seen `Debugger.enable`, so the start break has a reader.
    enabled: Cell<bool>,
}

thread_local! {
    static OWNED: Cell<*mut Owned> = const { Cell::new(std::ptr::null_mut()) };
    /// Inside `dispatch_protocol_message`: an interrupt that lands here is left
    /// in the queue for the loop that is already draining it, never re-entered.
    static IN_DISPATCH: Cell<bool> = const { Cell::new(false) };
}

fn owned() -> Option<&'static Owned> {
    let p = OWNED.with(|c| c.get());
    if p.is_null() {
        None
    } else {
        Some(unsafe { &*p })
    }
}

/// What V8 hands back to the debugger: one protocol message per callback.
struct OutChannel {
    shared: Arc<Shared>,
}

fn view_to_string(sv: &StringView) -> String {
    if let Some(b) = sv.characters8() {
        String::from_utf8_lossy(b).into_owned()
    } else if let Some(u) = sv.characters16() {
        String::from_utf16_lossy(u)
    } else {
        String::new()
    }
}

impl ChannelImpl for OutChannel {
    fn send_response(&self, _call_id: i32, mut message: v8::UniquePtr<StringBuffer>) {
        if let Some(m) = message.as_mut() {
            let text = view_to_string(&m.string());
            self.shared.send_text(text.as_bytes());
        }
    }

    fn send_notification(&self, mut message: v8::UniquePtr<StringBuffer>) {
        if let Some(m) = message.as_mut() {
            let text = view_to_string(&m.string());
            self.shared.send_text(text.as_bytes());
        }
    }

    fn flush_protocol_notifications(&self) {}
}

/// The embedder callbacks V8's debugger needs. The message loop is the whole
/// of it: a breakpoint stops the isolate thread inside JS, and the only way it
/// starts again is this loop reading the socket and dispatching `Debugger.
/// resume`.
struct ClientImpl {
    shared: Arc<Shared>,
}

impl V8InspectorClientImpl for ClientImpl {
    fn run_message_loop_on_pause(&self, _context_group_id: i32) {
        pump_while_paused();
    }

    fn quit_message_loop_on_pause(&self) {
        if let Some(o) = owned() {
            o.quit.set(true);
        }
    }

    fn run_if_waiting_for_debugger(&self, _context_group_id: i32) {
        // The wait is ours (`wait_for_debugger` holds the thread before the
        // entry module is evaluated), so there is no loop to release here.
        self.shared.attached.store(true, Ordering::SeqCst);
    }

    /// V8 asks the embedder for the group's default context on every
    /// `Runtime.evaluate` that does not name one, and refuses with "Cannot find
    /// default execution context" when the answer is empty. The context is
    /// rooted by the `Global` in `Owned`, so the handle stays valid after the
    /// scope that produced it closes.
    fn ensure_default_context_in_group(
        &self,
        _context_group_id: i32,
    ) -> Option<v8::Local<'_, v8::Context>> {
        let p = crate::host::current_isolate();
        if p.is_null() {
            return None;
        }
        let iso = unsafe { &mut *p };
        let owned = owned()?;
        let pinned = std::pin::pin!(v8::HandleScope::new(iso));
        let scope = &mut pinned.init();
        let local = {
            let g = owned.ctx.borrow();
            let g = g.as_ref()?;
            v8::Local::new(&*scope, g)
        };
        // SAFETY: `local` points at a context this process holds in a `Global`,
        // so the object outlives the scope above. V8 reads the handle inside
        // its own handle scope, immediately after this returns.
        Some(unsafe {
            std::mem::transmute::<v8::Local<'_, v8::Context>, v8::Local<'_, v8::Context>>(local)
        })
    }
}

/// Create the inspector and its one session on the isolate thread. Returns
/// false when this process was not asked to inspect anything.
pub fn attach(isolate: &mut v8::Isolate) -> bool {
    let Some(shared) = SERVER.lock().unwrap().clone() else {
        return false;
    };
    let Some(rx) = INBOUND.lock().unwrap().take() else {
        return false;
    };
    let brk = configured().map(|c| c.brk).unwrap_or(false);
    let client = V8InspectorClient::new(Box::new(ClientImpl {
        shared: shared.clone(),
    }));
    let inspector = V8Inspector::create(isolate, client);
    let channel = Channel::new(Box::new(OutChannel {
        shared: shared.clone(),
    }));
    // Fully trusted, not untrusted: V8 only wires the Profiler, HeapProfiler
    // and Schema domains into a session whose embedder is trusted
    // (`v8-inspector-session-impl.cc`), and an untrusted session answers
    // `Profiler.start` with "wasn't found". This process is the embedder of
    // its own isolate, so it is trusted.
    let session = inspector.connect(
        CONTEXT_GROUP,
        channel,
        StringView::from(&b""[..]),
        V8InspectorClientTrustLevel::FullyTrusted,
    );
    if let Ok(mut g) = shared.isolate.lock() {
        *g = Some(isolate.thread_safe_handle());
    }
    let owned = Box::new(Owned {
        inspector,
        session,
        ctx: RefCell::new(None),
        rx,
        quit: Cell::new(false),
        shared,
        brk,
        start_break_owed: Cell::new(false),
        enabled: Cell::new(false),
    });
    OWNED.with(|c| c.set(Box::into_raw(owned)));
    true
}

/// Tell the inspector about the job's context, so `Runtime.evaluate` has an
/// execution context and the debugger can name the script it stopped in.
pub fn context_created(scope: &mut v8::PinScope<'_, '_, ()>, context: v8::Local<v8::Context>) {
    let Some(o) = owned() else { return };
    // `auxData` is not decoration: V8 reads `isDefault` out of it to decide
    // which execution context `Runtime.evaluate` and `Debugger.pause` act on.
    // With it empty there is no default context, and every command that needs
    // one answers "Cannot find default execution context".
    let aux = serde_json::json!({
        "isDefault": true,
        "type": "node",
        "name": o.shared.url,
    })
    .to_string();
    o.inspector.context_created(
        context,
        CONTEXT_GROUP,
        StringView::from(&b"aetox-rt"[..]),
        StringView::from(aux.as_bytes()),
    );
    *o.ctx.borrow_mut() = Some(v8::Global::new(scope, context));
}

/// Drop the session before the isolate goes: the C++ inspector holds the
/// isolate and the client, and neither may outlive it.
pub fn detach() {
    let p = OWNED.with(|c| c.replace(std::ptr::null_mut()));
    if p.is_null() {
        return;
    }
    if let Some(sh) = SERVER.lock().unwrap().as_ref() {
        // Take the lock the reader thread takes around `request_interrupt`:
        // once this is None no further interrupt can be requested.
        if let Ok(mut g) = sh.isolate.lock() {
            *g = None;
        }
    }
    unsafe {
        drop(Box::from_raw(p));
    }
}

/// `--inspect-brk`: hold the isolate thread before the entry module runs until
/// a debugger has enabled itself, so the breakpoints it sets are in place for
/// the first line. Bounded by the job's own timeout — a run with nobody
/// attached must not hang forever.
pub fn wait_for_debugger(scope: &mut v8::PinScope, max_wait_ms: u64) {
    let Some(o) = owned() else { return };
    if !o.brk {
        return;
    }
    // Ten seconds, or half the job's own time limit when that is shorter, so a
    // run nobody attached to still gets to do its work instead of being
    // killed by the watchdog the moment the wait ends.
    let budget = if max_wait_ms == 0 {
        10_000
    } else {
        (max_wait_ms / 2).clamp(1_000, 10_000)
    };
    let deadline = Instant::now() + Duration::from_millis(budget);
    o.shared.pumping.store(true, Ordering::SeqCst);
    loop {
        if o.shared.attached.load(Ordering::SeqCst) {
            break;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            o.shared.pumping.store(false, Ordering::SeqCst);
            eprintln!(
                "aetox-rt: --inspect-brk: no debugger attached after {} ms, starting anyway",
                budget
            );
            return;
        }
        match o.rx.recv_timeout(left.min(Duration::from_millis(50))) {
            Ok(msg) if msg.is_empty() => {}
            Ok(msg) => dispatch_in(scope, &msg),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                o.shared.pumping.store(false, Ordering::SeqCst);
                return;
            }
        }
    }
    o.shared.pumping.store(false, Ordering::SeqCst);
    o.start_break_owed.set(true);
}

/// Called once, immediately before the entry module is evaluated: this is the
/// last moment before the first user line, so this is where `--inspect-brk`
/// stops.
///
/// `schedule_pause_on_next_statement` is what stops on the first *statement*
/// the module executes. A breakpoint at line 0 of the entry script is not the
/// same thing: V8 resolves it to the first breakable location in the script,
/// which for a file with a hoisted function is a line inside that function.
pub fn before_entry() {
    let Some(o) = owned() else { return };
    if !o.start_break_owed.get() || !o.enabled.get() {
        o.start_break_owed.set(false);
        return;
    }
    o.start_break_owed.set(false);
    o.session.schedule_pause_on_next_statement(
        StringView::from(&b"Break on start"[..]),
        StringView::empty(),
    );
}

/// Hand the isolate thread every message waiting for it, from the job's own
/// event loop. This is the path a program that keeps running takes: nothing is
/// paused, so no interrupt is needed and none is taken.
pub fn drain(scope: &mut v8::PinScope) {
    let Some(o) = owned() else { return };
    loop {
        let msg = match o.rx.try_recv() {
            Ok(m) => m,
            Err(_) => return,
        };
        if msg.is_empty() {
            continue;
        }
        dispatch_in(scope, &msg);
    }
}

/// The interrupt V8 runs on the isolate thread when a message arrives while JS
/// is running. One message can only be dispatched from a place V8 considers a
/// safe point, which is exactly what an interrupt is.
unsafe extern "C" fn wake_isolate(_raw: v8::UnsafeRawIsolatePtr, _data: *mut std::ffi::c_void) {
    if IN_DISPATCH.with(|c| c.get()) {
        return;
    }
    loop {
        let Some(o) = owned() else { return };
        let msg = match o.rx.try_recv() {
            Ok(m) => m,
            Err(_) => return,
        };
        if msg.is_empty() {
            continue;
        }
        let Some(_) = in_scope(|scope| dispatch_in(scope, &msg)) else {
            return;
        };
    }
}

/// A handle scope and the job's context, for a dispatch that has neither.
fn in_scope<R>(f: impl FnOnce(&mut v8::PinScope) -> R) -> Option<R> {
    let p = crate::host::current_isolate();
    if p.is_null() {
        return None;
    }
    let iso = unsafe { &mut *p };
    let pinned = std::pin::pin!(v8::HandleScope::new(iso));
    let scope = &mut pinned.init();
    let ctx = {
        let o = owned()?;
        let g = o.ctx.borrow().as_ref().map(v8::Global::clone);
        g.map(|g| v8::Local::new(&*scope, &g))
    };
    let ctx = ctx?;
    let scope = &mut v8::ContextScope::new(scope, ctx);
    Some(f(scope))
}

fn dispatch_in(scope: &mut v8::PinScope, msg: &[u8]) {
    let Some(o) = owned() else { return };
    let ctx = {
        let g = o.ctx.borrow().as_ref().map(v8::Global::clone);
        g.map(|g| v8::Local::new(scope, &g))
    };
    let Some(ctx) = ctx else { return };
    let scope = &mut v8::ContextScope::new(scope, ctx);
    dispatch(scope, msg);
}

/// The scope is not read here, but it must be alive across the call: V8
/// allocates handles while it answers.
fn dispatch(_scope: &mut v8::PinScope, msg: &[u8]) {
    let Some(o) = owned() else { return };
    if msg.is_empty() {
        return;
    }
    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(msg) {
        if let Some(m) = v.get("method").and_then(|m| m.as_str()) {
            if m == "Debugger.enable" || m == "Runtime.runIfWaitingForDebugger" {
                o.enabled.set(true);
                o.shared.attached.store(true, Ordering::SeqCst);
            }
        }
    }
    IN_DISPATCH.with(|c| c.set(true));
    o.session.dispatch_protocol_message(StringView::from(msg));
    IN_DISPATCH.with(|c| c.set(false));
}

/// The debugger's own loop, run while V8 has the program stopped. It ends when
/// V8 says so (`quit_message_loop_on_pause`, which `Debugger.resume` reaches)
/// or when the debugger's socket closes, because a stopped program with nobody
/// left to resume it must not stay stopped.
fn pump_while_paused() {
    let Some(o) = owned() else { return };
    o.quit.set(false);
    o.shared.pumping.store(true, Ordering::SeqCst);
    loop {
        if o.quit.get() {
            o.quit.set(false);
            o.shared.pumping.store(false, Ordering::SeqCst);
            return;
        }
        let msg = match o.rx.recv_timeout(Duration::from_millis(50)) {
            Ok(m) => m,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                o.shared.pumping.store(false, Ordering::SeqCst);
                return;
            }
        };
        if msg.is_empty() {
            // The debugger's socket closed: a stopped program with nobody left
            // to resume it must not stay stopped.
            let _ = in_scope(|scope| {
                dispatch(scope, br#"{"id":0,"method":"Debugger.resume"}"#)
            });
            o.shared.pumping.store(false, Ordering::SeqCst);
            return;
        }
        if in_scope(|scope| dispatch_in(scope, &msg)).is_none() {
            o.shared.pumping.store(false, Ordering::SeqCst);
            return;
        }
    }
}

// ---- v8 heap snapshot -----------------------------------------------------
//
// `v8.writeHeapSnapshot` is V8's own `HeapProfiler::TakeHeapSnapshot`: the
// embedder hands the profiler a sink and V8 streams the document into it.
// Nothing below reshapes that document, and that is the point — a snapshot
// this runtime had touched would no longer open in Chrome DevTools, and
// DevTools is the only consumer that can answer "who retains this".
//
// It lives here because the heap profiler is the same V8 object the CDP
// `HeapProfiler` domain drives; the prelude's `v8` module reaches it through
// the two natives `install` adds.

/// `crate::host::job().iso()` is the same isolate the current scope is on, so
/// the profiler runs on the thread that owns it. V8 does its own full GC and
/// blocks this thread for the length of the heap; that is Node's behaviour
/// too ("Generating a snapshot is a synchronous operation").
fn take_snapshot<F: FnMut(&[u8]) -> bool>(sink: F) {
    let j = crate::host::job();
    j.iso().take_heap_snapshot(sink);
}

/// A JS `Error` carrying `code`, the shape every other refusal in this runtime
/// has, so a caller can branch on the failure without reading English.
fn fail(scope: &mut v8::PinScope, code: &str, msg: &str) {
    let (Some(code), Some(msg)) = (
        v8::String::new(scope, code),
        v8::String::new(scope, msg),
    ) else {
        return;
    };
    let err = v8::Exception::error(scope, msg);
    if let Some(obj) = err.to_object(scope) {
        if let Some(k) = v8::String::new(scope, "code") {
            let _ = obj.set(scope, k.into(), code.into());
        }
    }
    scope.throw_exception(err);
}

/// `N.v8WriteHeapSnapshot(path)` → the path, having written the snapshot.
///
/// Synchronous, and throws when the file cannot be written (Node v18 made the
/// same promise: "An exception will now be thrown if the file could not be
/// written"). A path outside the job's `--allow-fs` grant is denied, not
/// silently written: a snapshot is a read of every object in the heap, and a
/// runtime that can be told to write anywhere would leak the lot.
fn cb_v8_write_heap_snapshot(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = crate::host::job();
    let raw = a.get(0).to_rust_string_lossy(scope);
    if raw.is_empty() {
        fail(
            scope,
            "ERR_INVALID_ARG_TYPE",
            "v8.writeHeapSnapshot: the \"filename\" argument must be a non-empty string",
        );
        return;
    }
    let disp = j.resolve_path(&raw);
    let Some(real) = crate::host::real_path_cached(&disp) else {
        let msg = j.denied("fs", &disp.display().to_string());
        fail(scope, "ERR_ACCESS_DENIED", &msg);
        return;
    };
    if !j.allow_real(&real) {
        let msg = j.denied("fs", &disp.display().to_string());
        fail(scope, "ERR_ACCESS_DENIED", &msg);
        return;
    }
    let file = match std::fs::File::create(&real) {
        Ok(f) => f,
        Err(e) => {
            fail(
                scope,
                "ERR_INVALID_ARG_VALUE",
                &format!("v8.writeHeapSnapshot: cannot write {}: {}", real.display(), e),
            );
            return;
        }
    };
    let mut w = std::io::BufWriter::new(file);
    let mut bad: Option<std::io::Error> = None;
    take_snapshot(|chunk| match w.write_all(chunk) {
        Ok(()) => true,
        Err(e) => {
            bad = Some(e);
            false
        }
    });
    let bad = bad.or_else(|| w.flush().err());
    if let Some(e) = bad {
        fail(
            scope,
            "ERR_INVALID_ARG_VALUE",
            &format!("v8.writeHeapSnapshot: cannot write {}: {}", real.display(), e),
        );
        return;
    }
    if let Some(s) = v8::String::new(scope, &raw) {
        rv.set(s.into());
    }
}

/// `N.v8HeapSnapshotJson()` → the whole snapshot as one string.
///
/// `v8.getHeapSnapshot()` is a `Readable` over this document. V8's JSON for a
/// large heap does not fit in a string (V8 caps a string at ~512 MB), so the
/// honest answer there is the error below and `writeHeapSnapshot` for the same
/// heap; every other runtime answer would be a truncation nobody asked for.
fn cb_v8_heap_snapshot_bytes(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let mut buf: Vec<u8> = Vec::new();
    take_snapshot(|chunk| {
        buf.extend_from_slice(chunk);
        true
    });
    // Bytes, not a string: the JSON of a large heap is hundreds of megabytes,
    // and the answer the caller wants is a stream of it, never a JS string the
    // engine has to hold twice.
    let store = v8::ArrayBuffer::new_backing_store_from_vec(buf).make_shared();
    let ab = v8::ArrayBuffer::with_backing_store(scope, &store);
    rv.set(ab.into());
}

pub fn install(scope: &mut v8::PinScope, obj: v8::Local<v8::Object>) {
    macro_rules! put {
        ($name:expr, $f:expr) => {{
            if let Some(func) = v8::Function::new(scope, $f) {
                if let Some(k) = v8::String::new(scope, $name) {
                    let _ = obj.set(scope, k.into(), func.into());
                }
            }
        }};
    }
    put!("v8WriteHeapSnapshot", cb_v8_write_heap_snapshot);
    put!("v8HeapSnapshotBytes", cb_v8_heap_snapshot_bytes);
}

/// The same two callbacks as external references, so a function created while
/// the startup blob was being built still resolves to Rust after it is
/// deserialised — the list `native::external_references` collects.
pub fn external_references() -> Vec<v8::ExternalReference> {
    use v8::MapFnTo;
    vec![
        v8::ExternalReference {
            function: cb_v8_write_heap_snapshot.map_fn_to(),
        },
        v8::ExternalReference {
            function: cb_v8_heap_snapshot_bytes.map_fn_to(),
        },
    ]
}
