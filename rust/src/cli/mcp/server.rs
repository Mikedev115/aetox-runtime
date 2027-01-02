//! JSON-RPC 2.0 over newline-delimited stdio: initialize, ping, tools/list,
//! tools/call.

use super::control::Control;
use super::session::{Call, RuntimeError, Session};
use super::tools::{self, Failure, JsResult, ToolResult, LANE_ISOLATE};
use super::{grants, unmarshal_err, PROTOCOL_VERSION, VERSION};
use crate::cli::json_line;
use crate::cli::protocol::Allow;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long a client says nothing before its session is taken to be waiting.
const QUIET: Duration = Duration::from_millis(250);

pub struct Options {
    pub rtd_path: String,
    pub cwd: String,
    pub audit: String,
    pub allow_fs: Vec<String>,
    pub allow_net: Vec<String>,
    pub allow_env: Vec<String>,
    pub stateful: Option<bool>,
    /// `run_node` runs in the sandbox of the system too.
    pub sandbox: bool,
    /// A `run_js` that this runtime cannot do runs on Node, in that sandbox.
    pub fallback: bool,
}

pub struct Server {
    pub opts: Options,
    pub sess: Session,
    pub control: Arc<Control>,
    out: Option<Out>,
    /// The Python lane of the last run_python, and what it was asked to be.
    #[cfg(python_lane)]
    pub python: Option<(crate::cli::py::lane::Options, crate::cli::py::lane::Lane)>,
}

/// The client's end. The reading thread answers `ping` on it while a call runs,
/// so a line is written whole, under the lock.
type Out = Arc<Mutex<Box<dyn Write + Send>>>;

fn write_line(out: &Out, line: String) {
    let mut b = line.into_bytes();
    b.push(b'\n');
    let mut o = out.lock().unwrap_or_else(|e| e.into_inner());
    let _ = o.write_all(&b);
    let _ = o.flush();
}

/// What the reading thread hands the serving one.
enum Input {
    Line(String),
    End(Option<String>),
}

/// Reads the client for the life of the session. A call blocks the thread that
/// serves it, so the two messages that matter while one runs are taken here:
/// `ping`, answered at once, and `notifications/cancelled`.
fn read_client<R: BufRead>(mut input: R, out: Out, control: Arc<Control>, tx: mpsc::Sender<Input>) {
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let r = input.read_until(b'\n', &mut buf);
        let t = String::from_utf8_lossy(&buf).trim().to_string();
        if !t.is_empty() && !taken_beside(&t, &out, &control) && tx.send(Input::Line(t)).is_err() {
            return;
        }
        let end = match r {
            Ok(0) => None,
            Ok(_) => continue,
            Err(e) => Some(e.to_string()),
        };
        let _ = tx.send(Input::End(end));
        return;
    }
}

/// Whether the line was dealt with here. One that does not parse is not: the
/// serving thread is the one that answers it.
fn taken_beside(line: &str, out: &Out, control: &Control) -> bool {
    let Ok(m) = serde_json::from_str::<RpcIn>(line) else { return false };
    let id = m.id.as_deref().filter(|r| r.get() != "null");
    match (m.method.as_str(), id) {
        ("ping", Some(id)) => {
            write_line(out, json_line(&RpcOut { jsonrpc: "2.0", id: Some(id), result: Some(json!({})), error: None }));
            true
        }
        ("notifications/cancelled", _) => {
            #[derive(Deserialize)]
            struct P {
                #[serde(rename = "requestId")]
                id: Box<RawValue>,
            }
            if let Some(p) = m.params.as_deref().and_then(|p| serde_json::from_str::<P>(p.get()).ok()) {
                control.cancel(p.id.get());
            }
            true
        }
        ("tools/call", Some(id)) => {
            control.queue(id.get());
            false
        }
        _ => false,
    }
}

#[derive(Deserialize)]
struct RpcIn {
    #[serde(default)]
    id: Option<Box<RawValue>>,
    #[serde(default)]
    method: String,
    #[serde(default)]
    params: Option<Box<RawValue>>,
}

#[derive(Serialize)]
struct RpcErr<'a> {
    code: i64,
    message: &'a str,
}

#[derive(Serialize)]
struct RpcOut<'a, T: Serialize> {
    jsonrpc: &'static str,
    id: Option<&'a RawValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<RpcErr<'a>>,
}

impl Server {
    pub fn new(mut opts: Options) -> Server {
        let root = if opts.cwd.is_empty() { crate::cli::getwd() } else { opts.cwd.clone() };
        opts.allow_fs = grants::fs_ceiling(&root, &opts.allow_fs);
        let control = Arc::new(Control::default());
        let sess = Session::new(
            opts.rtd_path.clone(),
            opts.cwd.clone(),
            opts.audit.clone(),
            Allow { fs: opts.allow_fs.clone(), net: opts.allow_net.clone(), env: opts.allow_env.clone(), run: vec![], native: vec![] },
            opts.stateful,
            control.clone(),
        );
        Server {
            opts,
            sess,
            control,
            out: None,
            #[cfg(python_lane)]
            python: None,
        }
    }

    pub fn serve(&mut self, input: impl BufRead + Send + 'static, out: impl Write + Send + 'static) -> Result<(), String> {
        let out: Out = Arc::new(Mutex::new(Box::new(out)));
        self.out = Some(out.clone());
        self.sess.start_ahead();
        let (tx, rx) = mpsc::channel();
        let control = self.control.clone();
        std::thread::spawn(move || read_client(input, out, control, tx));
        // The first quiet moment is the client's own start being over; what this
        // process needed for it is given back while the agent thinks.
        let mut quiet = Some(QUIET);
        let end = loop {
            let input = match quiet {
                Some(d) => rx.recv_timeout(d),
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match input {
                Ok(Input::Line(t)) => self.handle(&t),
                Ok(Input::End(e)) => break e,
                Err(RecvTimeoutError::Timeout) => {
                    quiet = None;
                    self.sess.settle_in();
                    crate::ahead::rest();
                }
                Err(RecvTimeoutError::Disconnected) => break None,
            }
        };
        self.sess.close();
        match end {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn write(&mut self, line: String) {
        if let Some(o) = &self.out {
            write_line(o, line);
        }
    }

    fn reply<T: Serialize>(&mut self, id: Option<&RawValue>, result: T) {
        let result = super::sorted(serde_json::to_value(result).unwrap_or(Value::Null));
        let line = json_line(&RpcOut { jsonrpc: "2.0", id, result: Some(result), error: None });
        self.write(line);
    }

    fn reply_err(&mut self, id: Option<&RawValue>, code: i64, msg: &str) {
        let line = json_line(&RpcOut::<Value> { jsonrpc: "2.0", id, result: None, error: Some(RpcErr { code, message: msg }) });
        self.write(line);
    }

    fn handle(&mut self, line: &str) {
        let input: RpcIn = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                self.reply_err(None, -32700, &format!("parse error: {e}"));
                return;
            }
        };
        let id = input.id.as_deref().filter(|r| r.get() != "null");
        let notification = id.is_none();
        match input.method.as_str() {
            "initialize" => {
                let r = initialize(input.params.as_deref());
                self.reply(id, r);
            }
            "notifications/initialized" | "initialized" => {}
            "tools/list" => self.reply(id, json!({"tools": tools::tools_list(self.opts.sandbox)})),
            "tools/call" => {
                if let Some(raw) = id {
                    // Cancelled while it waited its turn: it never runs, and
                    // nobody is listening for an answer.
                    if self.control.begin(raw.get()) {
                        self.tools_call(id, input.params.as_deref());
                        self.control.end();
                    }
                }
            }
            "" => {
                if !notification {
                    self.reply_err(id, -32600, "invalid request: no method");
                }
            }
            m => {
                if !notification {
                    self.reply_err(id, -32601, &format!("method not found: {m}"));
                }
            }
        }
    }

    fn reply_text(&mut self, id: Option<&RawValue>, text: String, is_error: bool) {
        // The client that cancelled a call has stopped waiting for it, and the
        // protocol asks for no answer.
        if self.control.end() {
            return;
        }
        self.reply(id, json!({"content": [{"type": "text", "text": text}], "isError": is_error}));
    }

    fn tools_call(&mut self, id: Option<&RawValue>, params: Option<&RawValue>) {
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
                self.reply_err(id, -32602, &format!("invalid params: {}", unmarshal_err(raw, e)));
                return;
            }
        };
        let args = p.arguments.as_deref().map(|a| a.get()).filter(|a| *a != "null");
        if p.name != tools::RUN_JS {
            if !tools::known_tool(&p.name) {
                self.reply_err(id, -32602, &format!("unknown tool: {}", p.name));
                return;
            }
            self.tools_call_other(id, &p.name, args);
            return;
        }
        #[derive(Deserialize, Default)]
        struct A {
            #[serde(default)]
            entry: String,
            #[serde(default, deserialize_with = "crate::cli::bundle::null_default")]
            args: Vec<String>,
            #[serde(default)]
            timeout_ms: i64,
            #[serde(default)]
            max_heap_mb: i64,
            #[serde(default)]
            max_rss_mb: i64,
            #[serde(default)]
            max_output_bytes: i64,
            #[serde(default, deserialize_with = "crate::cli::bundle::null_default")]
            allow_fs: Vec<String>,
            #[serde(default, deserialize_with = "crate::cli::bundle::null_default")]
            allow_net: Vec<String>,
            #[serde(default, deserialize_with = "crate::cli::bundle::null_default")]
            allow_env: Vec<String>,
            #[serde(default)]
            cwd: String,
        }
        let a: A = match args {
            None => A::default(),
            Some(s) => match serde_json::from_str(s) {
                Ok(a) => a,
                Err(e) => {
                    self.reply_err(id, -32602, &format!("invalid arguments: {}", super::go_decode_err(&e)));
                    return;
                }
            },
        };
        let res = self.sess.run(Call {
            entry: a.entry,
            args: a.args,
            timeout_ms: a.timeout_ms,
            max_heap_mb: a.max_heap_mb,
            max_rss_mb: a.max_rss_mb,
            max_output_bytes: a.max_output_bytes,
            allow_fs: a.allow_fs,
            allow_net: a.allow_net,
            allow_env: a.allow_env,
            cwd: a.cwd,
        });
        let (res, is_error) = match res {
            Ok((r, Some(ran))) => (self.or_on_node(r, &ran), false),
            Ok((r, None)) => (r, false),
            Err(RuntimeError { code, message }) => (
                JsResult {
                    ok: false,
                    ms: 0,
                    runtime: crate::cli::runtime_tag(),
                    stdout: String::new(),
                    stderr: String::new(),
                    failure: Some(Failure { code, message, ..Default::default() }.judged()),
                    lane: String::new(),
                    fallback: None,
                },
                true,
            ),
        };
        self.reply_text(id, json_line(&res), is_error);
    }

    fn tools_call_other(&mut self, id: Option<&RawValue>, name: &str, args: Option<&str>) {
        fn decode<T: serde::de::DeserializeOwned + Default>(args: Option<&str>) -> Result<T, String> {
            match args {
                None => Ok(T::default()),
                Some(s) => serde_json::from_str(s).map_err(|e| super::go_decode_err(&e)),
            }
        }
        let mut res: ToolResult = match name {
            tools::RUN_TESTS => match decode(args) {
                Ok(a) => self.run_tests(a),
                Err(e) => return self.reply_err(id, -32602, &format!("invalid arguments: {e}")),
            },
            tools::RUN_BUILD => match decode(args) {
                Ok(a) => self.run_build(a),
                Err(e) => return self.reply_err(id, -32602, &format!("invalid arguments: {e}")),
            },
            tools::RUN_PYTHON => match decode(args) {
                Ok(a) => {
                    let r = self.run_python(a);
                    return self.reply_text(id, json_line(&r), false);
                }
                Err(e) => return self.reply_err(id, -32602, &format!("invalid arguments: {e}")),
            },
            tools::RUN_NODE => match decode(args) {
                Ok(a) => self.run_node(a),
                Err(e) => return self.reply_err(id, -32602, &format!("invalid arguments: {e}")),
            },
            _ => return self.reply_err(id, -32602, &format!("unknown tool: {name}")),
        };
        let _ = LANE_ISOLATE;
        res.failure = res.failure.map(Failure::judged);
        self.reply_text(id, json_line(&res), false);
    }
}

fn initialize(params: Option<&RawValue>) -> Value {
    let mut version = PROTOCOL_VERSION.to_string();
    if let Some(p) = params {
        if let Ok(v) = serde_json::from_str::<Value>(p.get()) {
            if let Some(s) = v.get("protocolVersion").and_then(|s| s.as_str()).filter(|s| !s.is_empty()) {
                version = s.to_string();
            }
        }
    }
    json!({
        "protocolVersion": version,
        "capabilities": {"tools": {}},
        "serverInfo": {"name": "aetox-rt", "version": VERSION},
    })
}
