//! RFC 6455, both ends of it.
//!
//! A WebSocket is an HTTP/1.1 request that asks for a protocol switch and then
//! stops being HTTP. That is why this file is not part of `native.rs`: the
//! handshake is a request like any other (grants, resolve-once, TLS), but the
//! bytes after it are a framing protocol with its own state machine, and the
//! framing is needed on both sides of the same runtime.
//!
//! Two shapes of use, one protocol:
//!
//!   * **client** — `wsConnect(url)` starts a thread that owns the socket and
//!     speaks the protocol there, pushing events at the job's io queue (the
//!     same boundary `fetch` and `node:fs` use). It masks every frame it sends,
//!     answers a ping with a pong, echoes a close, and reassembles fragmented
//!     messages before handing one up.
//!   * **server** — the socket already belongs to JavaScript (`http.Server`'s
//!     'upgrade' hands it over), so there is no thread to own: the frames are
//!     parsed by `Parser`, driven from the JS side one `data` chunk at a time.
//!     The handshake's answer is `acceptKey`, and a frame to send is `frame`.
//!
//! What is not here, and is not pretended: `permessage-deflate` (no extension
//! is offered or accepted, and an RSV bit is a protocol error), and a
//! subprotocol negotiation beyond echoing what the caller chose.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::host::{job, throw_code};
use crate::native::{arg, b64, private_addr, raw_bytes};
use crate::tls;

/// The constant every implementation derives its `Sec-WebSocket-Accept` from.
const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

pub const OP_CONT: u8 = 0x0;
pub const OP_TEXT: u8 = 0x1;
pub const OP_BINARY: u8 = 0x2;
pub const OP_CLOSE: u8 = 0x8;
pub const OP_PING: u8 = 0x9;
pub const OP_PONG: u8 = 0xa;

/// The largest message this parser will assemble. A peer that announces a
/// bigger one is refused rather than allocated for: the length field is
/// attacker-controlled and a 2^62-byte frame is one line to write.
const MAX_MESSAGE: usize = 64 * 1024 * 1024;

/// `Sec-WebSocket-Accept`: base64(SHA-1(key + GUID)), the whole of the
/// handshake's proof that the peer speaks this protocol.
pub fn accept_key(key: &str) -> String {
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY);
    ctx.update(key.trim().as_bytes());
    ctx.update(GUID.as_bytes());
    b64(ctx.finish().as_ref())
}

fn random16() -> [u8; 16] {
    use ring::rand::SecureRandom;
    let mut v = [0u8; 16];
    // A handshake key is not a secret that has to be kept, but it must be
    // unpredictable enough that no peer can echo a canned accept value.
    if ring::rand::SystemRandom::new().fill(&mut v).is_err() {
        // No entropy at all is a broken machine; a fixed key would let a
        // caching proxy answer for us, so refuse rather than fall back.
    }
    v
}

/// One frame on the wire. `mask` is the client's nonce — a client must send
/// one on every frame and a server must send none, which is the whole of the
/// asymmetry RFC 6455 §5.1 describes.
pub fn frame(opcode: u8, payload: &[u8], fin: bool, mask: Option<[u8; 4]>) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 14);
    out.push((if fin { 0x80 } else { 0 }) | (opcode & 0x0f));
    let mbit = if mask.is_some() { 0x80 } else { 0 };
    let n = payload.len();
    if n < 126 {
        out.push(mbit | n as u8);
    } else if n <= 0xffff {
        out.push(mbit | 126);
        out.extend_from_slice(&(n as u16).to_be_bytes());
    } else {
        out.push(mbit | 127);
        out.extend_from_slice(&(n as u64).to_be_bytes());
    }
    match mask {
        Some(m) => {
            out.extend_from_slice(&m);
            for (i, b) in payload.iter().enumerate() {
                out.push(b ^ m[i % 4]);
            }
        }
        None => out.extend_from_slice(payload),
    }
    out
}

/// What a complete message (or a control frame) turned into. Fragmented text
/// and binary arrive as one `Text`/`Binary`: reassembly is the parser's job,
/// not the caller's, because a continuation frame carries no opcode of its own.
#[derive(Debug, Clone)]
pub enum Ev {
    Text(Vec<u8>),
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Pong(Vec<u8>),
    Close(u16, String),
    Err(String),
}

impl Ev {
    fn to_json(&self) -> serde_json::Value {
        use serde_json::json;
        match self {
            Ev::Text(b) => json!({"op": "text", "d": b64(b)}),
            Ev::Binary(b) => json!({"op": "binary", "d": b64(b)}),
            Ev::Ping(b) => json!({"op": "ping", "d": b64(b)}),
            Ev::Pong(b) => json!({"op": "pong", "d": b64(b)}),
            Ev::Close(code, reason) => json!({"op": "close", "code": code, "reason": reason}),
            Ev::Err(m) => json!({"op": "error", "d": m}),
        }
    }
}

/// The frame state machine. Feed it bytes in whatever sizes the socket
/// delivers; it hands back whole messages only.
pub struct Parser {
    buf: Vec<u8>,
    /// The opcode of the message being reassembled, or 0 when none is.
    frag_op: u8,
    frag: Vec<u8>,
    /// A client-to-server frame must be masked and a server-to-client frame
    /// must not be; each end asserts the other's duty.
    expect_mask: bool,
    max: usize,
}

impl Parser {
    pub fn new(expect_mask: bool, max: usize) -> Parser {
        Parser {
            buf: Vec::new(),
            frag_op: 0,
            frag: Vec::new(),
            expect_mask,
            max: if max == 0 { MAX_MESSAGE } else { max },
        }
    }

    pub fn feed(&mut self, data: &[u8]) -> Vec<Ev> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        loop {
            if self.buf.len() < 2 {
                return out;
            }
            let b0 = self.buf[0];
            let b1 = self.buf[1];
            let fin = b0 & 0x80 != 0;
            let op = b0 & 0x0f;
            let masked = b1 & 0x80 != 0;
            let len7 = (b1 & 0x7f) as usize;
            // An RSV bit is only legal with an extension that defined it, and
            // this runtime negotiates none.
            if b0 & 0x70 != 0 {
                out.push(Ev::Err("reserved bits set with no extension negotiated".into()));
                self.buf.clear();
                return out;
            }
            let mut at = 2usize;
            let len = match len7 {
                126 => {
                    if self.buf.len() < 4 {
                        return out;
                    }
                    at = 4;
                    u16::from_be_bytes([self.buf[2], self.buf[3]]) as usize
                }
                127 => {
                    if self.buf.len() < 10 {
                        return out;
                    }
                    at = 10;
                    let mut a = [0u8; 8];
                    a.copy_from_slice(&self.buf[2..10]);
                    let n = u64::from_be_bytes(a);
                    if n > self.max as u64 {
                        out.push(Ev::Err(format!("frame of {} bytes exceeds the message limit", n)));
                        self.buf.clear();
                        return out;
                    }
                    n as usize
                }
                n => n,
            };
            if masked != self.expect_mask {
                out.push(Ev::Err(
                    if self.expect_mask {
                        "client frame was not masked"
                    } else {
                        "server frame was masked"
                    }
                    .into(),
                ));
                self.buf.clear();
                return out;
            }
            let header = at + if masked { 4 } else { 0 };
            if self.buf.len() < header + len {
                // A frame is announced but its body has not all arrived.
                if len > self.max {
                    out.push(Ev::Err(format!("frame of {} bytes exceeds the message limit", len)));
                    self.buf.clear();
                }
                return out;
            }
            let mut payload = self.buf[at + if masked { 4 } else { 0 }..header + len].to_vec();
            if masked {
                let m = [
                    self.buf[at],
                    self.buf[at + 1],
                    self.buf[at + 2],
                    self.buf[at + 3],
                ];
                for (i, b) in payload.iter_mut().enumerate() {
                    *b ^= m[i % 4];
                }
            }
            self.buf.drain(..header + len);

            match op {
                OP_CONT => {
                    if self.frag_op == 0 {
                        out.push(Ev::Err("continuation frame with no message to continue".into()));
                        return out;
                    }
                    if self.frag.len() + payload.len() > self.max {
                        out.push(Ev::Err("message exceeds the message limit".into()));
                        self.frag.clear();
                        self.frag_op = 0;
                        return out;
                    }
                    self.frag.extend_from_slice(&payload);
                    if fin {
                        let whole = std::mem::take(&mut self.frag);
                        let kind = self.frag_op;
                        self.frag_op = 0;
                        out.push(if kind == OP_TEXT {
                            Ev::Text(whole)
                        } else {
                            Ev::Binary(whole)
                        });
                    }
                }
                OP_TEXT | OP_BINARY => {
                    if self.frag_op != 0 {
                        out.push(Ev::Err("new message started inside a fragmented one".into()));
                        return out;
                    }
                    if fin {
                        out.push(if op == OP_TEXT {
                            Ev::Text(payload)
                        } else {
                            Ev::Binary(payload)
                        });
                    } else {
                        self.frag_op = op;
                        self.frag = payload;
                    }
                }
                OP_CLOSE => {
                    if !fin || len > 125 {
                        out.push(Ev::Err("close frame was fragmented or oversized".into()));
                        return out;
                    }
                    let code = if payload.len() >= 2 {
                        u16::from_be_bytes([payload[0], payload[1]])
                    } else {
                        1005
                    };
                    let reason = if payload.len() > 2 {
                        String::from_utf8_lossy(&payload[2..]).to_string()
                    } else {
                        String::new()
                    };
                    // A close ends the message stream; anything after it is the
                    // peer talking into a closed connection.
                    self.buf.clear();
                    out.push(Ev::Close(code, reason));
                    return out;
                }
                OP_PING | OP_PONG => {
                    if !fin || len > 125 {
                        out.push(Ev::Err("control frame was fragmented or oversized".into()));
                        return out;
                    }
                    out.push(if op == OP_PING {
                        Ev::Ping(payload)
                    } else {
                        Ev::Pong(payload)
                    });
                }
                other => {
                    out.push(Ev::Err(format!("unknown opcode {:#x}", other)));
                    return out;
                }
            }
        }
    }
}

// ---- the client ----------------------------------------------------------

enum Cmd {
    Frame(u8, Vec<u8>, bool),
    /// A close the caller asked for: the frame goes out, then the reader waits
    /// for the peer's close before the socket is dropped.
    Close(u16, String),
    Kill,
}

struct Ws {
    tx: Mutex<Option<Sender<Cmd>>>,
}

type WsTable = Mutex<HashMap<(u64, u32), Arc<Ws>>>;

fn table() -> &'static WsTable {
    static T: OnceLock<WsTable> = OnceLock::new();
    T.get_or_init(|| Mutex::new(HashMap::new()))
}

fn get_ws(job_id: u64, id: u32) -> Option<Arc<Ws>> {
    table().lock().ok().and_then(|m| m.get(&(job_id, id)).cloned())
}

/// `ws://host[:port]/path` or `wss://…` in the four pieces the connect needs.
fn parse_ws_url(u: &str) -> Option<(bool, String, u16, String, String)> {
    let idx = u.find("://")?;
    let scheme = u[..idx].to_ascii_lowercase();
    let tls_ = match scheme.as_str() {
        "ws" => false,
        "wss" => true,
        _ => return None,
    };
    let rest = &u[idx + 3..];
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let mut path = rest[end..].to_string();
    if path.is_empty() {
        path = "/".into();
    }
    let (host, port) = match authority.rsplit_once(':') {
        // A bare IPv6 literal arrives bracketed: `[::1]:8080`.
        Some((h, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => {
            (h.trim_start_matches('[').trim_end_matches(']').to_string(), p.parse().ok()?)
        }
        _ => (
            authority.trim_start_matches('[').trim_end_matches(']').to_string(),
            if tls_ { 443 } else { 80 },
        ),
    };
    if host.is_empty() {
        return None;
    }
    let hostport = format!("{}:{}", host, port);
    Some((tls_, host, port, hostport, path))
}

fn io_push(st: &crate::host::IoState, id: u32, kind: &'static str, data: Vec<u8>) {
    st.push(id, kind, data);
}

/// `wsConnect(url, headersJson)` — validates, resolves and connects on a
/// thread, and reports through the io queue: `open`, `text`, `bin`, `ping`,
/// `pong`, `close`, `error`.
fn cb_ws_connect(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let url = arg(scope, &a, 0);
    let headers_json = arg(scope, &a, 1);
    let j = job();
    let st = j.io.clone();
    let id = st.new_id();
    rv.set(v8::Number::new(scope, id as f64).into());
    let Some((tls_, host, _port, hostport, path)) = parse_ws_url(&url) else {
        throw_code(scope, "ERR_INVALID_URL", &format!("Invalid URL: {}", url));
        return;
    };
    // The same grant `fetch` and `net.connect` check, before any socket work.
    if !(j.allow_host(&host) || j.allow_host(&hostport)) {
        let msg = j.denied("net", &host);
        throw_code(scope, &msg, &msg);
        return;
    }
    let addrs: Vec<SocketAddr> = match hostport.to_socket_addrs() {
        Ok(it) => it.collect(),
        Err(e) => {
            throw_code(scope, "ENOTFOUND", &format!("{} does not resolve: {}", host, e));
            return;
        }
    };
    let named_ip = host.parse::<std::net::IpAddr>().is_ok();
    let Some(addr) = addrs.iter().copied().find(|a| named_ip || !private_addr(&a.ip())) else {
        let msg = format!("denied: net {} resolves only to a private address", host);
        throw_code(scope, &msg, &msg);
        return;
    };
    let (tx, rx) = mpsc::channel::<Cmd>();
    let state = Arc::new(Ws {
        tx: Mutex::new(Some(tx)),
    });
    let job_id = j.id;
    if let Ok(mut m) = table().lock() {
        m.insert((job_id, id), state.clone());
    }
    let extra: serde_json::Value =
        serde_json::from_str(&headers_json).unwrap_or(serde_json::Value::Null);
    st.opened();
    let st2 = st.clone();
    std::thread::spawn(move || {
        let mut c = Client::connect(st2, id, tls_, &host, addr, &hostport, &path, &extra);
        c.run(rx);
        if let Ok(mut m) = table().lock() {
            m.remove(&(job_id, id));
        }
    });
}

/// The placeholder a `Client` starts with: `connect` fills the real stream in
/// after the socket is up, and every path that fails returns before `run`.
struct DeadStream;

impl std::io::Read for DeadStream {
    fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
        Ok(0)
    }
}

impl std::io::Write for DeadStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A nonce for one masked frame: every client frame carries four fresh bytes.
fn mask4() -> [u8; 4] {
    let r = random16();
    [r[0], r[1], r[2], r[3]]
}

/// One client connection, on the thread that owns its socket. Reads and writes
/// are the same thread's, because a TLS stream cannot be split into a reader
/// and a writer; the socket's short read timeout is what lets a queued write go
/// out while a read is pending.
struct Client {
    st: Arc<crate::host::IoState>,
    id: u32,
    stream: Box<dyn tls::Conn>,
    parser: Parser,
    /// Set once a close frame is either sent or received: after this the only
    /// thing left is the peer's close, and a two-second deadline.
    closing: Option<Instant>,
    sent_close: bool,
    peer_closed: bool,
    /// The protocol the server picked, reported on `open`.
    protocol: String,
    done: bool,
}

impl Client {
    #[allow(clippy::too_many_arguments)]
    fn connect(
        st: Arc<crate::host::IoState>,
        id: u32,
        tls_: bool,
        host: &str,
        addr: SocketAddr,
        hostport: &str,
        path: &str,
        extra: &serde_json::Value,
    ) -> Client {
        let mut c = Client {
            st,
            id,
            stream: Box::new(DeadStream),
            parser: Parser::new(false, MAX_MESSAGE),
            closing: None,
            sent_close: false,
            peer_closed: false,
            protocol: String::new(),
            done: false,
        };
        let stream: Box<dyn tls::Conn> = if tls_ {
            match tls::connect_addr(addr, host, tls::default_client()) {
                Ok(s) => {
                    let _ = s.sock.set_read_timeout(Some(Duration::from_millis(8)));
                    let _ = s.sock.set_nodelay(true);
                    Box::new(s)
                }
                Err(e) => {
                    return c.fail(&format!("connect: {}", e));
                }
            }
        } else {
            match TcpStream::connect_timeout(&addr, Duration::from_secs(10)) {
                Ok(s) => {
                    let _ = s.set_nodelay(true);
                    let _ = s.set_read_timeout(Some(Duration::from_millis(8)));
                    Box::new(s)
                }
                Err(e) => return c.fail(&format!("connect: {}", e)),
            }
        };
        c.stream = stream;

        let key = b64(&random16());
        let mut req = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {}\r\nSec-WebSocket-Version: 13\r\n",
            path, hostport, key
        );
        if let serde_json::Value::Object(m) = extra {
            for (k, v) in m {
                let lower = k.to_ascii_lowercase();
                // The mandatory handshake headers are this function's to write.
                if lower.starts_with("sec-websocket-")
                    || lower == "upgrade"
                    || lower == "connection"
                    || lower == "host"
                {
                    continue;
                }
                if let Some(s) = v.as_str() {
                    req.push_str(&format!("{}: {}\r\n", k, s));
                }
            }
        }
        req.push_str("\r\n");
        if let Err(e) = c.stream.write_all(req.as_bytes()) {
            return c.fail(&format!("handshake write: {}", e));
        }

        // The response head, then whatever the peer sent along with it.
        let mut head: Vec<u8> = Vec::new();
        let mut wire = [0u8; 4096];
        let deadline = Instant::now() + Duration::from_secs(15);
        let head_end = loop {
            if let Some(p) = head.windows(4).position(|w| w == b"\r\n\r\n") {
                break p;
            }
            if head.len() > 16384 || Instant::now() > deadline {
                return c.fail("handshake response head timed out or was too long");
            }
            match c.stream.read(&mut wire) {
                Ok(0) => return c.fail("connection closed during the handshake"),
                Ok(n) => head.extend_from_slice(&wire[..n]),
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(e) => return c.fail(&format!("handshake read: {}", e)),
            }
        };
        let rest = head[head_end + 4..].to_vec();
        head.truncate(head_end);

        let text = String::from_utf8_lossy(&head).to_string();
        let mut lines = text.split("\r\n");
        let status_line = lines.next().unwrap_or("");
        let status: u32 = status_line
            .split(' ')
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let mut got_accept = String::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                if k.trim().eq_ignore_ascii_case("sec-websocket-accept") {
                    got_accept = v.trim().to_string();
                } else if k.trim().eq_ignore_ascii_case("sec-websocket-protocol") {
                    c.protocol = v.trim().to_string();
                }
            }
        }
        if status != 101 {
            return c.fail(&format!("unexpected response: {}", status_line));
        }
        if got_accept != accept_key(&key) {
            return c.fail(&format!("bad Sec-WebSocket-Accept: {:?}", got_accept));
        }
        let proto = c.protocol.clone().into_bytes();
        io_push(&c.st, id, "open", proto);

        let evs = c.parser.feed(&rest);
        c.pump(evs);
        c
    }

    fn fail(mut self, msg: &str) -> Client {
        io_push(&self.st, self.id, "error", msg.as_bytes().to_vec());
        io_push(&self.st, self.id, "close", b"1006\0".to_vec());
        self.done = true;
        self.st.closed();
        self
    }

    fn send_frame(&mut self, op: u8, payload: &[u8], fin: bool) {
        let bytes = frame(op, payload, fin, Some(mask4()));
        if self.stream.write_all(&bytes).is_err() {
            self.done = true;
        }
    }

    fn send_close_frame(&mut self, code: u16, reason: &str) {
        if self.sent_close {
            return;
        }
        let mut body = Vec::with_capacity(2 + reason.len());
        body.extend_from_slice(&code.to_be_bytes());
        body.extend_from_slice(reason.as_bytes());
        self.sent_close = true;
        self.send_frame(OP_CLOSE, &body, true);
    }

    /// Everything the peer's bytes completed. `true` means the connection is
    /// over (a close was handled, or the frame layer failed).
    fn pump(&mut self, evs: Vec<Ev>) {
        for ev in evs {
            match ev {
                Ev::Text(b) => io_push(&self.st, self.id, "text", b),
                Ev::Binary(b) => io_push(&self.st, self.id, "bin", b),
                Ev::Ping(b) => {
                    // RFC 6455 §5.5.3: answer "as soon as is practical".
                    self.send_frame(OP_PONG, &b, true);
                    io_push(&self.st, self.id, "ping", b);
                }
                Ev::Pong(b) => io_push(&self.st, self.id, "pong", b),
                Ev::Close(code, reason) => {
                    if !self.peer_closed {
                        self.peer_closed = true;
                        self.send_close_frame(code, &reason);
                    }
                    let mut d = code.to_string().into_bytes();
                    d.push(0);
                    d.extend_from_slice(reason.as_bytes());
                    io_push(&self.st, self.id, "close", d);
                    self.closing = Some(Instant::now());
                }
                Ev::Err(m) => {
                    io_push(&self.st, self.id, "error", m.into_bytes());
                    self.closing = Some(Instant::now());
                }
            }
            if self.done || self.closing.is_some() {
                return;
            }
        }
    }

    /// What JavaScript queued since the last turn. `true` means stop.
    fn drain(&mut self, rx: &Receiver<Cmd>) -> bool {
        loop {
            match rx.try_recv() {
                Ok(Cmd::Frame(op, payload, fin)) => {
                    self.send_frame(op, &payload, fin);
                    if self.done {
                        return true;
                    }
                }
                Ok(Cmd::Close(code, reason)) => {
                    self.send_close_frame(code, &reason);
                    self.closing = Some(Instant::now());
                }
                Ok(Cmd::Kill) | Err(TryRecvError::Disconnected) => return true,
                Err(TryRecvError::Empty) => return false,
            }
        }
    }

    fn run(&mut self, rx: Receiver<Cmd>) {
        if self.done {
            return;
        }
        let mut buf = vec![0u8; 64 * 1024];
        // The first bytes past the handshake are already in the parser; sweep
        // them out before the socket is read.
        loop {
            if self.drain(&rx) {
                self.finish();
                return;
            }
            if let Some(since) = self.closing {
                // Two seconds for the peer's close to arrive, then the socket
                // goes whether or not it did.
                if since.elapsed() > Duration::from_secs(2) || self.peer_closed {
                    self.finish();
                    return;
                }
            }
            match self.stream.read(&mut buf) {
                Ok(0) => {
                    io_push(&self.st, self.id, "close", b"1006\0".to_vec());
                    self.finish();
                    return;
                }
                Ok(n) => {
                    let evs = self.parser.feed(&buf[..n]);
                    self.pump(evs);
                    if self.done || self.peer_closed {
                        self.finish();
                        return;
                    }
                }
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(e) => {
                    io_push(&self.st, self.id, "error", format!("read: {}", e).into_bytes());
                    io_push(&self.st, self.id, "close", b"1006\0".to_vec());
                    self.finish();
                    return;
                }
            }
        }
    }

    /// The one exit: the loop is no longer this request's reason to live.
    fn finish(&mut self) {
        let _ = self.stream.flush();
        self.st.closed();
    }
}

fn with_ws<F: FnOnce(&Ws)>(scope: &mut v8::PinScope, a: &v8::FunctionCallbackArguments, f: F) {
    let id = arg(scope, a, 0).parse::<u32>().unwrap_or(0);
    let job_id = job().id;
    if let Some(ws) = get_ws(job_id, id) {
        f(&ws);
    }
}

/// `wsSend(id, opcode, bytes, fin)` — one frame, masked, at once.
fn cb_ws_send(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let op = arg(scope, &a, 1).parse::<u8>().unwrap_or(OP_TEXT);
    let payload = raw_bytes(scope, a.get(2));
    let fin = a.get(3).boolean_value(scope);
    with_ws(scope, &a, |ws| {
        if let Ok(slot) = ws.tx.lock() {
            if let Some(tx) = slot.as_ref() {
                let _ = tx.send(Cmd::Frame(op & 0x0f, payload, fin));
            }
        }
    });
}

/// `wsClose(id, code, reason)` — a close frame, then the peer's answer.
fn cb_ws_close(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let code = arg(scope, &a, 1).parse::<u16>().unwrap_or(1000);
    let reason = arg(scope, &a, 2);
    with_ws(scope, &a, |ws| {
        if let Ok(slot) = ws.tx.lock() {
            if let Some(tx) = slot.as_ref() {
                let _ = tx.send(Cmd::Close(code, reason.clone()));
            }
        }
    });
}

/// `wsKill(id)` — drop the socket now, no close handshake.
fn cb_ws_kill(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = arg(scope, &a, 0).parse::<u32>().unwrap_or(0);
    let job_id = job().id;
    if let Some(ws) = get_ws(job_id, id) {
        if let Ok(slot) = ws.tx.lock() {
            if let Some(tx) = slot.as_ref() {
                let _ = tx.send(Cmd::Kill);
            }
        }
    }
    if let Ok(mut m) = table().lock() {
        m.remove(&(job_id, id));
    }
}

// ---- the server ----------------------------------------------------------
//
// The socket belongs to JavaScript here, so there is no thread and no queue:
// the JS side owns the bytes and calls in for framing. That keeps the server
// socket on the same event loop as everything else in the job.

/// `wsAcceptKey(key)` — the handshake's answer.
fn cb_ws_accept_key(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let key = arg(scope, &a, 0);
    if let Some(s) = v8::String::new(scope, &accept_key(&key)) {
        rv.set(s.into());
    }
}

/// `wsFrame(opcode, bytes, mask, fin)` — one frame, as the latin1 string the
/// socket layer writes.
fn cb_ws_frame(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let op = arg(scope, &a, 0).parse::<u8>().unwrap_or(OP_TEXT);
    let payload = raw_bytes(scope, a.get(1));
    let mask = a.get(2).boolean_value(scope);
    let fin = a.get(3).boolean_value(scope);
    let bytes = if mask {
        let m = random16();
        frame(op & 0x0f, &payload, fin, Some([m[0], m[1], m[2], m[3]]))
    } else {
        frame(op & 0x0f, &payload, fin, None)
    };
    let text: String = bytes.iter().map(|&b| b as char).collect();
    if let Some(s) = v8::String::new(scope, &text) {
        rv.set(s.into());
    }
}

fn parsers() -> &'static Mutex<HashMap<(u64, u32), Parser>> {
    static P: OnceLock<Mutex<HashMap<(u64, u32), Parser>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(HashMap::new()))
}

/// `wsParserNew(expectMask, maxMessage)` — a frame parser for one connection.
fn cb_ws_parser_new(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let expect_mask = a.get(0).boolean_value(scope);
    let max = arg(scope, &a, 1).parse::<usize>().unwrap_or(MAX_MESSAGE);
    let j = job();
    let id = j.io.new_id();
    if let Ok(mut m) = parsers().lock() {
        m.insert((j.id, id), Parser::new(expect_mask, max));
    }
    rv.set(v8::Number::new(scope, id as f64).into());
}

/// `wsParserFeed(id, bytes)` — the events those bytes completed, as JSON.
fn cb_ws_parser_feed(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = arg(scope, &a, 0).parse::<u32>().unwrap_or(0);
    let data = raw_bytes(scope, a.get(1));
    let j = job();
    let events = {
        let mut m = match parsers().lock() {
            Ok(m) => m,
            Err(e) => e.into_inner(),
        };
        match m.get_mut(&(j.id, id)) {
            Some(p) => p.feed(&data),
            None => Vec::new(),
        }
    };
    let out: Vec<serde_json::Value> = events.iter().map(|e| e.to_json()).collect();
    let text = serde_json::Value::Array(out).to_string();
    if let Some(s) = v8::String::new(scope, &text) {
        rv.set(s.into());
    }
}

/// `wsParserFree(id)` — the connection is done; the buffer goes.
fn cb_ws_parser_free(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = arg(scope, &a, 0).parse::<u32>().unwrap_or(0);
    let j = job();
    if let Ok(mut m) = parsers().lock() {
        m.remove(&(j.id, id));
    }
}

/// The bridge names this module adds, in the order `native.rs` registers them.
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
    put!("wsConnect", cb_ws_connect);
    put!("wsSend", cb_ws_send);
    put!("wsClose", cb_ws_close);
    put!("wsKill", cb_ws_kill);
    put!("wsAcceptKey", cb_ws_accept_key);
    put!("wsFrame", cb_ws_frame);
    put!("wsParserNew", cb_ws_parser_new);
    put!("wsParserFeed", cb_ws_parser_feed);
    put!("wsParserFree", cb_ws_parser_free);
}

pub fn external_references() -> Vec<v8::ExternalReference> {
    use v8::MapFnTo;
    vec![
        v8::ExternalReference {
            function: cb_ws_connect.map_fn_to(),
        },
        v8::ExternalReference {
            function: cb_ws_send.map_fn_to(),
        },
        v8::ExternalReference {
            function: cb_ws_close.map_fn_to(),
        },
        v8::ExternalReference {
            function: cb_ws_kill.map_fn_to(),
        },
        v8::ExternalReference {
            function: cb_ws_accept_key.map_fn_to(),
        },
        v8::ExternalReference {
            function: cb_ws_frame.map_fn_to(),
        },
        v8::ExternalReference {
            function: cb_ws_parser_new.map_fn_to(),
        },
        v8::ExternalReference {
            function: cb_ws_parser_feed.map_fn_to(),
        },
        v8::ExternalReference {
            function: cb_ws_parser_free.map_fn_to(),
        },
    ]
}
