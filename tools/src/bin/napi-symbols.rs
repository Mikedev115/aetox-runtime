//! napi-symbols turns Node's own N-API headers into the list of symbols this
//! runtime has to export, so the surface is read from the source that owns it
//! instead of typed out by hand.
//!
//! The headers are vendored in rust/napi/include (the same tag as the node this
//! project measures against). `-check` fails when the checked-in list no longer
//! matches them, which is the only way the list can be trusted later.
//!
//!     cargo run -p aetox-dev-tools --bin napi-symbols            # write
//!     cargo run -p aetox-dev-tools --bin napi-symbols -- -check  # compare

use aetox_dev_tools::Flags;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;

/// Node 22.14.0+ carries N-API 10 (node n-api version matrix).
const NAPI_VERSION: i64 = 10;

#[derive(Serialize, Clone, PartialEq, Debug)]
struct Symbol {
    name: String,
    version: i64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    experimental: bool,
    header: String,
}

#[derive(Serialize, PartialEq, Debug)]
struct Symbols {
    source: String,
    #[serde(rename = "napiVersion")]
    napi_version: i64,
    count: usize,
    symbols: Vec<Symbol>,
}

struct Guard {
    experimental: bool,
    prev_version: i64,
    prev_exp: bool,
}

fn fail(msg: String) -> ! {
    eprintln!("napi-symbols: {msg}");
    std::process::exit(1);
}

fn collect(dir: &Path) -> Result<Symbols, String> {
    let mut seen: BTreeMap<String, Symbol> = BTreeMap::new();
    for name in ["js_native_api.h", "node_api.h"] {
        let p = dir.join(name);
        let text = std::fs::read_to_string(&p).map_err(|e| format!("open {}: {e}", p.display()))?;
        for s in parse(&text, name) {
            if seen.get(&s.name).is_some_and(|old| old.version >= s.version) {
                continue;
            }
            seen.insert(s.name.clone(), s);
        }
    }
    let list: Vec<Symbol> = seen.into_values().filter(|s| s.version <= NAPI_VERSION).collect();
    Ok(Symbols {
        source: "nodejs/node v22.23.2 src/js_native_api.h + src/node_api.h".into(),
        napi_version: NAPI_VERSION,
        count: list.len(),
        symbols: list,
    })
}

/// Walks one header, carrying the `#if NAPI_VERSION >= n` and `#ifdef
/// NAPI_EXPERIMENTAL` guards so each symbol knows the version it needs. The
/// two-line form `NAPI_EXTERN napi_status NAPI_CDECL` / `napi_foo(` is why a
/// declaration is accumulated until its first `(`.
fn parse(text: &str, header: &str) -> Vec<Symbol> {
    let mut version = 1;
    let mut experimental = false;
    let mut stack: Vec<Guard> = Vec::new();
    let mut buf = String::new();
    let mut in_decl = false;
    let mut out = Vec::new();
    for line in text.split('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with("#if") {
            let mut g = Guard { experimental: false, prev_version: version, prev_exp: experimental };
            if trimmed.starts_with("#ifdef NAPI_EXPERIMENTAL") {
                g.experimental = true;
                experimental = true;
            } else if let Some(rest) = trimmed.strip_prefix("#if NAPI_VERSION >=") {
                let digits: String = rest.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
                if let Ok(n) = digits.parse::<i64>() {
                    version = version.max(n);
                }
            }
            stack.push(g);
        } else if trimmed.starts_with("#else") {
            if let Some(top) = stack.last() {
                version = top.prev_version;
                experimental = top.prev_exp;
                if top.experimental {
                    experimental = false;
                }
            }
        } else if trimmed.starts_with("#endif") {
            if let Some(top) = stack.pop() {
                version = top.prev_version;
                experimental = top.prev_exp;
            }
        }
        if !in_decl {
            if !trimmed.contains("NAPI_EXTERN") || trimmed.starts_with("#define") {
                continue;
            }
            in_decl = true;
            buf.clear();
        }
        buf.push_str(line);
        buf.push(' ');
        if let Some(i) = buf.find('(') {
            if let Some(name) = buf[..i].split_whitespace().last() {
                if name.starts_with("napi_") || name.starts_with("node_api_") {
                    out.push(Symbol { name: name.into(), version, experimental, header: header.into() });
                }
            }
            in_decl = false;
        }
    }
    out
}

/// encoding/json's MarshalIndent with two spaces, which is how the list was
/// first written: `<` `>` `&` escaped.
fn render(s: &Symbols) -> String {
    let mut out = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(&mut out, serde_json::ser::PrettyFormatter::with_indent(b"  "));
    s.serialize(&mut ser).expect("serialize");
    let mut text = String::from_utf8(out).expect("utf8");
    text = text.replace('<', "\\u003c").replace('>', "\\u003e").replace('&', "\\u0026");
    text.push('\n');
    text
}

fn main() {
    let f = Flags::parse(std::env::args().skip(1), &["check"], &["dir", "out"]).unwrap_or_else(|e| fail(e));
    let dir = f.str("dir", "rust/napi/include");
    let out = f.str("out", "rust/napi/symbols.json");
    let got = collect(Path::new(&dir)).unwrap_or_else(|e| fail(e));
    let blob = render(&got);
    if f.bool("check") {
        let old = std::fs::read_to_string(&out).unwrap_or_else(|e| fail(format!("{out}: {e} (run the generator to create it)")));
        if old != blob {
            fail(format!("{out} has drifted from {dir} — regenerate it"));
        }
        println!("napi symbols: {}, in sync with {dir}", got.count);
        return;
    }
    if let Some(parent) = Path::new(&out).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(&out, blob).unwrap_or_else(|e| fail(format!("write {out}: {e}")));
    println!("napi symbols: {} written to {out}", got.count);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list in the repo is the contract every later step codes against. If
    /// it stops matching the vendored headers, either the headers moved or
    /// someone edited the JSON by hand; both are worth failing a build over.
    #[test]
    fn symbols_match_headers() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let want = collect(&root.join("rust/napi/include")).unwrap();
        let have = std::fs::read_to_string(root.join("rust/napi/symbols.json")).unwrap();
        assert_eq!(
            have.replace("\r\n", "\n"),
            render(&want),
            "symbols.json has drifted from the vendored headers — run `cargo run -p aetox-dev-tools --bin napi-symbols`"
        );
    }
}
