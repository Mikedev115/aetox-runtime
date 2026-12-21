//! `aetox-rt build <dir>`: the project's pages bundled into `--out`.

use super::flag::FlagSet;
use super::{bundle, failf, json_line, println_line, PROTOCOL_V};

pub fn cmd_build(args: &[String]) -> i32 {
    let mut fs = FlagSet::new();
    fs.string("out", "dist");
    fs.bool("minify", false);
    fs.string("store", "");
    if let Err(e) = fs.parse(args) {
        failf(format!("build: {}", e));
        return 2;
    }
    if fs.args().len() != 1 {
        failf("build: want exactly one <dir>");
        return 2;
    }
    let rtd = super::rtd::discover().map(|p| super::path_string(&p)).unwrap_or_default();
    let res = bundle::build(&bundle::Options {
        root: fs.args()[0].clone(),
        out_dir: fs.get_str("out"),
        minify: fs.get_bool("minify"),
        rtd,
        store: fs.get_str("store"),
        cache: None,
        service: None,
    });
    let res = match res {
        Ok(r) => r,
        Err(e) => {
            failf(format!("build: {}", e));
            return 1;
        }
    };
    #[derive(serde::Serialize)]
    struct Out<'a> {
        v: i64,
        ev: &'a str,
        file: &'a str,
    }
    for f in &res.files {
        println_line(&json_line(&Out { v: PROTOCOL_V, ev: "out", file: f }));
    }
    #[derive(serde::Serialize)]
    struct Done<'a> {
        v: i64,
        ev: &'a str,
        ok: bool,
        files: usize,
        ms: i64,
    }
    println_line(&json_line(&Done { v: PROTOCOL_V, ev: "build.result", ok: true, files: res.files.len(), ms: res.ms }));
    0
}
