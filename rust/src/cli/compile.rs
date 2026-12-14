//! `aetox-rt compile <entry>`: the entry bundled as a node-platform program
//! and appended to a copy of the host as a SEA trailer.

use super::{base, bundle, dir, ext, failf, json_line, println_line, runtime_tag, PROTOCOL_V};
use std::io::Write;
use std::path::Path;
use std::time::Instant;

pub const SEA_MAGIC: &[u8] = b"AETOXSEA\x00";
const SEA_VERSION: u8 = 1;

pub fn encode_sea_payload(name: &str, d: &str, source: &[u8]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(1 + 4 + name.len() + 4 + d.len() + source.len());
    buf.push(SEA_VERSION);
    buf.extend_from_slice(&(name.len() as u32).to_le_bytes());
    buf.extend_from_slice(name.as_bytes());
    buf.extend_from_slice(&(d.len() as u32).to_le_bytes());
    buf.extend_from_slice(d.as_bytes());
    buf.extend_from_slice(source);
    buf
}

pub fn cmd_compile(args: &[String]) -> i32 {
    let (mut out, mut host, mut minify, mut entry_arg) = (String::new(), String::new(), false, String::new());
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let mut value = || -> Option<String> {
            if i + 1 >= args.len() {
                return None;
            }
            i += 1;
            Some(args[i].clone())
        };
        if a == "-o" || a == "--out" {
            match value() {
                Some(v) => out = v,
                None => {
                    failf(format!("compile: {a} wants a path"));
                    return 2;
                }
            }
        } else if a.starts_with("--out=") || a.starts_with("-o=") {
            out = a[a.find('=').unwrap() + 1..].to_string();
        } else if a == "--host" {
            match value() {
                Some(v) => host = v,
                None => {
                    failf("compile: --host wants a path");
                    return 2;
                }
            }
        } else if let Some(h) = a.strip_prefix("--host=") {
            host = h.to_string();
        } else if a == "--minify" {
            minify = true;
        } else if a == "--" {
            let rest = &args[i + 1..];
            if rest.len() != 1 || !entry_arg.is_empty() {
                failf("compile: want exactly one <entry.js|.mjs|.ts>");
                return 2;
            }
            entry_arg = rest[0].clone();
            i = args.len();
        } else if a.starts_with('-') && a != "-" {
            failf(format!("compile: flag provided but not defined: {a}"));
            return 2;
        } else {
            if !entry_arg.is_empty() {
                failf("compile: want exactly one <entry.js|.mjs|.ts>");
                return 2;
            }
            entry_arg = a.to_string();
        }
        i += 1;
    }
    if entry_arg.is_empty() {
        failf("compile: want exactly one <entry.js|.mjs|.ts>");
        return 2;
    }
    let entry = super::abs_string(&entry_arg);
    let st = match std::fs::metadata(&entry) {
        Ok(s) => s,
        Err(e) => {
            failf(format!("compile: {}", super::io_err_op("stat", Path::new(&entry), &e)));
            return 2;
        }
    };
    if st.is_dir() {
        failf(format!("compile: {entry} is a directory; name the entry file"));
        return 2;
    }
    if host.is_empty() {
        match super::rtd::discover() {
            Ok(p) => host = super::path_string(&p),
            Err(e) => {
                failf(e);
                return 2;
            }
        }
    }
    let host_abs = super::abs_string(&host);
    if !bundle::is_file(&host_abs) {
        failf(format!("compile: host binary {host_abs} is not a file"));
        return 2;
    }
    if out.is_empty() {
        let b = base(&entry);
        out = b[..b.len() - ext(&b).len()].to_string();
        if cfg!(windows) {
            out.push_str(".exe");
        }
    }
    let out_abs = super::abs_string(&out);
    if same_file(&host_abs, &out_abs) {
        failf(format!("compile: -o names the host binary itself ({out_abs}); choose another path"));
        return 2;
    }
    let start = Instant::now();
    let tmp = match super::mkdir_temp(None, "aetox-compile-*") {
        Ok(t) => t,
        Err(e) => {
            failf(format!("compile: {e}"));
            return 2;
        }
    };
    let res = (|| -> Result<(usize, u64), String> {
        let bundle_path = super::join(&[&super::path_string(&tmp), "program.mjs"]);
        bundle::entry::build_program(
            &bundle::Options {
                root: dir(&entry),
                store: dir(&entry),
                rtd: host_abs.clone(),
                minify,
                ..Default::default()
            },
            &entry,
            &bundle_path,
        )?;
        let source = std::fs::read(&bundle_path).map_err(|e| super::io_err_op("open", Path::new(&bundle_path), &e))?;
        let payload = encode_sea_payload(&base(&entry), &dir(&entry), &source);
        let n = write_sea(&host_abs, &out_abs, &payload)?;
        Ok((payload.len(), n))
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    let (plen, n) = match res {
        Ok(r) => r,
        Err(e) => {
            failf(format!("compile: {e}"));
            return 1;
        }
    };
    #[derive(serde::Serialize)]
    struct Line<'a> {
        v: i64,
        ev: &'a str,
        ok: bool,
        out: &'a str,
        entry: &'a str,
        program_bytes: usize,
        bytes: u64,
        ms: i64,
        runtime: String,
    }
    println_line(&json_line(&Line {
        v: PROTOCOL_V,
        ev: "compile.result",
        ok: true,
        out: &out_abs,
        entry: &entry,
        program_bytes: plen,
        bytes: n,
        ms: start.elapsed().as_millis() as i64,
        runtime: runtime_tag(),
    }));
    eprintln!("aetox-rt compile: {entry} -> {out_abs} ({n} bytes, program {plen} bytes)");
    0
}

fn write_sea(host: &str, out: &str, payload: &[u8]) -> Result<u64, String> {
    let mut src = std::fs::File::open(host).map_err(|e| super::io_err_op("open", Path::new(host), &e))?;
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o755);
    }
    let mut dst = opts.open(out).map_err(|e| super::io_err_op("open", Path::new(out), &e))?;
    let mut n = std::io::copy(&mut src, &mut dst).map_err(|e| e.to_string())?;
    let mut tail = Vec::with_capacity(payload.len() + 34);
    tail.extend_from_slice(SEA_MAGIC);
    tail.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    tail.extend_from_slice(payload);
    tail.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    tail.extend_from_slice(SEA_MAGIC);
    dst.write_all(&tail).map_err(|e| e.to_string())?;
    dst.sync_all().ok();
    drop(dst);
    n += tail.len() as u64;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(out, std::fs::Permissions::from_mode(0o755)).map_err(|e| super::io_err_op("chmod", Path::new(out), &e))?;
    }
    Ok(n)
}

fn same_file(a: &str, b: &str) -> bool {
    if super::clean(a) == super::clean(b) {
        return true;
    }
    let (Ok(ai), Ok(bi)) = (std::fs::metadata(a), std::fs::metadata(b)) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ai.dev() == bi.dev() && ai.ino() == bi.ino()
    }
    #[cfg(not(unix))]
    {
        let _ = (ai, bi);
        match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            (Ok(x), Ok(y)) => x == y,
            _ => false,
        }
    }
}
