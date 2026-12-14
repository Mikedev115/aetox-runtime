//! The HTTP client the installer reads the registry over: HTTP/1.1 with a
//! keep-alive pool per host (a download pool runs many requests at one host at
//! once, and a fresh TLS handshake per tarball is most of a cold install),
//! rustls with Mozilla's roots, gzip content-encoding, redirects, and the
//! HTTP(S)_PROXY / NO_PROXY variables.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub proto: String,
}

impl Response {
    pub fn header(&self, name: &str) -> String {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    }
}

enum Stream {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Read for Stream {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Stream::Plain(s) => s.read(b),
            Stream::Tls(s) => match s.read(b) {
                // A server that closes without close_notify is the ordinary
                // end of a Connection: close body.
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(0),
                r => r,
            },
        }
    }
}

impl Write for Stream {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        match self {
            Stream::Plain(s) => s.write(b),
            Stream::Tls(s) => s.write(b),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Stream::Plain(s) => s.flush(),
            Stream::Tls(s) => s.flush(),
        }
    }
}

type Conn = BufReader<Stream>;

pub struct Client {
    pool: Mutex<HashMap<String, Vec<Conn>>>,
    timeout: Duration,
}

/// One client per process: the pool is the point.
pub fn client() -> Arc<Client> {
    static C: OnceLock<Arc<Client>> = OnceLock::new();
    C.get_or_init(|| {
        Arc::new(Client {
            pool: Mutex::new(HashMap::new()),
            timeout: Duration::from_secs(120),
        })
    })
    .clone()
}

struct Url {
    https: bool,
    host: String,
    port: u16,
    path: String,
}

fn parse_url(u: &str) -> Result<Url, String> {
    let (https, rest) = if let Some(r) = u.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = u.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(format!("unsupported protocol scheme in {:?}", u));
    };
    let (auth, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let auth = auth.rsplit('@').next().unwrap_or(auth);
    let (host, port) = if auth.starts_with('[') {
        let end = auth.find(']').ok_or("bad host")?;
        let h = &auth[1..end];
        let p = auth[end + 1..].strip_prefix(':').and_then(|p| p.parse().ok());
        (h.to_string(), p)
    } else {
        match auth.rsplit_once(':') {
            Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => {
                (h.to_string(), p.parse().ok())
            }
            _ => (auth.to_string(), None),
        }
    };
    let port = port.unwrap_or(if https { 443 } else { 80 });
    Ok(Url {
        https,
        host,
        port,
        path: path.to_string(),
    })
}

fn proxy_for(u: &Url) -> Option<(String, u16)> {
    let get = |k: &str| {
        std::env::var(k)
            .ok()
            .or_else(|| std::env::var(k.to_lowercase()).ok())
            .filter(|s| !s.is_empty())
    };
    let raw = if u.https { get("HTTPS_PROXY") } else { get("HTTP_PROXY") }?;
    if let Some(np) = get("NO_PROXY") {
        for pat in np.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if pat == "*" {
                return None;
            }
            let pat = pat.trim_start_matches('.');
            let pat = pat.split(':').next().unwrap_or(pat);
            if u.host == pat || u.host.ends_with(&format!(".{}", pat)) {
                return None;
            }
        }
    }
    if matches!(u.host.as_str(), "localhost" | "127.0.0.1" | "::1") {
        return None;
    }
    let p = if raw.contains("://") { raw } else { format!("http://{}", raw) };
    let pu = parse_url(&p).ok()?;
    Some((pu.host, pu.port))
}

impl Client {
    fn connect(&self, u: &Url) -> Result<Conn, String> {
        let proxy = proxy_for(u);
        let (ch, cp) = proxy.clone().unwrap_or((u.host.clone(), u.port));
        let addrs: Vec<std::net::SocketAddr> = std::net::ToSocketAddrs::to_socket_addrs(&(ch.as_str(), cp))
            .map_err(|e| format!("dial tcp: lookup {}: {}", ch, e))?
            .collect();
        let mut last = String::from("no address");
        let mut sock = None;
        for a in addrs {
            match TcpStream::connect_timeout(&a, Duration::from_secs(30)) {
                Ok(s) => {
                    sock = Some(s);
                    break;
                }
                Err(e) => last = format!("dial tcp {}: {}", a, e),
            }
        }
        let mut sock = sock.ok_or(last)?;
        let _ = sock.set_nodelay(true);
        let _ = sock.set_read_timeout(Some(self.timeout));
        let _ = sock.set_write_timeout(Some(self.timeout));
        if proxy.is_some() && u.https {
            let req = format!(
                "CONNECT {h}:{p} HTTP/1.1\r\nHost: {h}:{p}\r\n\r\n",
                h = u.host,
                p = u.port
            );
            sock.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
            let mut br = BufReader::new(&sock);
            let mut line = String::new();
            br.read_line(&mut line).map_err(|e| e.to_string())?;
            if !line.split_whitespace().nth(1).is_some_and(|c| c == "200") {
                return Err(format!("proxyconnect: {}", line.trim()));
            }
            loop {
                line.clear();
                br.read_line(&mut line).map_err(|e| e.to_string())?;
                if line.trim().is_empty() {
                    break;
                }
            }
        }
        let stream = if u.https {
            let name = rustls::pki_types::ServerName::try_from(u.host.clone())
                .map_err(|_| format!("tls: {:?} is not a server name", u.host))?;
            let conn = rustls::ClientConnection::new(crate::tls::default_client(), name)
                .map_err(|e| format!("tls: {}", e))?;
            let mut s = rustls::StreamOwned::new(conn, sock);
            while s.conn.is_handshaking() {
                s.conn
                    .complete_io(&mut s.sock)
                    .map_err(|e| format!("tls handshake: {}", e))?;
            }
            Stream::Tls(Box::new(s))
        } else {
            Stream::Plain(sock)
        };
        Ok(BufReader::with_capacity(64 * 1024, stream))
    }

    fn key(u: &Url) -> String {
        format!("{}://{}:{}", if u.https { "https" } else { "http" }, u.host, u.port)
    }

    /// GET with these headers, following up to 10 redirects. The body is read
    /// whole, up to `limit` bytes (a larger body is an error).
    pub fn get(&self, url: &str, headers: &[(&str, &str)], limit: usize) -> Result<Response, String> {
        let mut url = url.to_string();
        for _ in 0..10 {
            let r = self.once(&url, headers, limit)?;
            if matches!(r.status, 301 | 302 | 303 | 307 | 308) {
                let loc = r.header("Location");
                if !loc.is_empty() {
                    url = resolve_ref(&url, &loc);
                    continue;
                }
            }
            return Ok(r);
        }
        Err(format!("GET {}: stopped after 10 redirects", url))
    }

    fn once(&self, url: &str, headers: &[(&str, &str)], limit: usize) -> Result<Response, String> {
        let u = parse_url(url)?;
        let key = Client::key(&u);
        // A pooled connection the server already closed fails on first use;
        // that attempt is retried once on a fresh one.
        for attempt in 0..2 {
            let pooled = if attempt == 0 {
                self.pool.lock().unwrap().get_mut(&key).and_then(|v| v.pop())
            } else {
                None
            };
            let reused = pooled.is_some();
            let mut conn = match pooled {
                Some(c) => c,
                None => self.connect(&u)?,
            };
            match self.exchange(&mut conn, &u, headers, limit) {
                Ok((resp, keep)) => {
                    if keep {
                        let mut p = self.pool.lock().unwrap();
                        let v = p.entry(key.clone()).or_default();
                        if v.len() < 64 {
                            v.push(conn);
                        }
                    }
                    return Ok(resp);
                }
                Err((e, sent_nothing)) => {
                    if reused && sent_nothing {
                        continue;
                    }
                    return Err(e);
                }
            }
        }
        Err(format!("GET {}: connection closed", url))
    }

    /// One request/response. Err's bool says whether nothing of a response
    /// arrived (the connection was stale).
    fn exchange(
        &self,
        conn: &mut Conn,
        u: &Url,
        headers: &[(&str, &str)],
        limit: usize,
    ) -> Result<(Response, bool), (String, bool)> {
        let target = if proxy_for(u).is_some() && !u.https {
            format!("http://{}:{}{}", u.host, u.port, u.path)
        } else {
            u.path.clone()
        };
        let host = if (u.https && u.port == 443) || (!u.https && u.port == 80) {
            u.host.clone()
        } else {
            format!("{}:{}", u.host, u.port)
        };
        let mut req = format!("GET {} HTTP/1.1\r\nHost: {}\r\n", target, host);
        let mut has_ae = false;
        for (k, v) in headers {
            if k.eq_ignore_ascii_case("accept-encoding") {
                has_ae = true;
            }
            req.push_str(&format!("{}: {}\r\n", k, v));
        }
        if !has_ae {
            req.push_str("Accept-Encoding: gzip\r\n");
        }
        req.push_str("\r\n");
        let w = conn.get_mut();
        if let Err(e) = w.write_all(req.as_bytes()).and_then(|_| w.flush()) {
            return Err((e.to_string(), true));
        }
        let mut line = String::new();
        match conn.read_line(&mut line) {
            Ok(0) => return Err(("EOF".into(), true)),
            Ok(_) => {}
            Err(e) => return Err((e.to_string(), true)),
        }
        let bad = |e: String| (e, false);
        let mut parts = line.trim_end().splitn(3, ' ');
        let proto = parts.next().unwrap_or("").to_string();
        let status: u16 = parts
            .next()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| bad(format!("malformed HTTP response {:?}", line.trim())))?;
        let mut hdrs = Vec::new();
        loop {
            let mut l = String::new();
            conn.read_line(&mut l).map_err(|e| bad(e.to_string()))?;
            let l = l.trim_end_matches(['\r', '\n']);
            if l.is_empty() {
                break;
            }
            if let Some((k, v)) = l.split_once(':') {
                hdrs.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        let h = |n: &str| {
            hdrs.iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(n))
                .map(|(_, v)| v.to_ascii_lowercase())
        };
        let mut keep = proto == "HTTP/1.1" && h("connection").as_deref() != Some("close");
        let mut body = Vec::new();
        let over = |n: usize| n > limit;
        if status == 204 || status == 304 || (100..200).contains(&status) {
        } else if h("transfer-encoding").is_some_and(|t| t.contains("chunked")) {
            loop {
                let mut sz = String::new();
                conn.read_line(&mut sz).map_err(|e| bad(e.to_string()))?;
                let n = usize::from_str_radix(sz.trim().split(';').next().unwrap_or("").trim(), 16)
                    .map_err(|_| bad("malformed chunked encoding".into()))?;
                if n == 0 {
                    loop {
                        let mut t = String::new();
                        conn.read_line(&mut t).map_err(|e| bad(e.to_string()))?;
                        if t.trim().is_empty() {
                            break;
                        }
                    }
                    break;
                }
                if over(body.len() + n) {
                    return Err(bad("body too large".into()));
                }
                let start = body.len();
                body.resize(start + n, 0);
                conn.read_exact(&mut body[start..]).map_err(|e| bad(e.to_string()))?;
                let mut crlf = [0u8; 2];
                conn.read_exact(&mut crlf).map_err(|e| bad(e.to_string()))?;
            }
        } else if let Some(n) = h("content-length").and_then(|v| v.parse::<usize>().ok()) {
            if over(n) {
                return Err(bad("body too large".into()));
            }
            body.resize(n, 0);
            conn.read_exact(&mut body).map_err(|e| bad(e.to_string()))?;
        } else {
            keep = false;
            let mut chunk = [0u8; 64 * 1024];
            loop {
                let n = conn.read(&mut chunk).map_err(|e| bad(e.to_string()))?;
                if n == 0 {
                    break;
                }
                body.extend_from_slice(&chunk[..n]);
                if over(body.len()) {
                    return Err(bad("body too large".into()));
                }
            }
        }
        if h("content-encoding").is_some_and(|e| e == "gzip") {
            body = super::tar::gunzip(&body).map_err(bad)?;
            if over(body.len()) {
                return Err(bad("body too large".into()));
            }
            // As Go does: the encoding was the transport's, so it is gone.
            hdrs.retain(|(k, _)| !k.eq_ignore_ascii_case("content-encoding") && !k.eq_ignore_ascii_case("content-length"));
        }
        Ok((
            Response {
                status,
                headers: hdrs,
                body,
                proto: proto_name(&proto),
            },
            keep,
        ))
    }
}

/// Go's resp.Proto spelling: "HTTP/1.1".
fn proto_name(p: &str) -> String {
    p.to_string()
}

fn resolve_ref(base: &str, loc: &str) -> String {
    if loc.starts_with("http://") || loc.starts_with("https://") {
        return loc.to_string();
    }
    let Ok(b) = parse_url(base) else { return loc.to_string() };
    let scheme = if b.https { "https" } else { "http" };
    let origin = format!("{}://{}:{}", scheme, b.host, b.port);
    if let Some(r) = loc.strip_prefix("//") {
        return format!("{}://{}", scheme, r);
    }
    if loc.starts_with('/') {
        return format!("{}{}", origin, loc);
    }
    let dir = b.path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    format!("{}{}/{}", origin, dir, loc)
}

/// url.QueryEscape.
pub fn query_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}
