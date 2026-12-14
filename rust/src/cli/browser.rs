//! Test files in a real headless browser: Edge, Chrome or Chromium driven
//! over the DevTools protocol (a minimal websocket client), one page per
//! worker served from a loopback HTTP server that hands out the bundle, the
//! vitest shim from the host, and small `node:` stand-ins.

use super::bundle::{self, SvelteCache};
use super::{base, dir, go_escape, go_quote, join, to_slash};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

// ---------------------------------------------------------------- websocket

pub struct Conn {
    w: Mutex<TcpStream>,
    r: Mutex<BufReader<TcpStream>>,
    closed: AtomicBool,
}

fn rand_bytes(n: usize) -> Vec<u8> {
    let mut b = vec![0u8; n];
    let _ = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut b);
    b
}

impl Conn {
    pub fn dial(raw: &str) -> Result<Conn, String> {
        let rest = raw.strip_prefix("ws://").ok_or_else(|| format!("browser: {} is not a ws:// URL", go_quote(raw)))?;
        let (host, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        let addr = if host.contains(':') { host.to_string() } else { format!("{host}:80") };
        let sock = addr
            .parse::<std::net::SocketAddr>()
            .ok()
            .or_else(|| std::net::ToSocketAddrs::to_socket_addrs(&addr).ok().and_then(|mut a| a.next()))
            .ok_or_else(|| format!("browser: dial {addr}: no address"))?;
        let mut nc = TcpStream::connect_timeout(&sock, Duration::from_secs(10)).map_err(|e| format!("browser: dial {addr}: {e}"))?;
        let _ = nc.set_nodelay(true);
        use base64::Engine;
        let key = base64::engine::general_purpose::STANDARD.encode(rand_bytes(16));
        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        nc.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
        let mut br = BufReader::new(nc.try_clone().map_err(|e| e.to_string())?);
        let mut status = String::new();
        br.read_line(&mut status).map_err(|e| format!("browser: upgrade: {e}"))?;
        let code = status.split_whitespace().nth(1).unwrap_or("");
        let mut upgrade = String::new();
        loop {
            let mut line = String::new();
            if br.read_line(&mut line).map_err(|e| format!("browser: upgrade: {e}"))? == 0 {
                break;
            }
            let l = line.trim_end();
            if l.is_empty() {
                break;
            }
            if let Some((k, v)) = l.split_once(':') {
                if k.trim().eq_ignore_ascii_case("upgrade") {
                    upgrade = v.trim().to_string();
                }
            }
        }
        if code != "101" {
            return Err(format!("browser: upgrade answered {}", status.trim_end().split_once(' ').map(|x| x.1).unwrap_or("")));
        }
        if !upgrade.eq_ignore_ascii_case("websocket") {
            return Err("browser: the server did not switch protocols".into());
        }
        Ok(Conn { w: Mutex::new(nc), r: Mutex::new(br), closed: AtomicBool::new(false) })
    }

    fn frame(op: u8, p: &[u8]) -> Vec<u8> {
        let mut head = vec![0x80 | op];
        let n = p.len();
        if n < 126 {
            head.push(n as u8 | 0x80);
        } else if n <= 0xffff {
            head.extend_from_slice(&[126 | 0x80, (n >> 8) as u8, n as u8]);
        } else {
            head.push(127 | 0x80);
            head.extend_from_slice(&(n as u64).to_be_bytes());
        }
        let mask = rand_bytes(4);
        head.extend_from_slice(&mask);
        head.extend(p.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        head
    }

    pub fn write_text(&self, p: &[u8]) -> Result<(), String> {
        self.w.lock().unwrap().write_all(&Conn::frame(0x1, p)).map_err(|e| e.to_string())
    }

    pub fn read_text(&self) -> Result<Vec<u8>, String> {
        let mut msg = Vec::new();
        let mut r = self.r.lock().unwrap();
        loop {
            let mut h = [0u8; 2];
            r.read_exact(&mut h).map_err(|e| e.to_string())?;
            let fin = h[0] & 0x80 != 0;
            let op = h[0] & 0x0f;
            let masked = h[1] & 0x80 != 0;
            let mut n = (h[1] & 0x7f) as u64;
            if n == 126 {
                let mut b = [0u8; 2];
                r.read_exact(&mut b).map_err(|e| e.to_string())?;
                n = u16::from_be_bytes(b) as u64;
            } else if n == 127 {
                let mut b = [0u8; 8];
                r.read_exact(&mut b).map_err(|e| e.to_string())?;
                n = u64::from_be_bytes(b);
            }
            let mut mask = [0u8; 4];
            if masked {
                r.read_exact(&mut mask).map_err(|e| e.to_string())?;
            }
            if n > 64 << 20 {
                return Err(format!("browser: frame of {n} bytes is out of range"));
            }
            let mut payload = vec![0u8; n as usize];
            r.read_exact(&mut payload).map_err(|e| e.to_string())?;
            if masked {
                for (i, b) in payload.iter_mut().enumerate() {
                    *b ^= mask[i % 4];
                }
            }
            match op {
                0x0 | 0x1 => msg.extend_from_slice(&payload),
                0x8 => {
                    self.close();
                    return Err("EOF".into());
                }
                0x9 => {
                    self.w.lock().unwrap().write_all(&Conn::frame(0xa, &payload)).map_err(|e| e.to_string())?;
                    continue;
                }
                0xa => continue,
                op => return Err(format!("browser: unexpected websocket opcode {op:#x}")),
            }
            if fin {
                return Ok(msg);
            }
        }
    }

    pub fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Ok(mut w) = self.w.lock() {
            let _ = w.write_all(&Conn::frame(0x8, &[]));
            let _ = w.shutdown(std::net::Shutdown::Both);
        }
    }
}

// ---------------------------------------------------------------- CDP

type Reply = Result<Value, String>;

pub struct Browser {
    child: Mutex<Option<Child>>,
    path: String,
    conn: Arc<Conn>,
    dir: String,
    pending: Arc<Mutex<HashMap<i64, mpsc::Sender<Reply>>>>,
    closed: Arc<AtomicBool>,
    next: AtomicI64,
}

/// `AETOX_BROWSER`, else the first Edge, Chrome or Chromium found.
pub fn find() -> Result<String, String> {
    if let Ok(p) = std::env::var("AETOX_BROWSER") {
        if !p.is_empty() {
            if let Err(e) = std::fs::metadata(&p) {
                return Err(format!("browser: AETOX_BROWSER={}: {}", p, super::io_err_op("stat", Path::new(&p), &e)));
            }
            return Ok(p);
        }
    }
    let mut cands: Vec<String> = Vec::new();
    if cfg!(windows) {
        for k in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
            let Ok(root) = std::env::var(k) else { continue };
            if root.is_empty() {
                continue;
            }
            cands.push(join(&[&root, "Microsoft", "Edge", "Application", "msedge.exe"]));
            cands.push(join(&[&root, "Google", "Chrome", "Application", "chrome.exe"]));
        }
    }
    if cfg!(target_os = "macos") {
        cands.push("/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge".into());
        cands.push("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome".into());
        cands.push("/Applications/Chromium.app/Contents/MacOS/Chromium".into());
    }
    for n in ["msedge", "chrome", "chromium", "chromium-browser", "google-chrome"] {
        if let Some(p) = super::replay::look_path(n) {
            cands.push(super::path_string(&p));
        }
    }
    for c in cands {
        if bundle::is_file(&c) {
            return Ok(c);
        }
    }
    Err("browser: no Edge, Chrome or Chromium found; set AETOX_BROWSER to the binary".into())
}

pub fn start() -> Result<Arc<Browser>, String> {
    launch(&find()?)
}

pub fn launch(bin: &str) -> Result<Arc<Browser>, String> {
    let tmp = super::mkdir_temp(None, "aetox-rt-browser-*")?;
    let d = super::path_string(&tmp);
    let mut args: Vec<String> = [
        "--headless=new",
        "--disable-gpu",
        "--in-process-gpu",
        "--enable-features=NetworkServiceInProcess2",
        "--disable-breakpad",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-extensions",
        "--disable-component-extensions-with-background-pages",
        "--disable-component-update",
        "--disable-default-apps",
        "--disable-background-networking",
        "--disable-sync",
        "--disable-domain-reliability",
        "--disable-client-side-phishing-detection",
        "--disable-hang-monitor",
        "--disable-ipc-flooding-protection",
        "--disable-popup-blocking",
        "--disable-prompt-on-repost",
        "--disable-dev-shm-usage",
        "--disable-renderer-backgrounding",
        "--disable-background-timer-throttling",
        "--disable-backgrounding-occluded-windows",
        "--metrics-recording-only",
        "--mute-audio",
        "--password-store=basic",
        "--use-mock-keychain",
        "--disable-features=BackForwardCache,AudioServiceOutOfProcess,MediaRouter,OptimizationHints,Translate,CalculateNativeWinOcclusion",
        "--js-flags=--max-old-space-size=96 --max-semi-space-size=2",
        "--remote-debugging-port=0",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    args.push(format!("--user-data-dir={}", join(&[&d, "profile"])));
    if let Ok(extra) = std::env::var("AETOX_BROWSER_ARGS") {
        args.extend(extra.split_whitespace().map(String::from));
    }
    args.push("about:blank".into());
    let mut child = match Command::new(bin).args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&d);
            return Err(format!("browser: start {bin}: {e}"));
        }
    };
    let stderr = child.stderr.take();
    let (tx, rx) = mpsc::channel::<String>();
    if let Some(se) = stderr {
        std::thread::spawn(move || {
            let mut sent = false;
            for line in BufReader::new(se).lines() {
                let Ok(line) = line else { break };
                if !sent {
                    if let Some(i) = line.find("ws://") {
                        let _ = tx.send(line[i..].trim().to_string());
                        sent = true;
                    }
                }
            }
        });
    }
    let kill = |mut c: Child| {
        let _ = c.kill();
        let _ = c.wait();
        let _ = std::fs::remove_dir_all(&d);
    };
    let Ok(ws) = rx.recv_timeout(Duration::from_secs(20)) else {
        kill(child);
        return Err("browser: the DevTools endpoint never announced itself".into());
    };
    let conn = match Conn::dial(&ws) {
        Ok(c) => Arc::new(c),
        Err(e) => {
            kill(child);
            return Err(e);
        }
    };
    let b = Arc::new(Browser {
        child: Mutex::new(Some(child)),
        path: bin.to_string(),
        conn: conn.clone(),
        dir: d.clone(),
        pending: Arc::new(Mutex::new(HashMap::new())),
        closed: Arc::new(AtomicBool::new(false)),
        next: AtomicI64::new(0),
    });
    let (pending, closed) = (b.pending.clone(), b.closed.clone());
    std::thread::spawn(move || loop {
        let msg = match conn.read_text() {
            Ok(m) => m,
            Err(_) => {
                closed.store(true, Ordering::SeqCst);
                pending.lock().unwrap().clear();
                return;
            }
        };
        let Ok(v) = serde_json::from_slice::<Value>(&msg) else { continue };
        let id = v.get("id").and_then(Value::as_i64).unwrap_or(0);
        if id == 0 {
            if std::env::var("AETOX_CDP_EVENTS").map(|x| !x.is_empty()).unwrap_or(false) && !msg.is_empty() {
                let m = &msg[..msg.len().min(400)];
                eprintln!("cdp-event {}", String::from_utf8_lossy(m));
            }
            continue;
        }
        let ch = pending.lock().unwrap().remove(&id);
        if let Some(ch) = ch {
            let r = match v.get("error") {
                Some(e) if !e.is_null() => Err(e.get("message").and_then(Value::as_str).unwrap_or("").to_string()),
                _ => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
            };
            let _ = ch.send(r);
        }
    });
    Ok(b)
}

impl Browser {
    pub fn path(&self) -> String {
        self.path.clone()
    }

    pub fn call(&self, session: &str, method: &str, params: Option<Value>) -> Result<Value, String> {
        if self.closed.load(Ordering::SeqCst) {
            return Err("browser: the connection is closed".into());
        }
        let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let (tx, rx) = mpsc::channel();
        self.pending.lock().unwrap().insert(id, tx);
        let mut body = json!({"id": id, "method": method});
        if let Some(p) = params {
            body["params"] = p;
        }
        if !session.is_empty() {
            body["sessionId"] = json!(session);
        }
        let raw = serde_json::to_vec(&body).map_err(|e| e.to_string())?;
        self.conn.write_text(&raw).map_err(|e| format!("browser: {method}: {e}"))?;
        match rx.recv_timeout(Duration::from_secs(60)) {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(m)) => Err(format!("browser: {method}: {m}")),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.pending.lock().unwrap().remove(&id);
                Err(format!("browser: {method}: no reply in 60s"))
            }
            Err(_) => Err(format!("browser: {method}: the connection ended")),
        }
    }

    fn new_page_in_context(&self) -> Result<(String, String, String), String> {
        let ctx = self.call("", "Target.createBrowserContext", None);
        let id = ctx.ok().and_then(|v| v.get("browserContextId").and_then(Value::as_str).map(String::from)).unwrap_or_default();
        if id.is_empty() {
            let (s, t) = self.new_target_in_context("")?;
            return Ok((s, String::new(), t));
        }
        let (s, t) = self.new_target_in_context(&id)?;
        Ok((s, id, t))
    }

    fn new_target_in_context(&self, ctx: &str) -> Result<(String, String), String> {
        let mut params = json!({"url": "about:blank"});
        if !ctx.is_empty() {
            params["browserContextId"] = json!(ctx);
        }
        let created = self.call("", "Target.createTarget", Some(params))?;
        let target = created.get("targetId").and_then(Value::as_str).unwrap_or("").to_string();
        let attached = self.call("", "Target.attachToTarget", Some(json!({"targetId": target, "flatten": true})))?;
        let sess = attached.get("sessionId").and_then(Value::as_str).unwrap_or("").to_string();
        if sess.is_empty() {
            return Err("browser: the tab was created but not attached".into());
        }
        self.call(&sess, "Page.enable", None)?;
        if std::env::var("AETOX_CDP_EVENTS").map(|x| !x.is_empty()).unwrap_or(false) {
            for d in ["Runtime.enable", "Log.enable", "Network.enable"] {
                let _ = self.call(&sess, d, None);
            }
        }
        Ok((sess, target))
    }

    fn navigate(&self, session: &str, url: &str) -> Result<(), String> {
        self.call(session, "Page.navigate", Some(json!({"url": url})))?;
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            let r = self.call(session, "Runtime.evaluate", Some(json!({"expression": "document.readyState", "returnByValue": true})))?;
            if r.pointer("/result/value").and_then(Value::as_str) == Some("complete") {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err(format!("browser: {url} did not finish loading in 30s"))
    }

    fn evaluate(&self, session: &str, expr: &str) -> Result<Value, String> {
        let r = self.call(
            session,
            "Runtime.evaluate",
            Some(json!({"expression": expr, "awaitPromise": true, "returnByValue": true})),
        )?;
        if let Some(ex) = r.get("exceptionDetails").filter(|e| !e.is_null()) {
            let mut detail = ex.get("text").and_then(Value::as_str).unwrap_or("").to_string();
            if let Some(d) = ex.pointer("/exception/description").and_then(Value::as_str) {
                if !d.is_empty() {
                    detail = d.to_string();
                }
            }
            return Err(format!("browser: the page threw: {}", detail.lines().next().unwrap_or("")));
        }
        match r.pointer("/result/value") {
            None | Some(Value::Null) => Err("browser: the page answered with no value".into()),
            Some(v) => Ok(v.clone()),
        }
    }

    pub fn kill(&self) {
        self.conn.close();
        if let Some(mut c) = self.child.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if !self.dir.is_empty() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

// ---------------------------------------------------------------- page

const PAGE_CWD: &str = "__AETOX_PAGE_CWD__";
const PAGE_HTML: &str = include_str!("browser/page.html");
const GLOBALS_JS: &str = include_str!("browser/globals.js");
const NODE_SHIM_JS: &str = include_str!("browser/node.js");
const RUN_JS: &str = include_str!("browser/run.js");
const FS_JS: &str = include_str!("browser/fs.js");
const PATH_JS: &str = include_str!("browser/path.js");

#[derive(Default)]
struct PageState {
    bundle: Vec<u8>,
    globals: bool,
    label: String,
    assets: String,
    sess: String,
    target: String,
}

pub struct Page {
    b: Arc<Browser>,
    base: String,
    ctx: String,
    st: Arc<Mutex<PageState>>,
    stop: Arc<AtomicBool>,
    addr: std::net::SocketAddr,
}

fn module_source(rtd: &str, name: &str) -> Result<Vec<u8>, String> {
    if rtd.is_empty() {
        return Err(format!("browser: the host binary is needed to serve {}, and none was found", go_quote(name)));
    }
    let out = Command::new(rtd)
        .args(["--print-module", name])
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("browser: {rtd} --print-module {name}: {e}"))?;
    if !out.status.success() {
        return Err(format!("browser: {rtd} --print-module {name}: {}", super::rtd::exit_string(&out.status)));
    }
    if out.stdout.is_empty() {
        return Err(format!("browser: the host printed no source for {}", go_quote(name)));
    }
    Ok(out.stdout)
}

impl Page {
    pub fn open_on(b: Arc<Browser>, rtd: &str, root: &str) -> Result<Page, String> {
        let shim = module_source(rtd, "vitest")?;
        let ln = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let addr = ln.local_addr().map_err(|e| e.to_string())?;
        let root = super::abs_string(root);
        let st = Arc::new(Mutex::new(PageState::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let srv = Server { root: root.clone(), shim: Arc::new(shim.clone()), st: st.clone() };
        let stop2 = stop.clone();
        std::thread::spawn(move || {
            for c in ln.incoming() {
                if stop2.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(c) = c else { continue };
                let srv = srv.clone();
                std::thread::spawn(move || srv.serve(c));
            }
        });
        let mut p = Page { b: b.clone(), base: format!("http://{addr}"), ctx: String::new(), st, stop, addr };
        match b.new_page_in_context() {
            Ok((sess, ctx, tgt)) => {
                p.ctx = ctx;
                let mut s = p.st.lock().unwrap();
                s.sess = sess;
                s.target = tgt;
            }
            Err(e) => {
                p.close();
                return Err(e);
            }
        }
        Ok(p)
    }

    fn sess(&self) -> String {
        self.st.lock().unwrap().sess.clone()
    }

    fn set_label(&self, n: &str) {
        self.st.lock().unwrap().label = n.to_string();
    }

    fn set_assets(&self, d: &str) {
        self.st.lock().unwrap().assets = d.to_string();
    }

    pub fn run(&self, bundle: Vec<u8>, globals: bool) -> Result<Value, String> {
        {
            let mut s = self.st.lock().unwrap();
            s.bundle = bundle;
            s.globals = globals;
        }
        self.clear_storage();
        self.probe("before");
        let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let url = format!("{}/?t={}", self.base, nanos);
        let sess = self.sess();
        self.b.navigate(&sess, &url)?;
        let out = self.b.evaluate(&sess, "window.__aetoxDone")?;
        self.probe("after");
        Ok(out)
    }

    pub fn refresh(&self) -> Result<(), String> {
        let target = std::mem::take(&mut self.st.lock().unwrap().target);
        if !target.is_empty() {
            let _ = self.b.call("", "Target.closeTarget", Some(json!({"targetId": target})));
        }
        let (sess, tgt) = self.b.new_target_in_context(&self.ctx)?;
        let mut s = self.st.lock().unwrap();
        s.sess = sess;
        s.target = tgt;
        Ok(())
    }

    fn clear_storage(&self) {
        let sess = self.sess();
        let _ = self.b.call(
            &sess,
            "Runtime.evaluate",
            Some(json!({
                "expression": "(async () => {\n  try { localStorage.clear() } catch (e) {}\n  try { sessionStorage.clear() } catch (e) {}\n  try {\n    for (const c of document.cookie.split(';')) {\n      const name = c.split('=')[0].trim()\n      if (name) document.cookie = name + '=; expires=Thu, 01 Jan 1970 00:00:00 GMT; path=/'\n    }\n  } catch (e) {}\n  return true\n})()",
                "awaitPromise": true,
                "returnByValue": true,
            })),
        );
        if let Err(e) = self.b.call(&sess, "Network.clearBrowserCookies", None) {
            if std::env::var("AETOX_TIMING").map(|v| !v.is_empty()).unwrap_or(false) {
                eprintln!("browser: Network.clearBrowserCookies: {e}");
            }
        }
    }

    pub fn heap_mb(&self) -> f64 {
        match self.b.call(&self.sess(), "Runtime.getHeapUsage", None) {
            Ok(v) => v.get("totalSize").and_then(Value::as_f64).unwrap_or(0.0) / (1024.0 * 1024.0),
            Err(_) => 0.0,
        }
    }

    pub fn close(&mut self) {
        if !self.stop.swap(true, Ordering::SeqCst) {
            let _ = TcpStream::connect(self.addr);
        }
        let target = std::mem::take(&mut self.st.lock().unwrap().target);
        if !target.is_empty() {
            let _ = self.b.call("", "Target.closeTarget", Some(json!({"targetId": target})));
        }
        if !self.ctx.is_empty() {
            let _ = self.b.call("", "Target.disposeBrowserContext", Some(json!({"browserContextId": self.ctx})));
            self.ctx.clear();
        }
    }

    fn probe(&self, tag: &str) {
        let Some(path) = mem_path() else { return };
        static SEQ: AtomicI64 = AtomicI64::new(0);
        static MU: Mutex<()> = Mutex::new(());
        let n = SEQ.fetch_add(1, Ordering::SeqCst) + 1;
        let at = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
        let label = self.st.lock().unwrap().label.clone();
        let sess = self.sess();
        let mut s = serde_json::Map::new();
        s.insert("n".into(), json!(n));
        s.insert("at_ms".into(), json!(at));
        s.insert("page".into(), json!(self.base));
        s.insert("tag".into(), json!(tag));
        if !label.is_empty() {
            s.insert("label".into(), json!(label));
        }
        let mut err = String::new();
        match self.b.call(&sess, "Runtime.getHeapUsage", None) {
            Ok(h) => {
                let mb = |k: &str| ((h.get(k).and_then(Value::as_f64).unwrap_or(0.0) / 1024.0 / 1024.0 * 10.0) as i64) as f64 / 10.0;
                let (u, t) = (mb("usedSize"), mb("totalSize"));
                if u != 0.0 {
                    s.insert("heap_used_mb".into(), json!(u));
                }
                if t != 0.0 {
                    s.insert("heap_total_mb".into(), json!(t));
                }
            }
            Err(e) => err = e,
        }
        if let Ok(d) = self.b.call(&sess, "Memory.getDOMCounters", None) {
            for (k, o) in [("documents", "documents"), ("nodes", "nodes"), ("jsEventListeners", "listeners")] {
                let v = d.get(k).and_then(Value::as_i64).unwrap_or(0);
                if v != 0 {
                    s.insert(o.into(), json!(v));
                }
            }
        }
        if let Ok(info) = self.b.call("", "SystemInfo.getProcessInfo", None) {
            let procs: Vec<Value> = info
                .get("processInfo")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|pi| {
                            let id = pi.get("id").and_then(Value::as_i64).unwrap_or(0);
                            let mut m = serde_json::Map::new();
                            m.insert("type".into(), pi.get("type").cloned().unwrap_or(json!("")));
                            m.insert("id".into(), json!(id));
                            let cpu = pi.get("cpuTime").and_then(Value::as_f64).unwrap_or(0.0);
                            if cpu != 0.0 {
                                m.insert("cpu".into(), json!(cpu));
                            }
                            let rss = pid_working_set_mb(id as u32);
                            if rss != 0 {
                                m.insert("rss_mb".into(), json!(rss));
                            }
                            Value::Object(m)
                        })
                        .collect()
                })
                .unwrap_or_default();
            if !procs.is_empty() {
                s.insert("procs".into(), Value::Array(procs));
            }
        }
        if !err.is_empty() {
            s.insert("err".into(), json!(err));
        }
        let line = go_escape(Value::Object(s).to_string()) + "\n";
        let _g = MU.lock().unwrap();
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(&path) {
            let _ = f.write_all(line.as_bytes());
        }
    }
}

fn mem_path() -> Option<String> {
    static P: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    P.get_or_init(|| std::env::var("AETOX_MEM").ok().filter(|v| !v.is_empty())).clone()
}

fn pid_working_set_mb(pid: u32) -> i64 {
    #[cfg(windows)]
    {
        super::rtd::win::working_set(pid).map(|(ws, _)| (ws / (1024 * 1024)) as i64).unwrap_or(0)
    }
    #[cfg(not(windows))]
    {
        let Ok(s) = std::fs::read_to_string(format!("/proc/{pid}/statm")) else { return 0 };
        let f: Vec<&str> = s.split_whitespace().collect();
        if f.len() < 2 {
            return 0;
        }
        let pages: i64 = f[1].parse().unwrap_or(0);
        pages * 4096 / (1024 * 1024)
    }
}

// ---------------------------------------------------------------- server

#[derive(Clone)]
struct Server {
    root: String,
    shim: Arc<Vec<u8>>,
    st: Arc<Mutex<PageState>>,
}

pub fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl Server {
    fn serve(&self, mut c: TcpStream) {
        let Ok(rc) = c.try_clone() else { return };
        let mut br = BufReader::new(rc);
        let mut line = String::new();
        if br.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let mut parts = line.split_whitespace();
        let _method = parts.next().unwrap_or("");
        let target = parts.next().unwrap_or("/").to_string();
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
        let mut body = vec![0u8; len.min(64 << 20)];
        if !body.is_empty() && br.read_exact(&mut body).is_err() {
            return;
        }
        let path = pct_decode(target.split('?').next().unwrap_or("/"));
        let (status, ctype, cache, out) = self.route(&path, &body);
        let head = format!(
            "HTTP/1.1 {}\r\nContent-Type: {}\r\nCache-Control: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            status,
            ctype,
            cache,
            out.len()
        );
        let _ = c.write_all(head.as_bytes());
        let _ = c.write_all(&out);
        let _ = c.flush();
    }

    fn route(&self, path: &str, body: &[u8]) -> (&'static str, &'static str, &'static str, Vec<u8>) {
        const JS: &str = "text/javascript; charset=utf-8";
        let (bundle, globals) = {
            let s = self.st.lock().unwrap();
            (s.bundle.clone(), s.globals)
        };
        let ok = |t: &'static str, b: Vec<u8>| ("200 OK", t, "no-store", b);
        match path {
            "/" => ok(
                "text/html; charset=utf-8",
                PAGE_HTML.replace(PAGE_CWD, &go_quote(&to_slash(&self.root))).into_bytes(),
            ),
            "/run.js" => ok(JS, if globals { format!("{GLOBALS_JS}{RUN_JS}") } else { RUN_JS.to_string() }.into_bytes()),
            "/shim.js" => ok(JS, self.shim.to_vec()),
            "/fs.js" => ok(JS, FS_JS.as_bytes().to_vec()),
            "/path.js" => ok(JS, PATH_JS.as_bytes().to_vec()),
            "/node.js" => ok(JS, NODE_SHIM_JS.as_bytes().to_vec()),
            "/__fs" => ("200 OK", "application/json", "no-store", (go_escape(self.fs(body).to_string()) + "\n").into_bytes()),
            "/test.mjs" => ok(JS, bundle),
            _ => match self.asset(path) {
                Some((t, b)) => ("200 OK", t, "public, max-age=31536000, immutable", b),
                None => ("404 Not Found", "text/plain; charset=utf-8", "no-store", b"404 page not found\n".to_vec()),
            },
        }
    }

    fn asset(&self, path: &str) -> Option<(&'static str, Vec<u8>)> {
        let d = self.st.lock().unwrap().assets.clone();
        if d.is_empty() {
            return None;
        }
        let name = path.strip_prefix('/').unwrap_or(path);
        if name.is_empty() || name != base(name) || name.starts_with('.') {
            return None;
        }
        let t = match super::ext(name).as_str() {
            ".mjs" | ".js" => "text/javascript; charset=utf-8",
            ".css" => "text/css; charset=utf-8",
            _ => return None,
        };
        let full = join(&[&d, name]);
        if dir(&full) != super::clean(&d) {
            return None;
        }
        std::fs::read(&full).ok().map(|b| (t, b))
    }

    fn within(&self, p: &str) -> Result<String, String> {
        let mut abs = p.to_string();
        if !bundle::is_abs(&abs) {
            abs = join(&[&self.root, &bundle::from_slash(&abs)]);
        }
        let abs = super::clean(&abs);
        match super::rel(&self.root, &abs) {
            Ok(r) if r != ".." && !r.starts_with(&format!("..{}", std::path::MAIN_SEPARATOR)) => Ok(abs),
            _ => Err(p.to_string()),
        }
    }

    fn fs(&self, body: &[u8]) -> Value {
        #[derive(serde::Deserialize)]
        struct Req {
            #[serde(default)]
            op: String,
            #[serde(default)]
            args: Vec<Value>,
        }
        let req: Req = match serde_json::from_slice(body) {
            Ok(r) => r,
            Err(e) => return json!({"error": e.to_string()}),
        };
        let s = |i: usize| req.args.get(i).and_then(Value::as_str).unwrap_or("").to_string();
        let refusal = |p: &str| {
            if p.is_empty() {
                "aetox fs bridge: a path outside the project was refused".to_string()
            } else {
                format!("aetox fs bridge: {p} is outside the project")
            }
        };
        let oserr = |op: &str, p: &str, e: std::io::Error| super::io_err_op(op, Path::new(p), &e);
        let path = match req.op.as_str() {
            "readFileSync" | "existsSync" | "readdirSync" | "statSync" | "writeFileSync" | "mkdirSync" | "rmSync" => {
                match self.within(&s(0)) {
                    Ok(p) => p,
                    Err(p) if req.op == "existsSync" => {
                        let _ = p;
                        return json!({"value": false});
                    }
                    Err(p) => return json!({"error": refusal(&p)}),
                }
            }
            _ => return json!({"error": format!("aetox fs bridge: {} is not provided", req.op)}),
        };
        match req.op.as_str() {
            "readFileSync" => match std::fs::read(&path) {
                Err(e) => json!({"error": oserr("open", &path, e)}),
                Ok(b) => {
                    if !s(1).is_empty() {
                        json!({"value": String::from_utf8_lossy(&b)})
                    } else {
                        use base64::Engine;
                        json!({"value": base64::engine::general_purpose::STANDARD.encode(&b)})
                    }
                }
            },
            "existsSync" => json!({"value": std::fs::metadata(&path).is_ok()}),
            "readdirSync" => match std::fs::read_dir(&path) {
                Err(e) => json!({"error": oserr("open", &path, e)}),
                Ok(rd) => {
                    let mut ents: Vec<(String, bool)> = rd
                        .flatten()
                        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().map(|t| t.is_dir()).unwrap_or(false)))
                        .collect();
                    ents.sort();
                    if req.args.get(1).and_then(Value::as_bool).unwrap_or(false) {
                        json!({"value": ents.iter().map(|(n, d)| json!({"dir": d, "name": n})).collect::<Vec<_>>()})
                    } else {
                        json!({"value": ents.into_iter().map(|(n, _)| n).collect::<Vec<_>>()})
                    }
                }
            },
            "statSync" => match std::fs::metadata(&path) {
                Err(e) => json!({"error": oserr("stat", &path, e)}),
                Ok(m) => {
                    let ms = m
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                        .map(|d| d.as_nanos() as f64 / 1e6)
                        .unwrap_or(0.0);
                    json!({"value": {"dir": m.is_dir(), "mtimeMs": ms, "size": m.len()}})
                }
            },
            "writeFileSync" => match std::fs::write(&path, s(1)) {
                Err(e) => json!({"error": oserr("open", &path, e)}),
                Ok(_) => json!({"value": true}),
            },
            "mkdirSync" => match std::fs::create_dir_all(&path) {
                Err(e) => json!({"error": oserr("mkdir", &path, e)}),
                Ok(_) => json!({"value": true}),
            },
            _ => match super::npmfetch::remove_all(&path) {
                Err(e) => json!({"error": oserr("unlinkat", &path, e)}),
                Ok(_) => json!({"value": true}),
            },
        }
    }
}

// ---------------------------------------------------------------- runner

#[derive(Clone, Default)]
pub struct Options {
    pub root: String,
    pub rtd: String,
    pub browser: String,
    pub cache: Option<Arc<SvelteCache>>,
    pub globals: bool,
    pub setup_files: Vec<String>,
    pub shared: Option<Arc<Browser>>,
    pub recycle_every: i64,
    pub heap_cap_mb: f64,
}

pub struct Runner {
    p: Page,
    root: String,
    rtd: String,
    cache: Arc<SvelteCache>,
    n: i64,
    globals: bool,
    setup: Vec<String>,
    own: Option<Arc<Browser>>,
    files: i64,
    recycle_every: i64,
    heap_cap_mb: f64,
}

fn env_int(name: &str, def: i64) -> i64 {
    std::env::var(name).ok().and_then(|v| v.parse::<i64>().ok()).filter(|n| *n > 0).unwrap_or(def)
}

fn timing() -> bool {
    std::env::var("AETOX_TIMING").map(|v| !v.is_empty()).unwrap_or(false)
}

impl Runner {
    pub fn new(opt: Options) -> Result<Runner, String> {
        let start = Instant::now();
        let cache = opt.cache.clone().unwrap_or_else(|| Arc::new(SvelteCache::new_test(&opt.root, "", &opt.rtd)));
        let (p, own) = match &opt.shared {
            Some(b) => (Page::open_on(b.clone(), &opt.rtd, &opt.root)?, None),
            None => {
                let bin = if opt.browser.is_empty() { find()? } else { opt.browser.clone() };
                let b = launch(&bin)?;
                match Page::open_on(b.clone(), &opt.rtd, &opt.root) {
                    Ok(p) => (p, Some(b)),
                    Err(e) => {
                        b.kill();
                        return Err(e);
                    }
                }
            }
        };
        let (mut globals, mut setup) = (opt.globals, opt.setup_files.clone());
        if !globals && setup.is_empty() {
            if let Ok(cfg) = bundle::read_config(&opt.root) {
                globals = cfg.test.globals;
                setup = cfg.test.setup_files;
            }
        }
        let recycle = if opt.recycle_every == 0 { env_int("AETOX_PAGE_FILES", 1) } else { opt.recycle_every };
        let cap = if opt.heap_cap_mb == 0.0 { env_int("AETOX_PAGE_HEAP_MB", 192) as f64 } else { opt.heap_cap_mb };
        if timing() {
            eprintln!("timing browser-open {} ms", start.elapsed().as_millis());
        }
        Ok(Runner {
            p,
            root: opt.root,
            rtd: opt.rtd,
            cache,
            n: 0,
            globals,
            setup,
            own,
            files: 0,
            recycle_every: recycle,
            heap_cap_mb: cap,
        })
    }

    pub fn browser(&self) -> String {
        self.p.b.path()
    }

    pub fn close(&mut self) {
        self.p.close();
        if let Some(b) = &self.own {
            b.kill();
        }
    }

    fn run(&mut self, data: Vec<u8>) -> Result<Value, String> {
        let res = self.p.run(data, self.globals);
        self.files += 1;
        let mut recycle = res.is_err() || (self.recycle_every > 0 && self.files % self.recycle_every == 0);
        if !recycle && self.heap_cap_mb > 0.0 && self.p.heap_mb() > self.heap_cap_mb {
            recycle = true;
        }
        if recycle {
            let t = Instant::now();
            if let Err(e) = self.p.refresh() {
                eprintln!("browser: refresh: {e}");
            }
            if timing() {
                eprintln!("timing browser-refresh files={} {} ms", self.files, t.elapsed().as_millis());
            }
        }
        res
    }

    pub fn run_file(&mut self, file: &str) -> Result<Value, String> {
        let abs = super::abs_string(file);
        let tmp = join(&[&self.root, ".aetox-rt", "tmp", "browser"]);
        std::fs::create_dir_all(&tmp).map_err(|e| super::io_err_op("mkdir", Path::new(&tmp), &e))?;
        self.n += 1;
        let out = join(&[&tmp, &format!("test-{}.mjs", self.n)]);
        let t0 = Instant::now();
        let entry = bundle::entry::test_entry(&self.root, &tmp, &abs, &self.setup, self.n).map_err(|e| format!("entry: {e}"))?;
        let bundled = bundle::entry::build_entry(
            &bundle::Options {
                root: self.root.clone(),
                store: self.root.clone(),
                rtd: self.rtd.clone(),
                cache: Some(self.cache.clone()),
                ..Default::default()
            },
            &entry,
            &out,
        )
        .map_err(|e| format!("bundle: {e}"))?;
        let data = std::fs::read(&bundled).map_err(|e| super::io_err_op("open", Path::new(&bundled), &e))?;
        self.p.set_label(&base(file));
        self.p.set_assets(&dir(&bundled));
        let bms = t0.elapsed().as_millis();
        let t1 = Instant::now();
        let res = self.run(data);
        if timing() {
            eprintln!("timing browser-file {} bundle={} ms run={} ms", base(file), bms, t1.elapsed().as_millis());
        }
        res
    }

    pub fn run_bundled(&mut self, file: &str, bundled: &str) -> Result<Value, String> {
        let data = std::fs::read(bundled).map_err(|e| super::io_err_op("open", Path::new(bundled), &e))?;
        self.p.set_label(&base(file));
        self.p.set_assets(&dir(bundled));
        self.run(data)
    }
}
