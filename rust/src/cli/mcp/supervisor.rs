//! `aetox-rt mcp --config aetox-mcp.json`: other MCP servers as children,
//! their tools under `<server>__<tool>`, each child with an RSS cap, a call
//! timeout, and a restart budget.

use super::compact_json;
use crate::cli::rtd::{self, HostEv, Sampler};
use crate::cli::{audit, failf, json_line};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Deserialize, Clone, Default)]
pub struct ServerCfg {
    #[serde(default)]
    command: String,
    #[serde(default, deserialize_with = "crate::cli::bundle::null_default")]
    args: Vec<String>,
    #[serde(default, deserialize_with = "crate::cli::bundle::null_default")]
    env: BTreeMap<String, String>,
    #[serde(default)]
    cwd: String,
    #[serde(default)]
    limits: Limits,
    #[serde(default)]
    restart: Restart,
}

#[derive(Deserialize, Clone, Default)]
struct Limits {
    #[serde(default)]
    rss_mb: i64,
    #[serde(default)]
    timeout_ms: i64,
}

#[derive(Deserialize, Clone, Default)]
struct Restart {
    #[serde(default)]
    max: i64,
    #[serde(default)]
    backoff_ms: i64,
}

#[derive(Deserialize)]
struct Config {
    #[serde(default, deserialize_with = "crate::cli::bundle::null_default")]
    servers: BTreeMap<String, ServerCfg>,
}

fn load(path: &str) -> Result<BTreeMap<String, ServerCfg>, String> {
    let b = std::fs::read(path).map_err(|e| crate::cli::io_err_op("open", std::path::Path::new(path), &e))?;
    let c: Config = serde_json::from_slice(&b).map_err(|e| format!("{path}: {e}"))?;
    if c.servers.is_empty() {
        return Err(format!("{path}: no servers"));
    }
    let dir = crate::cli::abs_string(&crate::cli::dir(path));
    let mut out = BTreeMap::new();
    for (name, mut s) in c.servers {
        if s.command.trim().is_empty() {
            return Err(format!("{path}: servers.{name} has no command"));
        }
        if s.limits.timeout_ms <= 0 {
            s.limits.timeout_ms = 30000;
        }
        if s.restart.backoff_ms <= 0 {
            s.restart.backoff_ms = 200;
        }
        if !s.cwd.is_empty() && !crate::cli::bundle::is_abs(&s.cwd) {
            s.cwd = crate::cli::join(&[&dir, &s.cwd]);
        }
        out.insert(name, s);
    }
    Ok(out)
}

pub fn run(cfg_path: &str, audit_path: &str) -> i32 {
    let servers = match load(cfg_path) {
        Ok(s) => s,
        Err(e) => {
            failf(format!("mcp: {e}"));
            return 2;
        }
    };
    eprintln!("aetox-rt: mcp supervisor: {} server(s) from {}", servers.len(), cfg_path);
    let sup = Supervisor::new(servers, audit_path.to_string());
    sup.run(std::io::stdin().lock());
    0
}

#[derive(Deserialize)]
struct RpcMsg {
    #[serde(default)]
    id: Option<Box<RawValue>>,
    #[serde(default)]
    method: String,
    #[serde(default)]
    params: Option<Box<RawValue>>,
    #[serde(default)]
    result: Option<Box<RawValue>>,
    #[serde(default)]
    error: Option<RpcError>,
}

#[derive(Deserialize, Serialize, Clone)]
struct RpcError {
    #[serde(default)]
    code: i64,
    #[serde(default)]
    message: String,
}

struct AgentError {
    code: String,
    message: String,
}

enum Reply {
    Msg(RpcMsg),
    Died,
}

pub struct Supervisor {
    names: Vec<String>,
    agents: HashMap<String, Arc<Agent>>,
    audit_path: String,
    closing: AtomicBool,
    kills: AtomicI64,
    restarts: AtomicI64,
    wmu: Mutex<()>,
}

#[derive(Default)]
struct AgentState {
    pid: Option<u32>,
    stdin: Option<ChildStdin>,
    samp: Option<Sampler>,
    tools: Vec<Map<String, Value>>,
    state: String,
    code: String,
    restarts: i64,
    next_id: i64,
    waiters: HashMap<i64, SyncSender<Reply>>,
    gen: u64,
    alive: bool,
    exit_code: i32,
    kill_why: String,
    peak: i64,
}

struct Agent {
    name: String,
    cfg: ServerCfg,
    st: Mutex<AgentState>,
    wmu: Mutex<()>,
}

impl Supervisor {
    fn new(servers: BTreeMap<String, ServerCfg>, audit_path: String) -> Arc<Supervisor> {
        let names: Vec<String> = servers.keys().cloned().collect();
        let agents = servers
            .into_iter()
            .map(|(n, cfg)| {
                let st = AgentState { state: "starting".into(), ..Default::default() };
                (n.clone(), Arc::new(Agent { name: n, cfg, st: Mutex::new(st), wmu: Mutex::new(()) }))
            })
            .collect();
        Arc::new(Supervisor {
            names,
            agents,
            audit_path,
            closing: AtomicBool::new(false),
            kills: AtomicI64::new(0),
            restarts: AtomicI64::new(0),
            wmu: Mutex::new(()),
        })
    }

    fn logf(&self, msg: String) {
        eprintln!("{msg}");
    }

    fn audit_kill(&self, target: &str, rule: &str) {
        if self.audit_path.is_empty() {
            return;
        }
        let line = json_line(&json!({"kind": "mcp", "target": target, "decision": "kill", "rule": rule}));
        if let Err(e) = audit::append(&self.audit_path, &line) {
            self.logf(format!("supervisor: audit {}: {}", self.audit_path, e));
        }
    }

    fn forward(&self, line: &str) {
        let _g = self.wmu.lock().unwrap();
        let mut o = std::io::stdout().lock();
        let mut b = line.as_bytes().to_vec();
        b.push(b'\n');
        let _ = o.write_all(&b);
        let _ = o.flush();
    }

    fn reply<T: Serialize>(&self, id: Option<&RawValue>, result: T) {
        let result = super::sorted(serde_json::to_value(result).unwrap_or(Value::Null));
        #[derive(Serialize)]
        struct R<'a, T> {
            jsonrpc: &'static str,
            id: Option<&'a RawValue>,
            result: T,
        }
        self.forward(&json_line(&R { jsonrpc: "2.0", id, result }));
    }

    fn reply_raw(&self, id: Option<&RawValue>, result: Option<&RawValue>) {
        let id = id.map(|r| r.get()).unwrap_or("null");
        let res = result.map(|r| compact_json(r.get())).unwrap_or_else(|| "null".into());
        self.forward(&crate::cli::go_escape(format!(r#"{{"jsonrpc":"2.0","id":{},"result":{}}}"#, compact_json(id), res)));
    }

    fn reply_err(&self, id: Option<&RawValue>, code: i64, msg: &str) {
        #[derive(Serialize)]
        struct R<'a> {
            jsonrpc: &'static str,
            id: Option<&'a RawValue>,
            error: RpcError,
        }
        self.forward(&json_line(&R { jsonrpc: "2.0", id, error: RpcError { code, message: msg.into() } }));
    }

    fn run(self: &Arc<Self>, mut input: impl BufRead) {
        for name in &self.names {
            let a = self.agents[name].clone();
            if a.start(self).is_err() {
                a.mark_failed(self, "mcp.server.start");
            }
        }
        let mut buf = Vec::new();
        loop {
            buf.clear();
            let r = input.read_until(b'\n', &mut buf);
            let t = String::from_utf8_lossy(&buf).trim().to_string();
            if !t.is_empty() {
                self.handle(&t);
            }
            if !matches!(r, Ok(n) if n > 0) {
                break;
            }
        }
        self.closing.store(true, Ordering::SeqCst);
        for name in &self.names {
            self.agents[name].stop();
        }
        self.summary();
    }

    fn handle(self: &Arc<Self>, line: &str) {
        let m: RpcMsg = match serde_json::from_str(line) {
            Ok(m) => m,
            Err(e) => {
                self.reply_err(None, -32700, &format!("parse error: {e}"));
                return;
            }
        };
        let id = m.id.as_deref().filter(|r| r.get() != "null");
        let notification = id.is_none();
        match m.method.as_str() {
            "initialize" => {
                let mut version = "2024-11-05".to_string();
                if let Some(v) = m.params.as_deref().and_then(|p| serde_json::from_str::<Value>(p.get()).ok()) {
                    if let Some(s) = v.get("protocolVersion").and_then(|s| s.as_str()).filter(|s| !s.is_empty()) {
                        version = s.into();
                    }
                }
                self.reply(
                    id,
                    json!({
                        "protocolVersion": version,
                        "capabilities": {"tools": {}},
                        "serverInfo": {"name": "aetox-supervisor", "version": "0.3.2"},
                    }),
                );
            }
            "notifications/initialized" | "initialized" => {}
            "ping" => self.reply(id, json!({})),
            "tools/list" => self.reply(id, json!({"tools": self.tools()})),
            "tools/call" => {
                if !notification {
                    self.tools_call(id, m.params.as_deref());
                }
            }
            "" => {
                if !notification {
                    self.reply_err(id, -32600, "invalid request: no method");
                }
            }
            other => {
                if !notification {
                    self.reply_err(id, -32601, &format!("method not found: {other}"));
                }
            }
        }
    }

    fn tools(&self) -> Vec<Value> {
        let mut out = Vec::new();
        for name in &self.names {
            let st = self.agents[name].st.lock().unwrap();
            if st.state != "ready" {
                continue;
            }
            for t in &st.tools {
                let tn = t.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let mut cp = t.clone();
                cp.insert("name".into(), Value::String(format!("{name}__{tn}")));
                out.push(Value::Object(cp));
            }
        }
        out
    }

    fn tools_call(self: &Arc<Self>, id: Option<&RawValue>, params: Option<&RawValue>) {
        #[derive(Deserialize)]
        struct P {
            #[serde(default)]
            name: String,
            #[serde(default)]
            arguments: Option<Box<RawValue>>,
        }
        let raw = params.map(|p| p.get());
        let p: P = match serde_json::from_str(raw.unwrap_or("")) {
            Ok(p) => p,
            Err(e) => {
                self.reply_err(id, -32602, &format!("invalid params: {}", super::unmarshal_err(raw, e)));
                return;
            }
        };
        let i = p.name.find("__");
        let Some(i) = i.filter(|&i| i > 0 && i + 2 < p.name.len()) else {
            self.reply_err(id, -32602, &format!("unknown tool: {}", p.name));
            return;
        };
        let (server, tool) = (&p.name[..i], &p.name[i + 2..]);
        let Some(a) = self.agents.get(server).cloned() else {
            self.reply_err(id, -32602, &format!("unknown tool: {}", p.name));
            return;
        };
        match a.call_tool(self, tool, p.arguments.as_deref()) {
            Err(ae) => {
                self.logf(format!("supervisor: {}: {}", p.name, ae.code));
                let text = json_line(&json!({"code": ae.code, "message": ae.message}));
                self.reply(id, json!({"content": [{"type": "text", "text": text}], "isError": true}));
            }
            Ok(res) => {
                if let Some(e) = res.error {
                    self.reply_err(id, e.code, &e.message);
                    return;
                }
                self.reply_raw(id, res.result.as_deref());
            }
        }
    }

    fn summary(&self) {
        let mut total = 0i64;
        let mut parts = Vec::new();
        let mut failed = 0;
        for name in &self.names {
            let a = &self.agents[name];
            let p = a.peak_rss();
            total += p >> 20;
            parts.push(format!("{name}:{}", p >> 20));
            if a.st.lock().unwrap().state == "failed" {
                failed += 1;
            }
        }
        self.logf(format!(
            "supervisor: servers={} tools={} kills={} restarts={} failed={} rss_peak_mb={} total_peak_mb={}",
            self.names.len(),
            self.tools().len(),
            self.kills.load(Ordering::SeqCst),
            self.restarts.load(Ordering::SeqCst),
            failed,
            parts.join(","),
            total
        ));
    }
}

fn kill_tree(pid: Option<u32>) {
    if let Some(pid) = pid {
        rtd::kill_pid(pid);
    }
}

impl Agent {
    fn start(self: &Arc<Self>, sup: &Arc<Supervisor>) -> Result<(), String> {
        let mut cmd = Command::new(&self.cfg.command);
        cmd.args(&self.cfg.args);
        if !self.cfg.cwd.is_empty() {
            cmd.current_dir(&self.cfg.cwd);
        }
        for (k, v) in &self.cfg.env {
            cmd.env(k, v);
        }
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0000_0200);
        }
        let mut child = cmd.spawn().map_err(|e| crate::cli::os_err(&e))?;
        let pid = child.id();
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let gen = {
            let mut st = self.st.lock().unwrap();
            st.gen += 1;
            st.pid = Some(pid);
            st.stdin = stdin;
            st.state = "starting".into();
            st.code.clear();
            st.kill_why.clear();
            st.exit_code = 0;
            st.tools.clear();
            st.alive = true;
            st.gen
        };
        {
            let prefix = format!("[{}] ", self.name);
            std::thread::spawn(move || {
                let mut br = BufReader::new(stderr);
                let mut buf = Vec::new();
                loop {
                    buf.clear();
                    match br.read_until(b'\n', &mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            if buf.last() != Some(&b'\n') {
                                // An unterminated last line stays buffered, as Go's writer does.
                                break;
                            }
                            let l = String::from_utf8_lossy(&buf[..buf.len() - 1]);
                            eprintln!("{prefix}{}", l.trim_end_matches('\r'));
                        }
                    }
                }
            });
        }
        if self.cfg.limits.rss_mb > 0 {
            let (tx, rx) = mpsc::channel::<HostEv>();
            let s = Sampler::start(pid, self.cfg.limits.rss_mb << 20, tx);
            s.arm();
            self.st.lock().unwrap().samp = Some(s);
            let (a, sup) = (self.clone(), sup.clone());
            std::thread::spawn(move || a.watch_rss(&sup, gen, rx));
        }
        {
            let a = self.clone();
            std::thread::spawn(move || a.read_loop(gen, stdout));
        }
        {
            let (a, sup) = (self.clone(), sup.clone());
            std::thread::spawn(move || a.wait_loop(&sup, gen, child));
        }
        if let Err(e) = self.handshake(gen) {
            sup.logf(format!("supervisor: {}: handshake: {}", self.name, e));
            self.mark_failed(sup, "mcp.server.start");
            return Err(e);
        }
        let n = {
            let mut st = self.st.lock().unwrap();
            if st.gen == gen {
                st.state = "ready".into();
            }
            st.tools.len()
        };
        sup.logf(format!("supervisor: {}: ready, {} tool(s)", self.name, n));
        Ok(())
    }

    fn handshake(&self, gen: u64) -> Result<(), String> {
        let params = json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": {"name": "aetox-rt-supervisor", "version": "0.3.2"},
        });
        let res = self.request(gen, "initialize", &params.to_string(), HANDSHAKE_TIMEOUT).map_err(|e| format!("{}: {}", e.code, e.message))?;
        if let Some(e) = res.error {
            return Err(format!("initialize: {}", e.message));
        }
        self.send(&json_line(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})))?;
        let res = self.request(gen, "tools/list", "{}", HANDSHAKE_TIMEOUT).map_err(|e| format!("{}: {}", e.code, e.message))?;
        #[derive(Deserialize)]
        struct Out {
            #[serde(default, deserialize_with = "crate::cli::bundle::null_default")]
            tools: Vec<Map<String, Value>>,
        }
        let raw = res.result.as_deref().map(|r| r.get()).unwrap_or("null");
        let out: Out = serde_json::from_str(raw).map_err(|e| format!("tools/list: {e}"))?;
        self.st.lock().unwrap().tools = out.tools;
        Ok(())
    }

    fn send(&self, line: &str) -> Result<(), String> {
        let _g = self.wmu.lock().unwrap();
        let mut st = self.st.lock().unwrap();
        let Some(w) = st.stdin.as_mut() else { return Err("server is not running".into()) };
        let mut b = line.as_bytes().to_vec();
        b.push(b'\n');
        w.write_all(&b).and_then(|_| w.flush()).map_err(|e| e.to_string())
    }

    /// One request; `params` is JSON text, kept as it is.
    fn request(&self, gen: u64, method: &str, params: &str, timeout: Duration) -> Result<RpcMsg, AgentError> {
        let (tx, rx) = mpsc::sync_channel::<Reply>(1);
        let id = {
            let mut st = self.st.lock().unwrap();
            if st.gen != gen || !st.alive {
                return Err(AgentError { code: "mcp.server.exit".into(), message: "server is not running".into() });
            }
            st.next_id += 1;
            let id = st.next_id;
            st.waiters.insert(id, tx);
            id
        };
        let line = crate::cli::go_escape(format!(
            r#"{{"id":{id},"jsonrpc":"2.0","method":{},"params":{}}}"#,
            serde_json::to_string(method).unwrap(),
            compact_json(params)
        ));
        let sent = self.send(&line);
        let res = match sent {
            Err(e) => Err(AgentError { code: "mcp.server.exit".into(), message: e }),
            Ok(()) => match rx.recv_timeout(timeout) {
                Ok(Reply::Msg(m)) => Ok(m),
                Ok(Reply::Died) | Err(RecvTimeoutError::Disconnected) => Err(self.died_error()),
                Err(RecvTimeoutError::Timeout) => Err(AgentError {
                    code: "mcp.server.timeout".into(),
                    message: format!("{} did not answer {} in {}", self.name, method, super::go_duration(timeout.as_millis() as i64)),
                }),
            },
        };
        self.st.lock().unwrap().waiters.remove(&id);
        res
    }

    fn died_error(&self) -> AgentError {
        let st = self.st.lock().unwrap();
        match st.kill_why.as_str() {
            "rss" => AgentError { code: "mcp.server.rss".into(), message: format!("{} was over its RSS cap and was killed", self.name) },
            "timeout" => AgentError { code: "mcp.server.timeout".into(), message: format!("{} passed its timeout and was killed", self.name) },
            _ => AgentError { code: "mcp.server.exit".into(), message: format!("{} exited (exit code {})", self.name, st.exit_code) },
        }
    }

    fn read_loop(&self, gen: u64, r: std::process::ChildStdout) {
        let mut br = BufReader::with_capacity(64 * 1024, r);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            let n = br.read_until(b'\n', &mut buf);
            let t = String::from_utf8_lossy(&buf).trim().to_string();
            if !t.is_empty() {
                self.dispatch(gen, &t);
            }
            if !matches!(n, Ok(k) if k > 0) {
                return;
            }
        }
    }

    fn dispatch(&self, _gen: u64, line: &str) {
        let m: RpcMsg = match serde_json::from_str(line) {
            Ok(m) => m,
            Err(_) => {
                let shown: String = line.chars().take(120).collect();
                eprintln!("supervisor: {}: non-JSON line on stdout: {}", self.name, shown);
                return;
            }
        };
        if m.method.is_empty() {
            let Some(id) = m.id.as_deref() else { return };
            let Ok(id) = serde_json::from_str::<i64>(id.get()) else { return };
            let ch = self.st.lock().unwrap().waiters.get(&id).cloned();
            if let Some(ch) = ch {
                let _ = ch.try_send(Reply::Msg(m));
            }
            return;
        }
        let Some(id) = m.id.as_deref().filter(|r| r.get() != "null") else {
            forward_line(line);
            return;
        };
        let _ = self.send(&crate::cli::go_escape(format!(
            r#"{{"error":{{"code":-32601,"message":"aetox-rt supervisor does not answer server requests"}},"id":{},"jsonrpc":"2.0"}}"#,
            compact_json(id.get())
        )));
    }

    fn wait_loop(&self, sup: &Arc<Supervisor>, gen: u64, mut child: std::process::Child) {
        let status = child.wait();
        let (why, state, waiters) = {
            let mut st = self.st.lock().unwrap();
            if st.gen != gen {
                return;
            }
            if let Ok(s) = &status {
                st.exit_code = s.code().unwrap_or(-1);
            }
            if let Some(mut s) = st.samp.take() {
                st.peak = st.peak.max(s.peak());
                s.stop();
            }
            st.stdin = None;
            st.alive = false;
            let w: Vec<SyncSender<Reply>> = st.waiters.values().cloned().collect();
            (st.kill_why.clone(), st.state.clone(), w)
        };
        for w in waiters {
            let _ = w.try_send(Reply::Died);
        }
        if state == "failed" {
            return;
        }
        let err = match &status {
            Ok(s) => rtd::exit_string(s),
            Err(e) => e.to_string(),
        };
        self.on_exit(sup, gen, &why, &err);
    }

    fn on_exit(&self, sup: &Arc<Supervisor>, gen: u64, why: &str, err: &str) {
        if sup.closing.load(Ordering::SeqCst) {
            return;
        }
        let (restarts, max, backoff) = {
            let st = self.st.lock().unwrap();
            if st.gen != gen || st.state == "failed" {
                return;
            }
            (st.restarts, self.cfg.restart.max, self.cfg.restart.backoff_ms)
        };
        if !why.is_empty() {
            sup.kills.fetch_add(1, Ordering::SeqCst);
        }
        if restarts >= max {
            self.mark_failed(sup, "mcp.server.capped");
            return;
        }
        let attempt = {
            let mut st = self.st.lock().unwrap();
            st.restarts += 1;
            st.restarts
        };
        sup.restarts.fetch_add(1, Ordering::SeqCst);
        let msg = if err.is_empty() { String::new() } else { format!(": {err}") };
        sup.logf(format!("supervisor: {}: exited{}; restart {}/{} in {} ms", self.name, msg, attempt, max, backoff));
        std::thread::sleep(Duration::from_millis(backoff as u64));
        if sup.closing.load(Ordering::SeqCst) {
            return;
        }
        let me = sup.agents[&self.name].clone();
        if me.start(sup).is_err() {
            me.mark_failed(sup, "mcp.server.start");
        }
    }

    fn mark_failed(&self, sup: &Supervisor, code: &str) {
        let pid = {
            let mut st = self.st.lock().unwrap();
            if st.state == "failed" {
                return;
            }
            st.state = "failed".into();
            st.code = code.into();
            st.pid
        };
        kill_tree(pid);
        sup.logf(format!("supervisor: {}: failed ({})", self.name, code));
    }

    fn watch_rss(&self, sup: &Arc<Supervisor>, gen: u64, rx: mpsc::Receiver<HostEv>) {
        loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(HostEv::Trip(_)) => {
                    let (pid, rss) = {
                        let mut st = self.st.lock().unwrap();
                        if st.gen != gen || st.state == "failed" || !st.alive {
                            return;
                        }
                        st.kill_why = "rss".into();
                        let rss = st.samp.as_ref().map(|s| s.peak()).unwrap_or(0);
                        if let Some(mut s) = st.samp.take() {
                            st.peak = st.peak.max(s.peak());
                            s.stop();
                        }
                        (st.pid, rss)
                    };
                    sup.audit_kill(&self.name, "rss");
                    sup.logf(format!(
                        "supervisor: {}: over its {} MB RSS cap ({} MB), killing the tree",
                        self.name,
                        self.cfg.limits.rss_mb,
                        rss >> 20
                    ));
                    kill_tree(pid);
                    return;
                }
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => {
                    let st = self.st.lock().unwrap();
                    if st.gen != gen || !st.alive {
                        return;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn call_tool(&self, sup: &Supervisor, tool: &str, args: Option<&RawValue>) -> Result<RpcMsg, AgentError> {
        let (state, code, gen) = {
            let st = self.st.lock().unwrap();
            (st.state.clone(), st.code.clone(), st.gen)
        };
        match state.as_str() {
            "failed" => {
                let code = if code.is_empty() { "mcp.server.capped".to_string() } else { code };
                return Err(AgentError { message: format!("{} is marked failed ({})", self.name, code), code });
            }
            "starting" => return Err(AgentError { code: "mcp.server.starting".into(), message: format!("{} is starting", self.name) }),
            _ => {}
        }
        let args = args.map(|a| compact_json(a.get())).unwrap_or_else(|| "null".into());
        let params = format!(r#"{{"arguments":{},"name":{}}}"#, args, serde_json::to_string(tool).unwrap());
        let timeout = Duration::from_millis(self.cfg.limits.timeout_ms as u64);
        match self.request(gen, "tools/call", &params, timeout) {
            Ok(m) => Ok(m),
            Err(ae) => {
                if ae.code == "mcp.server.timeout" {
                    self.kill_for(sup, "timeout");
                }
                Err(ae)
            }
        }
    }

    fn kill_for(&self, sup: &Supervisor, why: &str) {
        let pid = {
            let mut st = self.st.lock().unwrap();
            if st.state == "failed" {
                return;
            }
            st.kill_why = why.into();
            st.pid
        };
        sup.audit_kill(&self.name, why);
        kill_tree(pid);
    }

    fn stop(&self) {
        let pid = self.st.lock().unwrap().pid;
        if pid.is_none() {
            return;
        }
        kill_tree(pid);
        for _ in 0..200 {
            if !self.st.lock().unwrap().alive {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn peak_rss(&self) -> i64 {
        let st = self.st.lock().unwrap();
        let mut p = st.peak;
        if let Some(s) = &st.samp {
            p = p.max(s.peak());
        }
        p
    }
}

/// A server's notification, passed through to the client as it came.
fn forward_line(line: &str) {
    static WMU: Mutex<()> = Mutex::new(());
    let _g = WMU.lock().unwrap();
    let mut o = std::io::stdout().lock();
    let mut b = line.as_bytes().to_vec();
    b.push(b'\n');
    let _ = o.write_all(&b);
    let _ = o.flush();
}
