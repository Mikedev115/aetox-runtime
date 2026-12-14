//! JSON-RPC 2.0 over newline-delimited stdio: initialize, ping, tools/list,
//! tools/call.

use super::session::{Call, RuntimeError, Session};
use super::tools::{self, Failure, JsResult, ToolResult, LANE_ISOLATE};
use super::{unmarshal_err, PROTOCOL_VERSION, VERSION};
use crate::cli::json_line;
use crate::cli::protocol::Allow;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{json, Value};
use std::io::{BufRead, Write};

pub struct Options {
    pub rtd_path: String,
    pub cwd: String,
    pub audit: String,
    pub allow_fs: Vec<String>,
    pub allow_net: Vec<String>,
    pub allow_env: Vec<String>,
    pub stateful: Option<bool>,
}

pub struct Server {
    pub opts: Options,
    pub sess: Session,
    out: Option<Box<dyn Write>>,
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
    pub fn new(opts: Options) -> Server {
        let sess = Session::new(
            opts.rtd_path.clone(),
            opts.cwd.clone(),
            opts.audit.clone(),
            Allow { fs: opts.allow_fs.clone(), net: opts.allow_net.clone(), env: opts.allow_env.clone(), run: vec![], native: vec![] },
            opts.stateful,
        );
        Server { opts, sess, out: None }
    }

    pub fn serve<R: BufRead>(&mut self, mut input: R, out: impl Write + 'static) -> Result<(), String> {
        self.out = Some(Box::new(out));
        let mut buf = Vec::new();
        loop {
            buf.clear();
            let r = input.read_until(b'\n', &mut buf);
            let t = String::from_utf8_lossy(&buf).trim().to_string();
            if !t.is_empty() {
                self.handle(&t);
            }
            match r {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) => {
                    self.sess.close();
                    return Err(e.to_string());
                }
            }
        }
        self.sess.close();
        Ok(())
    }

    fn write(&mut self, line: String) {
        if let Some(o) = self.out.as_mut() {
            let mut b = line.into_bytes();
            b.push(b'\n');
            let _ = o.write_all(&b);
            let _ = o.flush();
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
            "ping" => self.reply(id, json!({})),
            "tools/list" => self.reply(id, json!({"tools": tools::tools_list()})),
            "tools/call" => {
                if !notification {
                    self.tools_call(id, input.params.as_deref());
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
            allow_fs: a.allow_fs,
            allow_net: a.allow_net,
            allow_env: a.allow_env,
            cwd: a.cwd,
        });
        let (res, is_error) = match res {
            Ok(r) => (r, false),
            Err(RuntimeError { code, message }) => (
                JsResult {
                    ok: false,
                    ms: 0,
                    runtime: crate::cli::runtime_tag(),
                    stdout: String::new(),
                    stderr: String::new(),
                    failure: Some(Failure { code, message, ..Default::default() }),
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
        let res: ToolResult = match name {
            tools::RUN_TESTS => match decode(args) {
                Ok(a) => self.run_tests(a),
                Err(e) => return self.reply_err(id, -32602, &format!("invalid arguments: {e}")),
            },
            tools::RUN_BUILD => match decode(args) {
                Ok(a) => self.run_build(a),
                Err(e) => return self.reply_err(id, -32602, &format!("invalid arguments: {e}")),
            },
            tools::RUN_NODE => match decode(args) {
                Ok(a) => self.run_node(a),
                Err(e) => return self.reply_err(id, -32602, &format!("invalid arguments: {e}")),
            },
            _ => return self.reply_err(id, -32602, &format!("unknown tool: {name}")),
        };
        let _ = LANE_ISOLATE;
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
