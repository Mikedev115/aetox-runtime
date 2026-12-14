//! `aetox-rt dev <dir>`: build once, serve the out dir, rebuild when the
//! tree changes and tell open pages to reload over server-sent events.

use super::flag::FlagSet;
use super::{bundle, failf, join, json_line, println_line, runtime_tag, PROTOCOL_V};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Default)]
pub struct Options {
    pub root: String,
    pub out: String,
    pub rtd: String,
    pub store: String,
    pub addr: String,
    pub poll: Duration,
}

#[derive(Default)]
struct Status {
    stamp: Option<SystemTime>,
    build_ms: i64,
    err: String,
}

pub struct Server {
    opt: Options,
    addr: std::net::SocketAddr,
    cache: Arc<bundle::SvelteCache>,
    st: Mutex<Status>,
    subs: Mutex<Vec<(u64, mpsc::SyncSender<()>)>>,
    next_sub: std::sync::atomic::AtomicU64,
}

const RELOAD_CLIENT: &str =
    "<script>new EventSource('/__aetox/reload').onmessage = function () { location.reload() }</script>";

pub fn inject_reload(html: &[u8]) -> Vec<u8> {
    let s = String::from_utf8_lossy(html);
    match s.rfind("</body>") {
        Some(i) => format!("{}{}{}", &s[..i], RELOAD_CLIENT, &s[i..]).into_bytes(),
        None => format!("{s}{RELOAD_CLIENT}").into_bytes(),
    }
}

/// The newest mtime under `root`, skipping dependency, output and dot dirs.
pub fn tree_stamp(root: &str) -> Option<SystemTime> {
    fn walk(d: &str, root: &str, newest: &mut Option<SystemTime>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let p = join(&[d, &name]);
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if matches!(name.as_str(), "node_modules" | "dist" | ".git" | ".svelte-check") || (name.starts_with('.') && p != root) {
                    continue;
                }
                walk(&p, root, newest);
                continue;
            }
            if let Ok(m) = e.metadata().and_then(|m| m.modified()) {
                if newest.is_none_or(|n| m > n) {
                    *newest = Some(m);
                }
            }
        }
    }
    let mut newest = None;
    walk(root, root, &mut newest);
    newest
}

fn mime_type(ext: &str) -> &'static str {
    match ext.to_lowercase().as_str() {
        ".avif" => "image/avif",
        ".css" => "text/css; charset=utf-8",
        ".gif" => "image/gif",
        ".htm" | ".html" => "text/html; charset=utf-8",
        ".jpeg" | ".jpg" => "image/jpeg",
        ".js" | ".mjs" => "text/javascript; charset=utf-8",
        ".json" => "application/json",
        ".pdf" => "application/pdf",
        ".png" => "image/png",
        ".svg" => "image/svg+xml",
        ".wasm" => "application/wasm",
        ".webp" => "image/webp",
        ".xml" => "text/xml; charset=utf-8",
        ".woff" => "font/woff",
        ".woff2" => "font/woff2",
        ".ttf" => "font/ttf",
        ".otf" => "font/otf",
        ".ico" => "image/vnd.microsoft.icon",
        ".txt" => "text/plain; charset=utf-8",
        ".map" => "application/json",
        _ => "",
    }
}

impl Server {
    pub fn start(mut opt: Options) -> Result<Arc<Server>, String> {
        opt.root = super::abs_string(&opt.root);
        if opt.out.is_empty() {
            opt.out = join(&[&opt.root, ".aetox-rt", "dev"]);
        } else if !bundle::is_abs(&opt.out) {
            opt.out = join(&[&opt.root, &opt.out]);
        }
        if opt.addr.is_empty() {
            opt.addr = "127.0.0.1:0".into();
        }
        if opt.poll.is_zero() {
            opt.poll = Duration::from_millis(700);
        }
        let ln = TcpListener::bind(&opt.addr).map_err(|e| format!("listen tcp {}: {e}", opt.addr))?;
        let addr = ln.local_addr().map_err(|e| e.to_string())?;
        let s = Arc::new(Server {
            cache: Arc::new(bundle::SvelteCache::new(&opt.root, &opt.store, &opt.rtd)),
            opt,
            addr,
            st: Mutex::new(Status::default()),
            subs: Mutex::new(Vec::new()),
            next_sub: std::sync::atomic::AtomicU64::new(0),
        });
        s.build()?;
        let srv = s.clone();
        std::thread::spawn(move || {
            for c in ln.incoming().flatten() {
                let srv = srv.clone();
                std::thread::spawn(move || srv.serve(c));
            }
        });
        let w = s.clone();
        std::thread::spawn(move || w.watch());
        Ok(s)
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn build(&self) -> Result<(), String> {
        let t0 = Instant::now();
        let res = bundle::build(&bundle::Options {
            root: self.opt.root.clone(),
            out_dir: self.opt.out.clone(),
            rtd: self.opt.rtd.clone(),
            store: self.opt.store.clone(),
            cache: Some(self.cache.clone()),
            ..Default::default()
        });
        {
            let mut st = self.st.lock().unwrap();
            st.build_ms = t0.elapsed().as_millis() as i64;
            match &res {
                Err(e) => st.err = e.clone(),
                Ok(_) => {
                    st.err.clear();
                    st.stamp = Some(SystemTime::now());
                }
            }
        }
        if let Err(e) = &res {
            eprintln!("dev: build failed: {e}");
        }
        res.map(|_| ())
    }

    fn watch(&self) {
        let mut last = tree_stamp(&self.opt.root);
        loop {
            std::thread::sleep(self.opt.poll);
            let now = tree_stamp(&self.opt.root);
            if now == last {
                continue;
            }
            last = now;
            let _ = self.build();
            self.page_changed();
        }
    }

    fn page_changed(&self) {
        let subs = self.subs.lock().unwrap();
        for (_, ch) in subs.iter() {
            let _ = ch.try_send(());
        }
    }

    fn serve(&self, mut c: TcpStream) {
        let Ok(rc) = c.try_clone() else { return };
        let mut br = BufReader::new(rc);
        let mut line = String::new();
        if br.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let target = line.split_whitespace().nth(1).unwrap_or("/").to_string();
        let mut len = 0usize;
        loop {
            let mut h = String::new();
            if br.read_line(&mut h).unwrap_or(0) == 0 {
                break;
            }
            let t = h.trim_end();
            if t.is_empty() {
                break;
            }
            if let Some((k, v)) = t.split_once(':') {
                if k.trim().eq_ignore_ascii_case("content-length") {
                    len = v.trim().parse().unwrap_or(0);
                }
            }
        }
        if len > 0 {
            let mut sink = vec![0u8; len.min(1 << 20)];
            let _ = br.read_exact(&mut sink);
        }
        let path = target.split('?').next().unwrap_or("/").to_string();
        if path == "/__aetox/reload" {
            self.reload(c);
            return;
        }
        let respond = |c: &mut TcpStream, status: &str, ctype: &str, body: &[u8]| {
            let mut head = format!("HTTP/1.1 {status}\r\n");
            if !ctype.is_empty() {
                head.push_str(&format!("Content-Type: {ctype}\r\n"));
            }
            if status.starts_with("404") {
                head.push_str("X-Content-Type-Options: nosniff\r\n");
            }
            head.push_str(&format!("Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()));
            let _ = c.write_all(head.as_bytes());
            let _ = c.write_all(body);
        };
        if path == "/__aetox/status" {
            let (stamp, ms, err) = {
                let st = self.st.lock().unwrap();
                (st.stamp, st.build_ms, st.err.clone())
            };
            let built = stamp.map(super::gotime::rfc3339_local).unwrap_or_else(|| "0001-01-01T00:00:00Z".into());
            respond(&mut c, "200 OK", "text/plain; charset=utf-8", format!("built={built} ms={ms} error={err}\n").as_bytes());
            return;
        }
        let not_found = |c: &mut TcpStream| respond(c, "404 Not Found", "text/plain; charset=utf-8", b"404 page not found\n");
        let decoded = super::browser::pct_decode(&path);
        let mut p = join(&[&self.opt.out, &bundle::from_slash(decoded.strip_prefix('/').unwrap_or(&decoded))]);
        if path == "/" {
            p = join(&[&self.opt.out, "index.html"]);
        }
        if !super::clean(&p).starts_with(&super::clean(&self.opt.out)) {
            not_found(&mut c);
            return;
        }
        let Ok(b) = std::fs::read(&p) else {
            not_found(&mut c);
            return;
        };
        if p.ends_with(".html") {
            respond(&mut c, "200 OK", "text/html; charset=utf-8", &inject_reload(&b));
            return;
        }
        let ct = mime_type(&super::ext(&p));
        let ct = if ct.is_empty() { sniff(&b) } else { ct };
        respond(&mut c, "200 OK", ct, &b);
    }

    fn reload(&self, mut c: TcpStream) {
        let (tx, rx) = mpsc::sync_channel::<()>(1);
        let id = self.next_sub.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.subs.lock().unwrap().push((id, tx));
        let head = "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
        let chunk = |c: &mut TcpStream, s: &str| -> bool {
            c.write_all(format!("{:x}\r\n{}\r\n", s.len(), s).as_bytes()).and_then(|_| c.flush()).is_ok()
        };
        if c.write_all(head.as_bytes()).is_err() || !chunk(&mut c, "retry: 500\n\n") {
            return;
        }
        let _ = c.set_read_timeout(Some(Duration::from_millis(500)));
        let mut probe = c.try_clone().ok();
        loop {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(()) => {
                    if !chunk(&mut c, "data: reload\n\n") {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    // A closed peer reads as end of stream.
                    if let Some(p) = probe.as_mut() {
                        let mut one = [0u8; 1];
                        match p.read(&mut one) {
                            Ok(0) => break,
                            Err(e) if e.kind() != std::io::ErrorKind::WouldBlock && e.kind() != std::io::ErrorKind::TimedOut => break,
                            _ => {}
                        }
                    }
                }
                Err(_) => break,
            }
        }
        drop(rx);
        self.subs.lock().unwrap().retain(|(i, _)| *i != id);
    }
}

/// Go's `http.DetectContentType`, as far as a dev server meets it.
fn sniff(b: &[u8]) -> &'static str {
    let s = String::from_utf8_lossy(&b[..b.len().min(512)]).trim_start().to_lowercase();
    if s.starts_with("<!doctype html") || s.starts_with("<html") {
        "text/html; charset=utf-8"
    } else if b.iter().take(512).any(|&c| c < 0x09 || (c > 0x0d && c < 0x20 && c != 0x1b)) {
        "application/octet-stream"
    } else {
        "text/plain; charset=utf-8"
    }
}

pub fn cmd_dev(args: &[String]) -> i32 {
    let mut fs = FlagSet::new();
    fs.string("addr", "127.0.0.1:0");
    fs.string("out", "");
    fs.string("store", "");
    if let Err(e) = fs.parse(args) {
        failf(format!("dev: {e}"));
        return 2;
    }
    if fs.args().len() != 1 {
        failf("dev: want exactly one <dir>");
        return 2;
    }
    let rtd = super::rtd::discover().map(|p| super::path_string(&p)).unwrap_or_default();
    let root = fs.args()[0].clone();
    let s = match Server::start(Options {
        root: root.clone(),
        out: fs.get_str("out"),
        rtd,
        store: fs.get_str("store"),
        addr: fs.get_str("addr"),
        poll: Duration::ZERO,
    }) {
        Ok(s) => s,
        Err(e) => {
            failf(format!("dev: {e}"));
            return 1;
        }
    };
    #[derive(serde::Serialize)]
    struct Line<'a> {
        v: i64,
        ev: &'a str,
        url: String,
        root: &'a str,
        runtime: String,
    }
    println_line(&json_line(&Line { v: PROTOCOL_V, ev: "dev", url: s.url(), root: &root, runtime: runtime_tag() }));
    let _ = std::io::stdout().flush();
    loop {
        std::thread::park();
    }
}
