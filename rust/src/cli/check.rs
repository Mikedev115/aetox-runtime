//! `check`: the project's own TypeScript compiler over the project, run as an
//! ordinary job — JavaScript from the store, reading the project through the fs
//! grant. Exit 1 when the compiler found an error, 0 when none, 2 when the check
//! could not run at all.

use super::flag::FlagSet;
use super::protocol::Event;
use super::runner::{Options, Runner};
use super::{failf, json_line, println_line};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const DRIVER: &str = r#"import ts from 'typescript'

const cfgPath = process.argv[process.argv.length - 1]
const read = (p) => ts.sys.readFile(p)
const cfg = ts.readConfigFile(cfgPath, read)
if (cfg.error) {
  console.log(JSON.stringify({ errors: 1, first: [ts.flattenDiagnosticMessageText(cfg.error.messageText, ' ')] }))
} else {
  const parsed = ts.parseJsonConfigFileContent(cfg.config, ts.sys, process.cwd())
  const program = ts.createProgram(parsed.fileNames, parsed.options)
  const diags = ts.getPreEmitDiagnostics(program)
  const first = diags.slice(0, 30).map((d) => {
    const where = d.file ? d.file.fileName + ':' + (d.file.getLineAndCharacterOfPosition(d.start).line + 1) : ''
    return (where ? where + ' ' : '') + ts.flattenDiagnosticMessageText(d.messageText, ' ')
  })
  console.log(JSON.stringify({ errors: diags.length, files: parsed.fileNames.length, first: first }))
}
"#;

#[derive(serde::Deserialize, Default)]
pub struct CheckResult {
    #[serde(default)]
    pub errors: i64,
    #[serde(default)]
    pub files: i64,
    #[serde(default)]
    pub first: Option<Vec<String>>,
}

pub fn run_check(rtd: std::path::PathBuf, root: &str, config: &str, timeout: Duration) -> Result<CheckResult, String> {
    let timeout = if timeout.is_zero() { Duration::from_secs(300) } else { timeout };
    let tmp = super::join(&[root, ".aetox-rt", "tmp", "check"]);
    std::fs::create_dir_all(&tmp).map_err(|e| super::io_err_op("mkdir", std::path::Path::new(&tmp), &e))?;
    let drv = super::join(&[&tmp, "tscheck.mjs"]);
    std::fs::write(&drv, DRIVER).map_err(|e| super::io_err(std::path::Path::new(&drv), e))?;
    let mut cfg = if config.is_empty() {
        super::join(&[root, "tsconfig.json"])
    } else {
        config.to_string()
    };
    if !std::path::Path::new(&cfg).is_absolute() {
        cfg = super::join(&[root, &cfg]);
    }
    if std::fs::metadata(&cfg).is_err() {
        return Err(format!("no tsconfig at {}", cfg));
    }
    let out: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = out.clone();
    let mut rn = Runner::new(Options {
        rtd_path: rtd,
        cwd: root.to_string(),
        timeout,
        heap_mb: 1024,
        allow_fs: vec![root.to_string()],
        allow_env: vec!["PATH".into()],
        on_event: Some(Arc::new(move |line: &str| {
            if let Some(ev) = Event::parse(line) {
                if ev.ev == "out" {
                    sink.lock().unwrap().push(ev.text);
                }
            }
        })),
        ..Default::default()
    });
    let term = rn.job(&drv, &[cfg]);
    rn.close();
    match term.ev.as_str() {
        "job.result" => {}
        "job.error" => return Err(format!("typescript: {}", term.message)),
        "job.killed" => {
            return Err(format!(
                "typescript: killed ({}) — a project this size may need a longer --timeout",
                term.reason
            ))
        }
        _ => return Err(format!("typescript: {}", term.internal)),
    }
    let out = out.lock().unwrap();
    let Some(last) = out.last() else {
        return Err("typescript: the compiler printed no result".into());
    };
    serde_json::from_str(last).map_err(|e| format!("typescript result: {}", e))
}

pub fn cmd_check(args: &[String]) -> i32 {
    let mut fs = FlagSet::new();
    fs.string("project", "tsconfig.json");
    fs.string("timeout", "300s");
    if let Err(e) = fs.parse(args) {
        failf(format!("check: {}", e));
        return 2;
    }
    if fs.args().len() != 1 {
        failf("check: want exactly one <dir>");
        return 2;
    }
    let d = match super::units::duration(&fs.get_str("timeout")) {
        Ok(d) => d,
        Err(e) => {
            failf(format!("check: {}", e));
            return 2;
        }
    };
    let rtd = match super::rtd::discover() {
        Ok(p) => p,
        Err(e) => {
            failf(e);
            return 2;
        }
    };
    let root = fs.args()[0].clone();
    let res = match run_check(rtd, &root, &fs.get_str("project"), d) {
        Ok(r) => r,
        Err(e) => {
            failf(format!("check: {}", e));
            return 2;
        }
    };
    #[derive(serde::Serialize)]
    struct L {
        v: i64,
        ev: &'static str,
        ok: bool,
        errors: i64,
        files: i64,
        #[serde(skip_serializing_if = "Option::is_none")]
        first: Option<Vec<String>>,
        runtime: String,
    }
    let first = res.first.filter(|f| !f.is_empty());
    println_line(&json_line(&L {
        v: super::PROTOCOL_V,
        ev: "check",
        ok: res.errors == 0,
        errors: res.errors,
        files: res.files,
        first,
        runtime: super::runtime_tag(),
    }));
    if res.errors > 0 {
        1
    } else {
        0
    }
}
