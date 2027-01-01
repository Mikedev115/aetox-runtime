//! `aetox-rt mcp`: an MCP server over stdio (run_js, run_tests, run_build,
//! run_node), or, with a config, a supervisor in front of other MCP servers.

mod clip;
mod control;
mod digest;
mod elsewhere;
mod grants;
mod server;
mod session;
mod supervisor;
mod tools;

use super::flag::FlagSet;
use super::{failf, path_string};

pub const VERSION: &str = "0.4.6";
pub const PROTOCOL_VERSION: &str = "2024-11-05";

pub fn describe() -> String {
    format!("mcp: run_js, run_tests, run_build, run_node, run_python over stdio ({PROTOCOL_VERSION})")
}

pub fn cmd_mcp(args: &[String]) -> i32 {
    // `--stateful` / `--no-stateful` alone are the host's session default, not
    // this flag set's: they become `AETOX_STATEFUL`, which the host reads too.
    // A session is the workload a kept realm is for, so it is on unless the
    // caller said otherwise; `AETOX_STATEFUL` set by the caller wins.
    let mut stateful_word: Option<&str> = None;
    let args: Vec<String> = args
        .iter()
        .filter(|a| match a.as_str() {
            "--stateful" => {
                stateful_word = Some("1");
                false
            }
            "--no-stateful" => {
                stateful_word = Some("0");
                false
            }
            _ => true,
        })
        .cloned()
        .collect();
    if std::env::var_os("AETOX_STATEFUL").is_none() {
        std::env::set_var("AETOX_STATEFUL", stateful_word.unwrap_or("1"));
    }
    let args = &args[..];
    let mut fs = FlagSet::new();
    fs.string("cwd", "");
    fs.string("audit", "");
    fs.list("allow-fs");
    fs.list("allow-net");
    fs.list("allow-env");
    fs.string("config", "");
    fs.bool("stateful", true);
    fs.bool("clean", false);
    fs.bool("sandbox", false);
    fs.string("fallback", "node");
    if let Err(e) = fs.parse(args) {
        failf(format!("mcp: {e}"));
        return 2;
    }
    if let Some(a) = fs.args().first() {
        failf(format!("mcp: unexpected argument {}", super::go_quote(a)));
        return 2;
    }
    let sandbox = fs.get_bool("sandbox") || std::env::var(super::confine::ENV).is_ok_and(|v| v == "1");
    let fallback = match fs.get_str("fallback").as_str() {
        "node" => true,
        "off" => false,
        v => {
            failf(format!("mcp: --fallback={v}: want node or off"));
            return 2;
        }
    };
    let stateful = fs.get_bool("stateful");
    let clean = fs.get_bool("clean");
    let stateful_set = fs.visited("stateful");
    let mut keep_realm = stateful;
    if clean && stateful_set && stateful {
        failf("mcp: --clean and --stateful=true ask for opposite things");
        return 2;
    }
    if !stateful_set && clean {
        keep_realm = false;
    }
    if !stateful_set && !clean {
        if let Ok(v) = std::env::var("AETOX_STATEFUL") {
            keep_realm = stateful_from_env(&v);
        }
    }
    let mut wd = super::getwd();
    let cwd = fs.get_str("cwd");
    if !cwd.is_empty() {
        let abs = super::abs_string(&cwd);
        if !std::fs::metadata(&abs).map(|m| m.is_dir()).unwrap_or(false) {
            failf(format!("mcp: --cwd={cwd} is not a directory"));
            return 2;
        }
        wd = abs;
    }
    let mut cfg_path = fs.get_str("config");
    if cfg_path.is_empty() && std::fs::metadata("aetox-mcp.json").map(|m| !m.is_dir()).unwrap_or(false) {
        cfg_path = "aetox-mcp.json".into();
    }
    let mut audit = fs.get_str("audit");
    if !audit.is_empty() {
        audit = super::abs_string(&audit);
    }
    if !cfg_path.is_empty() {
        return supervisor::run(&cfg_path, &audit);
    }
    let rtd = match super::rtd::discover() {
        Ok(p) => path_string(&p),
        Err(e) => {
            failf(format!("mcp: {e}"));
            return 2;
        }
    };
    let realm = if keep_realm { "one realm kept for the session" } else { "a new isolate per call (--clean)" };
    eprintln!("aetox-rt: {}; project root {}; {}", describe(), wd, realm);
    let mut srv = server::Server::new(server::Options {
        rtd_path: rtd,
        cwd: wd,
        audit,
        allow_fs: fs.get_list("allow-fs"),
        allow_net: fs.get_list("allow-net"),
        allow_env: fs.get_list("allow-env"),
        stateful: Some(keep_realm),
        sandbox,
        fallback,
    });
    if let Err(e) = srv.serve(std::io::BufReader::new(std::io::stdin()), crate::out::stdout()) {
        failf(format!("mcp: {e}"));
        return 2;
    }
    0
}

fn stateful_from_env(v: &str) -> bool {
    !matches!(v.trim().to_lowercase().as_str(), "0" | "false" | "off" | "no")
}

/// encoding/json's Compact: whitespace outside strings dropped, the rest kept
/// byte for byte (key order included).
pub fn compact_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_str = false;
    let mut esc = false;
    for c in s.chars() {
        if in_str {
            out.push(c);
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            ' ' | '\t' | '\n' | '\r' => {}
            '"' => {
                in_str = true;
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

/// Go's time.Duration String for whole milliseconds.
pub fn go_duration(ms: i64) -> String {
    if ms == 0 {
        return "0s".into();
    }
    let neg = ms < 0;
    let ms = ms.unsigned_abs();
    let mut s = if ms < 1000 {
        format!("{ms}ms")
    } else {
        let secs = ms / 1000;
        let frac = ms % 1000;
        let mut sec_part = format!("{}", secs % 60);
        if frac > 0 {
            let mut f = format!("{frac:03}");
            while f.ends_with('0') {
                f.pop();
            }
            sec_part = format!("{sec_part}.{f}");
        }
        let mins = secs / 60;
        if mins == 0 {
            format!("{sec_part}s")
        } else if mins < 60 {
            format!("{mins}m{sec_part}s")
        } else {
            format!("{}h{}m{sec_part}s", mins / 60, mins % 60)
        }
    };
    if neg {
        s.insert(0, '-');
    }
    s
}

/// What `json.Unmarshal` of an empty body says.
pub fn unmarshal_err(raw: Option<&str>, e: serde_json::Error) -> String {
    if raw.map(|r| r.trim().is_empty()).unwrap_or(true) {
        return "unexpected end of JSON input".into();
    }
    e.to_string()
}

/// A value with every object's keys in sorted order, as encoding/json writes
/// a map.
pub fn sorted(v: serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match v {
        Value::Object(m) => {
            let mut kv: Vec<(String, Value)> = m.into_iter().collect();
            kv.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(kv.into_iter().map(|(k, v)| (k, sorted(v))).collect())
        }
        Value::Array(a) => Value::Array(a.into_iter().map(sorted).collect()),
        other => other,
    }
}

/// serde's decode error in encoding/json's words where the two meet.
pub fn go_decode_err(e: &serde_json::Error) -> String {
    let s = e.to_string();
    if let Some(rest) = s.strip_prefix("unknown field `") {
        if let Some(name) = rest.split('`').next() {
            return format!("json: unknown field {}", crate::cli::go_quote(name));
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(go_duration(5000), "5s");
        assert_eq!(go_duration(1500), "1.5s");
        assert_eq!(go_duration(60000), "1m0s");
        assert_eq!(go_duration(200), "200ms");
        assert_eq!(go_duration(3_600_000), "1h0m0s");
    }

    #[test]
    fn compact() {
        assert_eq!(compact_json("{ \"a\" : [1, 2],\n \"b c\":\"x y\" }"), "{\"a\":[1,2],\"b c\":\"x y\"}");
    }
}
