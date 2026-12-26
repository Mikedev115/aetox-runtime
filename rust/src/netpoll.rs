//! Shared poll reactors for every plain TCP socket in the process.
//!
//! Before this, each connected socket owned two OS threads (a reader blocked
//! in `read`, a writer blocked in `recv`/`write_all`) and a 64 KB read buffer.
//! A keep-alive HTTP server with 50 connections therefore carried 100 threads
//! and 3.2 MB of read buffers for work that is mostly idle between requests.
//! Here a small fixed pool of reactor threads owns `mio::Poll` (IOCP on
//! Windows, epoll on Linux), every socket is non-blocking, and each reactor
//! reuses one 64 KB read buffer across all of its connections. Two shards are
//! used because one Windows reactor saturates a single core at about 45k
//! req/s in the loopback write syscall; connections are round-robined across
//! the shards so responses spread over two cores while the thread count stays
//! far below the old 2-per-connection pair.
//!
//! The contract is the same one the old reader/writer pair kept:
//! - commands arrive over the per-socket `mpsc` channel; `SockEntry::send`
//!   calls the wake hook installed at registration, so the reactor wakes
//!   immediately and drains the channel;
//! - `Data` bytes are coalesced into one non-blocking write when possible, a
//!   partial write keeps its offset until the socket is writable again;
//! - `End` flushes then shuts down the write half and keeps reading;
//! - `Close` flushes then shuts down both halves;
//! - EOF is `end` then `close`; a read error is `error` then `end` then
//!   `close`; the live count is released in the same single place as before.
//!
//! TLS (`tls_pump`), HTTP/2, UDP and child processes keep their own threads:
//! they still use `SockEntry::send` over the same channel and simply leave the
//! wake hook unset.

use crate::host::{NetState, SockCmd, SockEntry};
use crate::native::{SOCK_READ_CALLS, SOCK_WRITE_BYTES, SOCK_WRITE_CALLS};
use mio::net::TcpStream as MioStream;
use mio::{Events, Interest, Poll, Token, Waker};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::Duration;

const WAKE_TOKEN: Token = Token(0);
const READ_BUF: usize = 64 * 1024;
const REACTOR_SHARDS: usize = 2;

struct WakeShared {
    waker: Waker,
    /// Tokens whose channels received new commands, waiting for the reactor to
    /// drain them. A token is only queued once until the reactor takes it.
    dirty: Mutex<Vec<usize>>,
}

impl WakeShared {
    fn wake_token(&self, token: usize) {
        let mut d = self.dirty.lock().unwrap_or_else(|e| e.into_inner());
        if d.contains(&token) {
            return;
        }
        d.push(token);
        drop(d);
        let _ = self.waker.wake();
    }
}

enum ReactorCmd {
    Register {
        stream: std::net::TcpStream,
        st: Arc<NetState>,
        id: u32,
        entry: Arc<SockEntry>,
        rx: mpsc::Receiver<SockCmd>,
        events: Vec<(u32, &'static str, Vec<u8>)>,
        reply: mpsc::Sender<Result<(), String>>,
    },
}

struct ReactorHandle {
    tx: mpsc::Sender<ReactorCmd>,
    shared: Arc<WakeShared>,
}

struct ReactorPool {
    handles: Vec<ReactorHandle>,
}

struct Conn {
    st: Arc<NetState>,
    id: u32,
    stream: MioStream,
    rx: mpsc::Receiver<SockCmd>,
    out: Vec<u8>,
    out_off: usize,
    end_after_flush: bool,
    end_done: bool,
    close_after_flush: bool,
    close_done: bool,
    write_dead: bool,
    writable_armed: bool,
    /// The other side has said all it will. What this side still has to say goes out
    /// first; the connection is finished when both have ended.
    read_done: bool,
    token: Token,
}

static REACTORS: OnceLock<Result<ReactorPool, String>> = OnceLock::new();
static NEXT_SHARD: AtomicUsize = AtomicUsize::new(0);

fn reactors() -> Result<&'static ReactorPool, String> {
    REACTORS
        .get_or_init(start_reactors)
        .as_ref()
        .map_err(|e| e.clone())
}

fn start_reactors() -> Result<ReactorPool, String> {
    let mut handles = Vec::with_capacity(REACTOR_SHARDS);
    for i in 0..REACTOR_SHARDS {
        let poll = Poll::new().map_err(|e| format!("net reactor poll: {}", e))?;
        let waker = Waker::new(poll.registry(), WAKE_TOKEN)
            .map_err(|e| format!("net reactor waker: {}", e))?;
        let (tx, rx) = mpsc::channel::<ReactorCmd>();
        let shared = Arc::new(WakeShared {
            waker,
            dirty: Mutex::new(Vec::new()),
        });
        let shared2 = shared.clone();
        std::thread::Builder::new()
            .name(format!("net-reactor-{}", i))
            .spawn(move || reactor_loop(poll, rx, shared2))
            .map_err(|e| format!("net reactor thread: {}", e))?;
        handles.push(ReactorHandle { tx, shared });
    }
    Ok(ReactorPool { handles })
}

/// Register a connected plain TCP socket with a shared reactor. `rx` was
/// created with the socket, so anything queued before registration (writes
/// before `connect`, or a `Close` from a destroy that raced the connect) is
/// drained in order before the first poll. `events` are queued before the
/// reactor can read the socket, so `connection`/`open` always precede `data`.
/// Fails only when the socket cannot be made non-blocking or registered.
pub fn register(
    st: &Arc<NetState>,
    id: u32,
    entry: &Arc<SockEntry>,
    stream: std::net::TcpStream,
    rx: mpsc::Receiver<SockCmd>,
    events: Vec<(u32, &'static str, Vec<u8>)>,
) -> Result<(), String> {
    let pool = reactors()?;
    let shard = NEXT_SHARD.fetch_add(1, Ordering::Relaxed) % pool.handles.len();
    let r = &pool.handles[shard];
    let (reply_tx, reply_rx) = mpsc::channel::<Result<(), String>>();
    r.tx
        .send(ReactorCmd::Register {
            stream,
            st: st.clone(),
            id,
            entry: entry.clone(),
            rx,
            events,
            reply: reply_tx,
        })
        .map_err(|_| "net reactor stopped".to_string())?;
    let _ = r.shared.waker.wake();
    reply_rx
        .recv()
        .map_err(|_| "net reactor stopped".to_string())?
}

fn reactor_loop(mut poll: Poll, cmd_rx: mpsc::Receiver<ReactorCmd>, shared: Arc<WakeShared>) {
    let mut conns: HashMap<usize, Conn> = HashMap::new();
    let mut next_token: usize = 1;
    let mut read_buf = vec![0u8; READ_BUF];
    let mut events = Events::with_capacity(1024);
    loop {
        while let Ok(cmd) = cmd_rx.try_recv() {
            handle_register(&poll, &shared, &mut conns, &mut next_token, cmd);
        }
        loop {
            let tokens: Vec<usize> = {
                let mut d = shared.dirty.lock().unwrap_or_else(|e| e.into_inner());
                std::mem::take(&mut *d)
            };
            if tokens.is_empty() {
                break;
            }
            for tok in tokens {
                if let Some(c) = conns.get_mut(&tok) {
                    drive_writes(c, &poll);
                }
                finish_if_over(&mut conns, &poll, tok);
            }
        }
        match poll.poll(&mut events, None) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                std::thread::sleep(Duration::from_millis(1));
                continue;
            }
        }
        for ev in events.iter() {
            let tok = ev.token().0;
            if tok == WAKE_TOKEN.0 {
                continue;
            }
            let readable = ev.is_readable() || ev.is_read_closed() || ev.is_error();
            let writable = ev.is_writable() || ev.is_write_closed();
            if !readable && !writable {
                continue;
            }
            handle_event(&poll, &mut conns, tok, readable, writable, &mut read_buf);
        }
    }
}

fn handle_register(
    poll: &Poll,
    shared: &Arc<WakeShared>,
    conns: &mut HashMap<usize, Conn>,
    next_token: &mut usize,
    cmd: ReactorCmd,
) {
    let ReactorCmd::Register {
        stream,
        st,
        id,
        entry,
        rx,
        events,
        reply,
    } = cmd;
    let tok_num = *next_token;
    *next_token += 1;
    let token = Token(tok_num);
    let res = (|| -> Result<(), String> {
        stream
            .set_nonblocking(true)
            .map_err(|e| e.to_string())?;
        let _ = stream.set_nodelay(true);
        let mut mio_stream = MioStream::from_std(stream);
        poll.registry()
            .register(&mut mio_stream, token, Interest::READABLE)
            .map_err(|e| e.to_string())?;
        let shared_w = shared.clone();
        let tok = tok_num;
        entry.set_wake(Arc::new(move || shared_w.wake_token(tok)));
        conns.insert(
            tok_num,
            Conn {
                st,
                id,
                stream: mio_stream,
                rx,
                out: Vec::new(),
                out_off: 0,
                end_after_flush: false,
                end_done: false,
                close_after_flush: false,
                close_done: false,
                write_dead: false,
                writable_armed: false,
                read_done: false,
                token,
            },
        );
        Ok(())
    })();
    match res {
        Ok(()) => {
            if let Some(c) = conns.get_mut(&tok_num) {
                // connection/open (or open) go out before the first poll can
                // deliver data: a request already buffered in the socket must
                // not overtake the event that creates its JS object.
                let st = c.st.clone();
                for (eid, kind, data) in events {
                    st.push(eid, kind, data);
                }
                drive_writes(c, poll);
            }
            let _ = reply.send(Ok(()));
        }
        Err(e) => {
            let _ = reply.send(Err(e));
        }
    }
}

fn handle_event(
    poll: &Poll,
    conns: &mut HashMap<usize, Conn>,
    tok: usize,
    readable: bool,
    writable: bool,
    read_buf: &mut [u8],
) {
    if readable {
        let Some(c) = conns.get_mut(&tok) else {
            return;
        };
        if !c.read_done {
            match read_ready(c, read_buf) {
                ReadSo::More => {}
                ReadSo::Failed => {
                    finish_conn(conns, poll, tok);
                    return;
                }
                ReadSo::Ended => {
                    c.read_done = true;
                    c.st.push(c.id, "end", Vec::new());
                    // From here only its writes are of interest.
                    let _ = poll.registry().reregister(&mut c.stream, c.token, Interest::WRITABLE);
                    c.writable_armed = true;
                    drive_writes(c, poll);
                    finish_if_over(conns, poll, tok);
                    return;
                }
            }
        }
    }
    if writable {
        if let Some(c) = conns.get_mut(&tok) {
            drive_writes(c, poll);
        }
        finish_if_over(conns, poll, tok);
    }
}

/// Finishes a connection whose two sides have both ended, or that no job holds.
fn finish_if_over(conns: &mut HashMap<usize, Conn>, poll: &Poll, tok: usize) {
    let over = conns
        .get(&tok)
        .is_some_and(|c| c.read_done && (c.end_done || c.close_done || c.write_dead || c.st.get(c.id).is_none()));
    if over {
        finish_conn(conns, poll, tok);
    }
}

enum ReadSo {
    More,
    Ended,
    Failed,
}

/// Reads until WouldBlock, the end, or an error, which is queued as `error`.
fn read_ready(c: &mut Conn, buf: &mut [u8]) -> ReadSo {
    loop {
        match c.stream.read(buf) {
            Ok(0) => return ReadSo::Ended,
            Ok(n) => {
                SOCK_READ_CALLS.fetch_add(1, Ordering::Relaxed);
                c.st.push(c.id, "data", buf[..n].to_vec());
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return ReadSo::More,
            Err(e) => {
                c.st.push(
                    c.id,
                    "error",
                    format!("read {}: {}", e.kind(), e).into_bytes(),
                );
                return ReadSo::Failed;
            }
        }
    }
}

fn finish_conn(conns: &mut HashMap<usize, Conn>, poll: &Poll, tok: usize) {
    let Some(mut c) = conns.remove(&tok) else {
        return;
    };
    let _ = poll.registry().deregister(&mut c.stream);
    if !c.read_done {
        c.st.push(c.id, "end", Vec::new());
    }
    c.st.push(c.id, "close", Vec::new());
    // Whoever is second — this close, or an earlier `unref()` — does not
    // touch the count again.
    let counted = c
        .st
        .get(c.id)
        .map(|e| !e.released.swap(true, Ordering::SeqCst))
        .unwrap_or(true);
    c.st.forget(c.id);
    if counted {
        c.st.closed();
    }
}

/// Pull every queued command into the connection's pending buffer/flags, in
/// channel order, the same way the old writer thread drained its channel.
fn drain_commands(c: &mut Conn) {
    loop {
        match c.rx.try_recv() {
            Ok(SockCmd::Data(d)) => {
                if c.end_after_flush
                    || c.close_after_flush
                    || c.end_done
                    || c.close_done
                    || c.write_dead
                {
                    continue;
                }
                if c.out_off >= READ_BUF {
                    c.out.drain(..c.out_off);
                    c.out_off = 0;
                }
                c.out.extend_from_slice(&d);
            }
            Ok(SockCmd::End) => {
                if !c.close_after_flush && !c.close_done {
                    c.end_after_flush = true;
                }
            }
            Ok(SockCmd::Close) => {
                c.close_after_flush = true;
            }
            Err(mpsc::TryRecvError::Empty) => break,
            Err(mpsc::TryRecvError::Disconnected) => break,
        }
    }
}

fn set_interest(c: &mut Conn, poll: &Poll, writable: bool) {
    if c.read_done || c.writable_armed == writable {
        return;
    }
    let interests = if writable {
        Interest::READABLE | Interest::WRITABLE
    } else {
        Interest::READABLE
    };
    let token = c.token;
    if poll
        .registry()
        .reregister(&mut c.stream, token, interests)
        .is_ok()
    {
        c.writable_armed = writable;
    }
}

/// Drain commands, flush as much pending output as the socket takes, then
/// perform a pending `End`/`Close` once all bytes queued before it are out.
fn drive_writes(c: &mut Conn, poll: &Poll) {
    if c.close_done {
        set_interest(c, poll, false);
        return;
    }
    drain_commands(c);
    if c.write_dead {
        c.out.clear();
        c.out_off = 0;
        set_interest(c, poll, false);
        return;
    }
    let mut blocked = false;
    while c.out_off < c.out.len() {
        match c.stream.write(&c.out[c.out_off..]) {
            Ok(0) => {
                c.write_dead = true;
                break;
            }
            Ok(n) => {
                SOCK_WRITE_CALLS.fetch_add(1, Ordering::Relaxed);
                SOCK_WRITE_BYTES.fetch_add(n as u64, Ordering::Relaxed);
                c.out_off += n;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                blocked = true;
                break;
            }
            Err(_) => {
                c.write_dead = true;
                break;
            }
        }
    }
    if c.out_off >= c.out.len() {
        c.out.clear();
        c.out_off = 0;
    } else if c.out_off >= READ_BUF {
        c.out.drain(..c.out_off);
        c.out_off = 0;
    }
    if !c.write_dead && c.out.is_empty() {
        if c.close_after_flush && !c.close_done {
            let _ = c.stream.shutdown(std::net::Shutdown::Both);
            c.close_done = true;
        } else if c.end_after_flush && !c.end_done {
            let _ = c.stream.shutdown(std::net::Shutdown::Write);
            c.end_done = true;
        }
    }
    if c.write_dead {
        c.out.clear();
        c.out_off = 0;
        set_interest(c, poll, false);
        return;
    }
    let need_writable = !c.close_done && (!c.out.is_empty() || blocked);
    set_interest(c, poll, need_writable);
}
