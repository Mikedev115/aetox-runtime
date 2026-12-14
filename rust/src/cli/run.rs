//! `run` driven from outside the job: the shape `run` takes when something has
//! to watch the host from another process — `--max-rss` (no process can watch
//! its own resident set after the fact) and `--watch` (a fresh host per run).
//! A plain `run` is the front door's own in-process job (main.rs `run_cli`).

use super::flag::{Cov, FlagSet};
use super::runner::{Options, Runner, Terminal};
use super::{failf, println_line, units};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// What `run`, `test` and `-e/-p` all take.
#[derive(Clone, Default)]
pub struct Common {
    pub deterministic: bool,
    pub timeout: Duration,
    pub heap_mb: i64,
    pub max_rss_mb: i64,
    pub workers: i64,
    pub allow_fs: Vec<String>,
    pub allow_net: Vec<String>,
    pub allow_env: Vec<String>,
    pub allow_run: Vec<String>,
    pub allow_native: Vec<String>,
    pub json_out: bool,
    pub allow_all: bool,
}

impl Common {
    pub fn bind(fs: &mut FlagSet) {
        fs.bool("deterministic", false);
        fs.string("timeout", "30s");
        fs.string("max-heap", "64MB");
        fs.string("max-rss", "0");
        fs.int("workers", 4);
        fs.list("allow-fs");
        fs.list("allow-net");
        fs.list("allow-env");
        fs.list("allow-run");
        fs.list("allow-native");
        fs.bool("json", false);
        fs.bool("allow-all", false);
        fs.alias("A", "allow-all");
    }

    /// Reads what bind() declared, parsing the duration and size strings.
    pub fn finish(fs: &FlagSet) -> Result<Common, String> {
        Ok(Common {
            deterministic: fs.get_bool("deterministic"),
            timeout: units::duration(&fs.get_str("timeout"))?,
            heap_mb: units::size_mb(&fs.get_str("max-heap"))?,
            max_rss_mb: units::size_mb(&fs.get_str("max-rss"))?,
            workers: fs.get_int("workers"),
            allow_fs: fs.get_list("allow-fs"),
            allow_net: fs.get_list("allow-net"),
            allow_env: fs.get_list("allow-env"),
            allow_run: fs.get_list("allow-run"),
            allow_native: fs.get_list("allow-native"),
            json_out: fs.get_bool("json"),
            allow_all: fs.get_bool("allow-all"),
        })
    }

    /// The flag list the in-process `run` takes, built from what was parsed.
    pub fn run_args(&self) -> Vec<String> {
        let mut out = vec![
            format!("--timeout={}", units::go_duration_string(self.timeout)),
            format!("--max-heap={}MB", self.heap_mb),
        ];
        if self.deterministic {
            out.push("--deterministic".into());
        }
        if self.json_out {
            out.push("--json".into());
        }
        if self.allow_all {
            out.push("--allow-all".into());
            return out;
        }
        for (flag, list) in [
            ("--allow-fs=", &self.allow_fs),
            ("--allow-net=", &self.allow_net),
            ("--allow-env=", &self.allow_env),
            ("--allow-run=", &self.allow_run),
            ("--allow-native=", &self.allow_native),
        ] {
            for g in list {
                out.push(format!("{}{}", flag, g));
            }
        }
        out
    }

    pub fn options(&self, rtd: PathBuf, cwd: String) -> Options {
        Options {
            rtd_path: rtd,
            cwd,
            timeout: self.timeout,
            heap_mb: self.heap_mb,
            max_rss_mb: self.max_rss_mb,
            deterministic: self.deterministic,
            allow_fs: self.allow_fs.clone(),
            allow_net: self.allow_net.clone(),
            allow_env: self.allow_env.clone(),
            allow_run: self.allow_run.clone(),
            allow_native: self.allow_native.clone(),
            workers: self.workers.max(0) as usize,
            ..Default::default()
        }
    }
}

pub fn cmd_run(args: &[String]) -> i32 {
    let mut fs = FlagSet::new();
    Common::bind(&mut fs);
    fs.bool("watch", false);
    fs.string("audit", "");
    fs.coverage("coverage");
    if let Err(e) = fs.parse(args) {
        failf(format!("run: {}", e));
        return 2;
    }
    let c = match Common::finish(&fs) {
        Ok(c) => c,
        Err(e) => {
            failf(format!("run: {}", e));
            return 2;
        }
    };
    let cov: Cov = fs.get_cov("coverage");
    let rest = fs.args().to_vec();
    if rest.is_empty() {
        failf("run: missing <entry>");
        return 2;
    }
    let (entry, argv) = (rest[0].clone(), rest[1..].to_vec());
    let cwd = super::getwd();
    let rtd = match super::rtd::discover() {
        Ok(p) => p,
        Err(e) => {
            failf(e);
            return 2;
        }
    };
    if fs.get_bool("watch") {
        if cov.set {
            failf("run: --coverage cannot be combined with --watch");
            return 2;
        }
        return super::watch::watch_run(&c, &cwd, rtd, &entry, &argv);
    }
    if let Err(e) = cov.prepare() {
        failf(format!("run: --coverage: {}", e));
        return 2;
    }
    let term = exec_job(&c, &cwd, rtd, &entry, &argv, &fs.get_str("audit"));
    print_terminal(&term);
    if let Err(e) = cov.verify() {
        failf(format!("run: {}", e));
        return 2;
    }
    job_exit("run", &term)
}

/// One entry on a host of its own; every event before the terminal one goes to
/// stdout as it arrives.
pub fn exec_job(c: &Common, cwd: &str, rtd: PathBuf, entry: &str, argv: &[String], audit: &str) -> Terminal {
    let mut o = c.options(rtd, cwd.to_string());
    o.audit_path = audit.to_string();
    o.on_event = Some(Arc::new(|raw: &str| println_line(raw)));
    let mut rn = Runner::new(o);
    let term = rn.job(entry, argv);
    rn.close();
    term
}

/// The job's last line: the host's own, or the killed line built here when it
/// was this side that ended the job.
pub fn print_terminal(term: &Terminal) {
    match term.ev.as_str() {
        "job.result" | "job.error" => {
            if let Some(r) = &term.raw {
                println_line(r);
            }
        }
        "job.killed" => match &term.raw {
            Some(r) => println_line(r),
            None => println_line(&protocol_killed(1, &term.reason, term.ms)),
        },
        _ => {}
    }
}

/// 0/1 for a job that ran, 2 for one that could not be run at all.
pub fn job_exit(verb: &str, term: &Terminal) -> i32 {
    match term.ev.as_str() {
        "job.result" => {
            if term.ok {
                0
            } else {
                1
            }
        }
        "job.error" | "job.killed" => 1,
        _ => {
            failf(format!("{}: {}", verb, term.internal));
            2
        }
    }
}

/// The killed line used when this side, not the host, ended the job.
pub fn protocol_killed(id: i64, reason: &str, ms: i64) -> String {
    #[derive(serde::Serialize)]
    struct L<'a> {
        v: i64,
        ev: &'static str,
        id: i64,
        reason: &'a str,
        ms: i64,
        runtime: String,
    }
    super::json_line(&L {
        v: super::PROTOCOL_V,
        ev: "job.killed",
        id,
        reason,
        ms,
        runtime: super::runtime_tag(),
    })
}
