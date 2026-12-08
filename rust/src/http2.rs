//! `node:http2` — one driver thread per connection.
//!
//! The shape is the one `native.rs` already draws for sockets: the isolate
//! thread never touches protocol state, it posts a command into a channel and
//! reads events off the net queue. What differs is that the frame layer is a
//! state machine over an async transport, so this file owns a small poll loop
//! (see `H2Io`) instead of a blocking read: `h2` is generic over tokio's
//! `AsyncRead`/`AsyncWrite`, and the loop polls the connection future itself,
//! which is why no tokio runtime, reactor or worker thread is ever started.
//!
//! The TLS stack is `tls.rs`'s, unchanged apart from the ALPN list that
//! `build_server_alpn`/`build_client_alpn` add — a cleartext `h2c` connection
//! goes through the same pump because `TcpStream` also implements `TlsIo`.

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

use bytes::Bytes;
use h2::{RecvStream, SendStream};
use http::{HeaderMap, HeaderName, HeaderValue, Method, Request, Response, StatusCode, Uri, Version};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::host::{H2Entry, NetState};
use crate::tls;

/// What the JS thread asks of a session. `local` is the id the JS side gave the
/// stream: for a client stream it is chosen before the command is posted, so
/// `session.request()` can answer synchronously; for a server stream the driver
/// chooses it and reports it on `h2-stream`.
pub enum H2Cmd {
    /// Client: open a stream. `headers` is a JSON array of `[name, value]`
    /// pairs, pseudo-headers included.
    Request {
        local: u32,
        headers: String,
        end_stream: bool,
    },
    /// Server: send the response headers.
    Respond {
        local: u32,
        headers: String,
        end_stream: bool,
    },
    /// One DATA frame's worth of body.
    Write { local: u32, data: Vec<u8> },
    /// End the stream with no more data.
    End { local: u32 },
    /// An additional HEADERS block. `h2` spells this `send_trailers`, and it
    /// closes the send half, which is what a trailer block means.
    Trailers { local: u32, headers: String },
    /// RST_STREAM with a Node error code.
    Reset { local: u32, code: u32 },
    /// GOAWAY and close once the open streams finish.
    Close,
}

/// A waker that does nothing: the loop below is the executor, so a wake means
/// "poll again", which is what the loop is about to do anyway.
struct NoopWake;
impl Wake for NoopWake {
    fn wake(self: Arc<Self>) {}
}

fn noop_waker() -> Waker {
    Waker::from(Arc::new(NoopWake))
}

/// A blocking socket seen through tokio's async traits.
///
/// `poll_read` reads for at most the socket's 20 ms timeout and then answers
/// `Pending`, which is what lets a command from the JS thread be handled while
/// the peer is silent — the same trick `tls_pump` uses, for the same reason.
/// `poll_write` writes and flushes in one go: a rustls `StreamOwned` buffers
/// plaintext into records, so a write that is not followed by a flush sits in
/// the record buffer until the next frame fills it.
pub struct H2Io<S: tls::TlsIo> {
    io: S,
}

impl<S: tls::TlsIo> H2Io<S> {
    pub fn new(io: S) -> Self {
        H2Io { io }
    }
}

// The socket inside is only ever reached through `&mut self`, and nothing is
// ever moved out of it, so the adapter is safe to move after it is pinned —
// which is what `h2`'s futures require of the transport they own.
impl<S: tls::TlsIo> Unpin for H2Io<S> {}

fn retryable(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
    )
}

impl<S: tls::TlsIo> AsyncRead for H2Io<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let me = self.get_mut();
        let dst = buf.initialize_unfilled();
        if dst.is_empty() {
            return Poll::Ready(Ok(()));
        }
        match me.io.read(dst) {
            // A zero-length read on a non-empty buffer is EOF, which is what
            // the `AsyncRead` contract says too.
            Ok(0) => Poll::Ready(Ok(())),
            Ok(n) => {
                buf.advance(n);
                Poll::Ready(Ok(()))
            }
            Err(e) if retryable(&e) => {
                cx.waker().wake_by_ref();
                Poll::Pending
            }
            Err(e) => Poll::Ready(Err(e)),
        }
    }
}

impl<S: tls::TlsIo> AsyncWrite for H2Io<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let me = self.get_mut();
        match me.io.write_all(data).and_then(|_| me.io.flush()) {
            Ok(()) => Poll::Ready(Ok(data.len())),
            Err(e) => Poll::Ready(Err(e)),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let me = self.get_mut();
        Poll::Ready(me.io.flush())
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let me = self.get_mut();
        me.io.send_close_notify();
        let _ = me.io.flush();
        Poll::Ready(Ok(()))
    }
}

// ---- headers --------------------------------------------------------------

/// `[["name","value"], ...]` in, the pseudo-headers and a header map out.
///
/// `http`'s header names do not accept `:`, and `h2` reads the pseudo-headers
/// from the request's method/URI and the response's status instead of from the
/// map, so they are split here rather than passed through.
fn parse_headers(json: &str) -> Result<(Vec<(String, String)>, HeaderMap), String> {
    let v: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("headers: {}", e))?;
    let arr = v.as_array().ok_or("headers: not a list")?;
    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut map = HeaderMap::new();
    for item in arr {
        let Some(pair) = item.as_array() else { continue };
        if pair.len() != 2 {
            continue;
        }
        let name = pair[0].as_str().unwrap_or("").to_ascii_lowercase();
        let value = match &pair[1] {
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        if name.is_empty() {
            continue;
        }
        if name.starts_with(':') {
            pairs.push((name, value));
            continue;
        }
        let Ok(n) = HeaderName::from_bytes(name.as_bytes()) else {
            continue;
        };
        if let Ok(val) = HeaderValue::from_str(&value) {
            map.append(n, val);
        }
    }
    Ok((pairs, map))
}

fn pseudo(pairs: &[(String, String)], name: &str) -> Option<String> {
    pairs
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.clone())
}

/// A header map as `[["name","value"], ...]`, one entry per value so a repeated
/// header (`set-cookie`) keeps every value it was given.
fn headers_json(prefix: &[(&str, String)], map: &HeaderMap) -> String {
    let mut out: Vec<(String, String)> = prefix
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect();
    for (name, value) in map.iter() {
        if let Ok(s) = value.to_str() {
            out.push((name.as_str().to_string(), s.to_string()));
        }
    }
    let list: Vec<serde_json::Value> = out
        .into_iter()
        .map(|(k, v)| serde_json::json!([k, v]))
        .collect();
    serde_json::Value::Array(list).to_string()
}

// ---- session state --------------------------------------------------------

struct Stream {
    /// The h2 send half. `None` on the server until `respond()`; writes that
    /// arrive before that are held in `queued`, which is what Node's stream
    /// does too.
    send: Option<SendStream<Bytes>>,
    /// The server's response handle, until the response headers go out.
    respond: Option<h2::server::SendResponse<Bytes>>,
    /// The body half, once there is one: the request body on the server, the
    /// response body on the client.
    recv: Option<RecvStream>,
    /// The client's pending response.
    response: Option<Pin<Box<h2::client::ResponseFuture>>>,
    queued: Vec<Vec<u8>>,
    /// An additional HEADERS block asked for before the stream ended. `h2`
    /// only offers it as `send_trailers`, which closes the send half, so it
    /// waits here and leaves with the end of the stream rather than cutting
    /// the body short.
    trailers: Option<HeaderMap>,
    /// The end of the stream has been asked for but not sent yet.
    end_queued: bool,
    /// This side has sent END_STREAM.
    sent_end: bool,
}

impl Stream {
    fn new() -> Stream {
        Stream {
            send: None,
            respond: None,
            recv: None,
            response: None,
            queued: Vec::new(),
            trailers: None,
            end_queued: false,
            sent_end: false,
        }
    }
}

fn stream_event(st: &NetState, sid: u32, kind: &'static str, local: u32, tail: &[u8]) {
    let mut data = local.to_string().into_bytes();
    if !tail.is_empty() {
        data.push(0);
        data.extend_from_slice(tail);
    }
    st.push(sid, kind, data);
}

/// The one place a session leaves the live count: whichever of the driver and
/// a job-end `close_all` gets there first, the count moves once.
fn finish(st: &NetState, sid: u32, entry: &Arc<H2Entry>) {
    st.h2_forget(sid);
    st.push(sid, "h2-close", Vec::new());
    if !entry.released.swap(true, Ordering::SeqCst) {
        st.closed();
    }
}

/// Send whatever is queued on one stream. `send_data` buffers inside `h2` and
/// is flushed by the next connection poll, so this cannot block.
fn flush_stream(st: &NetState, sid: u32, local: u32, s: &mut Stream) {
    if s.sent_end {
        s.queued.clear();
        return;
    }
    let Some(send) = s.send.as_mut() else { return };
    for data in std::mem::take(&mut s.queued) {
        if let Err(e) = send.send_data(Bytes::from(data), false) {
            stream_event(st, sid, "h2-stream-error", local, e.to_string().as_bytes());
            return;
        }
    }
    if s.end_queued {
        s.end_queued = false;
        s.sent_end = true;
        let out = match s.trailers.take() {
            Some(map) => send.send_trailers(map),
            None => send.send_data(Bytes::new(), true),
        };
        if let Err(e) = out {
            stream_event(st, sid, "h2-stream-error", local, e.to_string().as_bytes());
        }
    }
}

/// Read whatever the peer has already delivered on one stream, hand it to JS,
/// and give the flow-control window back: this runtime forwards bodies
/// unboundedly, so holding the window would stall a body over 64 KiB.
fn poll_recv(st: &NetState, sid: u32, local: u32, s: &mut Stream, cx: &mut Context<'_>) {
    let Some(recv) = s.recv.as_mut() else { return };
    loop {
        match recv.poll_data(cx) {
            Poll::Ready(Some(Ok(chunk))) => {
                let n = chunk.len();
                let _ = recv.flow_control().release_capacity(n);
                stream_event(st, sid, "h2-data", local, &chunk);
            }
            Poll::Ready(Some(Err(e))) => {
                stream_event(st, sid, "h2-stream-error", local, e.to_string().as_bytes());
                s.recv = None;
                return;
            }
            Poll::Ready(None) => {
                // A trailer block, if there is one, follows the last DATA
                // frame; Node reports it as its own event.
                if let Poll::Ready(Ok(Some(map))) = recv.poll_trailers(cx) {
                    let head = headers_json(&[], &map);
                    stream_event(st, sid, "h2-trailers", local, head.as_bytes());
                }
                s.recv = None;
                stream_event(st, sid, "h2-end", local, &[]);
                return;
            }
            Poll::Pending => return,
        }
    }
}

enum CmdOut {
    Ok,
    Close,
    Fail(u32, String),
}

/// Report one command's outcome and answer whether the session should close.
fn note(st: &NetState, sid: u32, out: CmdOut) -> bool {
    match out {
        CmdOut::Ok => false,
        CmdOut::Close => true,
        CmdOut::Fail(local, msg) => {
            stream_event(st, sid, "h2-stream-error", local, msg.as_bytes());
            false
        }
    }
}

/// The client's stream ids are chosen on the JS thread (`session.request()`
/// answers synchronously), so the server's are taken from a range that cannot
/// meet them.
const SERVER_LOCAL_BASE: u32 = 0x4000_0000;

// ---- the driver -----------------------------------------------------------

/// One connection, start to finish. `alpn` is what the TLS handshake agreed to
/// (empty for cleartext `h2c`) and is only reported to JS.
pub fn drive_server<S: tls::TlsIo>(
    st: Arc<NetState>,
    sid: u32,
    entry: Arc<H2Entry>,
    io: S,
    rx: mpsc::Receiver<H2Cmd>,
    alpn: String,
) {
    // The socket's own read timeout is what paces the loop: 20 ms is short
    // enough that a JS command never waits on a silent peer, and long enough
    // that an idle session is 50 wake-ups a second and not a spin.
    io.set_read_timeout(Duration::from_millis(20));
    let waker = noop_waker();
    let mut cx = Context::from_waker(&waker);
    if let Err(e) = run_server(&st, sid, io, &mut cx, &alpn, rx) {
        st.push(sid, "h2-error", e.into_bytes());
    }
    finish(&st, sid, &entry);
}

pub fn drive_client<S: tls::TlsIo>(
    st: Arc<NetState>,
    sid: u32,
    entry: Arc<H2Entry>,
    io: S,
    rx: mpsc::Receiver<H2Cmd>,
    alpn: String,
) {
    io.set_read_timeout(Duration::from_millis(20));
    let waker = noop_waker();
    let mut cx = Context::from_waker(&waker);
    if let Err(e) = run_client(&st, sid, io, &mut cx, &alpn, rx) {
        st.push(sid, "h2-error", e.into_bytes());
    }
    finish(&st, sid, &entry);
}

/// The `:method`/`:path`/`:scheme`/`:authority` a request carried, plus its
/// regular headers, in the order Node lists them.
fn server_headers(req: &Request<RecvStream>) -> String {
    let uri = req.uri();
    let path = uri
        .path_and_query()
        .map(|p| p.as_str().to_string())
        .unwrap_or_else(|| "/".to_string());
    let authority = uri
        .authority()
        .map(|a| a.as_str().to_string())
        .or_else(|| {
            req.headers()
                .get("host")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string())
        })
        .unwrap_or_default();
    let scheme = uri
        .scheme_str()
        .map(|s| s.to_string())
        .unwrap_or_else(|| "https".to_string());
    headers_json(
        &[
            (":method", req.method().as_str().to_string()),
            (":path", path),
            (":scheme", scheme),
            (":authority", authority),
        ],
        req.headers(),
    )
}

fn client_response_headers(resp: &Response<RecvStream>) -> String {
    headers_json(
        &[(":status", resp.status().as_u16().to_string())],
        resp.headers(),
    )
}

fn run_server<S: tls::TlsIo>(
    st: &Arc<NetState>,
    sid: u32,
    io: S,
    cx: &mut Context<'_>,
    alpn: &str,
    rx: mpsc::Receiver<H2Cmd>,
) -> Result<(), String> {
    let mut handshake = Box::pin(h2::server::handshake(H2Io::new(io)));
    let mut conn = loop {
        match handshake.as_mut().poll(cx) {
            Poll::Ready(Ok(c)) => break c,
            Poll::Ready(Err(e)) => return Err(format!("http2 handshake: {}", e)),
            Poll::Pending => {}
        }
    };
    st.push(sid, "h2-connect", alpn.as_bytes().to_vec());
    let mut streams: HashMap<u32, Stream> = HashMap::new();
    let mut next_local: u32 = SERVER_LOCAL_BASE;
    let mut closing = false;
    loop {
        // 1. what JS asked for
        loop {
            match rx.try_recv() {
                Ok(cmd) => {
                    if note(st, sid, apply_server_cmd(st, sid, &mut streams, cmd)) {
                        closing = true;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    closing = true;
                    break;
                }
            }
        }
        // 2. the connection: new streams, frames, and the peer's close
        let mut gone = false;
        loop {
            match conn.poll_accept(cx) {
                Poll::Ready(Some(Ok((req, respond)))) => {
                    let local = next_local;
                    next_local += 1;
                    let head = server_headers(&req);
                    let body = req.into_body();
                    let real = body.stream_id().as_u32();
                    let mut s = Stream::new();
                    s.respond = Some(respond);
                    s.recv = Some(body);
                    streams.insert(local, s);
                    let mut tail = real.to_string().into_bytes();
                    tail.push(0);
                    tail.extend_from_slice(head.as_bytes());
                    stream_event(st, sid, "h2-stream", local, &tail);
                }
                Poll::Ready(Some(Err(e))) => {
                    st.push(sid, "h2-error", e.to_string().into_bytes());
                    gone = true;
                    break;
                }
                Poll::Ready(None) => {
                    gone = true;
                    break;
                }
                Poll::Pending => break,
            }
        }
        // 3. bodies, and streams that are finished on both halves
        let mut done: Vec<u32> = Vec::new();
        for local in streams.keys().copied().collect::<Vec<u32>>() {
            let Some(s) = streams.get_mut(&local) else { continue };
            poll_recv(st, sid, local, s, cx);
            if s.recv.is_none() && s.sent_end {
                done.push(local);
            }
        }
        for local in done {
            streams.remove(&local);
            stream_event(st, sid, "h2-stream-close", local, &[]);
        }
        if gone {
            break;
        }
        if closing && streams.is_empty() {
            // One more poll flushes what the last command buffered.
            let _ = conn.poll_closed(cx);
            break;
        }
        // 4. nothing to do: wait for a command, briefly
        if let Ok(cmd) = rx.recv_timeout(Duration::from_millis(2)) {
            if note(st, sid, apply_server_cmd(st, sid, &mut streams, cmd)) {
                closing = true;
            }
        }
    }
    Ok(())
}

fn apply_server_cmd(
    st: &Arc<NetState>,
    sid: u32,
    streams: &mut HashMap<u32, Stream>,
    cmd: H2Cmd,
) -> CmdOut {
    match cmd {
        H2Cmd::Respond {
            local,
            headers,
            end_stream,
        } => {
            let Some(s) = streams.get_mut(&local) else {
                return CmdOut::Ok;
            };
            let Some(mut respond) = s.respond.take() else {
                return CmdOut::Fail(local, "response already sent".into());
            };
            let (pairs, map) = match parse_headers(&headers) {
                Ok(v) => v,
                Err(e) => return CmdOut::Fail(local, e),
            };
            let status = pseudo(&pairs, ":status")
                .and_then(|s| s.parse::<u16>().ok())
                .and_then(|s| StatusCode::from_u16(s).ok())
                .unwrap_or(StatusCode::OK);
            let mut builder = Response::builder().status(status);
            if let Some(h) = builder.headers_mut() {
                *h = map;
            }
            let resp = match builder.body(()) {
                Ok(r) => r,
                Err(e) => return CmdOut::Fail(local, e.to_string()),
            };
            match respond.send_response(resp, end_stream) {
                Ok(send) => {
                    s.send = Some(send);
                    if end_stream {
                        s.sent_end = true;
                        s.queued.clear();
                    }
                    flush_stream(st, sid, local, s);
                    CmdOut::Ok
                }
                Err(e) => CmdOut::Fail(local, e.to_string()),
            }
        }
        H2Cmd::Write { local, data } => {
            if let Some(s) = streams.get_mut(&local) {
                s.queued.push(data);
                flush_stream(st, sid, local, s);
            }
            CmdOut::Ok
        }
        H2Cmd::End { local } => {
            if let Some(s) = streams.get_mut(&local) {
                s.end_queued = true;
                flush_stream(st, sid, local, s);
            }
            CmdOut::Ok
        }
        H2Cmd::Trailers { local, headers } => {
            let Some(s) = streams.get_mut(&local) else {
                return CmdOut::Ok;
            };
            let (_, map) = match parse_headers(&headers) {
                Ok(v) => v,
                Err(e) => return CmdOut::Fail(local, e),
            };
            if s.send.is_none() {
                return CmdOut::Fail(local, "trailers before the response headers".into());
            }
            if s.sent_end {
                if let Some(send) = s.send.as_mut() {
                    let _ = send.send_trailers(map);
                }
            } else {
                // Held until the stream ends: `send_trailers` closes the send
                // half, so sending it now would cut off the body that follows.
                s.trailers = Some(map);
            }
            CmdOut::Ok
        }
        H2Cmd::Reset { local, code } => {
            if let Some(s) = streams.get_mut(&local) {
                if let Some(send) = s.send.as_mut() {
                    send.send_reset(h2::Reason::from(code));
                } else if let Some(mut respond) = s.respond.take() {
                    let _ = respond.send_reset(h2::Reason::from(code));
                }
            }
            CmdOut::Ok
        }
        H2Cmd::Close => CmdOut::Close,
        // A server never opens a stream of its own here: push promises are not
        // part of this surface.
        H2Cmd::Request { .. } => CmdOut::Ok,
    }
}

fn run_client<S: tls::TlsIo>(
    st: &Arc<NetState>,
    sid: u32,
    io: S,
    cx: &mut Context<'_>,
    alpn: &str,
    rx: mpsc::Receiver<H2Cmd>,
) -> Result<(), String> {
    let mut handshake = Box::pin(h2::client::handshake(H2Io::new(io)));
    let (mut send_request, conn) = loop {
        match handshake.as_mut().poll(cx) {
            Poll::Ready(Ok(v)) => break v,
            Poll::Ready(Err(e)) => return Err(format!("http2 handshake: {}", e)),
            Poll::Pending => {}
        }
    };
    let mut conn = Box::pin(conn);
    st.push(sid, "h2-connect", alpn.as_bytes().to_vec());
    let mut streams: HashMap<u32, Stream> = HashMap::new();
    let mut closing = false;
    loop {
        loop {
            match rx.try_recv() {
                Ok(cmd) => {
                    let out = apply_client_cmd(st, sid, &mut streams, &mut send_request, cx, cmd);
                    if note(st, sid, out) {
                        closing = true;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    closing = true;
                    break;
                }
            }
        }
        let mut gone = false;
        match conn.as_mut().poll(cx) {
            Poll::Ready(Ok(())) => gone = true,
            Poll::Ready(Err(e)) => {
                st.push(sid, "h2-error", e.to_string().into_bytes());
                gone = true;
            }
            Poll::Pending => {}
        }
        let mut done: Vec<u32> = Vec::new();
        for local in streams.keys().copied().collect::<Vec<u32>>() {
            let Some(s) = streams.get_mut(&local) else { continue };
            if let Some(mut fut) = s.response.take() {
                match fut.as_mut().poll(cx) {
                    Poll::Ready(Ok(resp)) => {
                        let head = client_response_headers(&resp);
                        s.recv = Some(resp.into_body());
                        stream_event(st, sid, "h2-response", local, head.as_bytes());
                    }
                    Poll::Ready(Err(e)) => {
                        stream_event(st, sid, "h2-stream-error", local, e.to_string().as_bytes());
                    }
                    Poll::Pending => s.response = Some(fut),
                }
            }
            poll_recv(st, sid, local, s, cx);
            if s.recv.is_none() && s.sent_end && s.response.is_none() {
                done.push(local);
            }
        }
        for local in done {
            streams.remove(&local);
            stream_event(st, sid, "h2-stream-close", local, &[]);
        }
        if gone {
            break;
        }
        if closing && streams.is_empty() {
            let _ = conn.as_mut().poll(cx);
            break;
        }
        if let Ok(cmd) = rx.recv_timeout(Duration::from_millis(2)) {
            let out = apply_client_cmd(st, sid, &mut streams, &mut send_request, cx, cmd);
            if note(st, sid, out) {
                closing = true;
            }
        }
    }
    Ok(())
}

fn apply_client_cmd(
    st: &Arc<NetState>,
    sid: u32,
    streams: &mut HashMap<u32, Stream>,
    send_request: &mut h2::client::SendRequest<Bytes>,
    cx: &mut Context<'_>,
    cmd: H2Cmd,
) -> CmdOut {
    match cmd {
        H2Cmd::Request {
            local,
            headers,
            end_stream,
        } => {
            let (pairs, map) = match parse_headers(&headers) {
                Ok(v) => v,
                Err(e) => return CmdOut::Fail(local, e),
            };
            let method = pseudo(&pairs, ":method").unwrap_or_else(|| "GET".into());
            let scheme = pseudo(&pairs, ":scheme").unwrap_or_else(|| "https".into());
            let authority = pseudo(&pairs, ":authority").unwrap_or_default();
            let path = pseudo(&pairs, ":path").unwrap_or_else(|| "/".into());
            let uri_text = if path.starts_with("http://") || path.starts_with("https://") {
                path.clone()
            } else if authority.is_empty() {
                path.clone()
            } else {
                format!("{}://{}{}", scheme, authority, path)
            };
            let uri: Uri = match uri_text.parse() {
                Ok(u) => u,
                Err(e) => return CmdOut::Fail(local, format!(":path {}: {}", uri_text, e)),
            };
            let method: Method = match method.parse() {
                Ok(m) => m,
                Err(e) => return CmdOut::Fail(local, format!(":method: {}", e)),
            };
            let mut builder = Request::builder()
                .method(method)
                .uri(uri)
                .version(Version::HTTP_2);
            if let Some(h) = builder.headers_mut() {
                *h = map;
            }
            let req = match builder.body(()) {
                Ok(r) => r,
                Err(e) => return CmdOut::Fail(local, e.to_string()),
            };
            // `poll_ready` is what makes the next `send_request` immediate: h2
            // answers it as soon as a stream can be created.
            if let Poll::Pending = send_request.poll_ready(cx) {
                return CmdOut::Fail(local, "no stream capacity yet".into());
            }
            match send_request.send_request(req, end_stream) {
                Ok((response, send)) => {
                    // The wire id, reported before anything else about this
                    // stream can be: `stream.id` has to be the h2 id, and only
                    // the driver knows it.
                    let real = send.stream_id().as_u32();
                    let mut s = Stream::new();
                    s.send = Some(send);
                    s.sent_end = end_stream;
                    s.response = Some(Box::pin(response));
                    streams.insert(local, s);
                    stream_event(
                        st,
                        sid,
                        "h2-stream-open",
                        local,
                        real.to_string().as_bytes(),
                    );
                    CmdOut::Ok
                }
                Err(e) => CmdOut::Fail(local, e.to_string()),
            }
        }
        H2Cmd::Write { local, data } => {
            if let Some(s) = streams.get_mut(&local) {
                s.queued.push(data);
                flush_stream(st, sid, local, s);
            }
            CmdOut::Ok
        }
        H2Cmd::End { local } => {
            if let Some(s) = streams.get_mut(&local) {
                s.end_queued = true;
                flush_stream(st, sid, local, s);
            }
            CmdOut::Ok
        }
        H2Cmd::Reset { local, code } => {
            if let Some(s) = streams.get_mut(&local) {
                if let Some(send) = s.send.as_mut() {
                    send.send_reset(h2::Reason::from(code));
                }
            }
            CmdOut::Ok
        }
        H2Cmd::Trailers { local, headers } => {
            let Some(s) = streams.get_mut(&local) else {
                return CmdOut::Ok;
            };
            let (_, map) = match parse_headers(&headers) {
                Ok(v) => v,
                Err(e) => return CmdOut::Fail(local, e),
            };
            if s.sent_end {
                if let Some(send) = s.send.as_mut() {
                    let _ = send.send_trailers(map);
                }
            } else {
                s.trailers = Some(map);
            }
            CmdOut::Ok
        }
        H2Cmd::Close => CmdOut::Close,
        H2Cmd::Respond { .. } => CmdOut::Ok,
    }
}

// ---- config ---------------------------------------------------------------

/// The TLS config a `createSecureServer` listens with: `h2` always, and
/// `http/1.1` behind it only when `allowHTTP1` says so.
pub fn server_config(
    cert: &str,
    key: &str,
    allow_http1: bool,
) -> Result<Arc<rustls::ServerConfig>, String> {
    if allow_http1 {
        tls::build_server_alpn(cert, key, &[b"h2", b"http/1.1"])
    } else {
        tls::build_server_alpn(cert, key, &[b"h2"])
    }
}

/// The client config for `http2.connect`. Only `h2` is offered, which is what
/// Node's own client offers.
pub fn client_config(ca: &str, reject_unauthorized: bool) -> Result<Arc<rustls::ClientConfig>, String> {
    tls::build_client_alpn(ca, reject_unauthorized, &[b"h2"])
}

/// What a session shows in the wait report, so a job held open by one names it
/// instead of hanging with no explanation.
pub fn label(secure: bool, peer: &str) -> String {
    if secure {
        format!("http2 session to {}", peer)
    } else {
        format!("http2 (h2c) session to {}", peer)
    }
}
