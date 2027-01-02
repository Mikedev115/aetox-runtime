//! aetox-rtd — the V8 host. Speaks protocol v0 on stdio.

mod ahead;
mod cli;
mod codecache;
mod coverage;
mod fsops;
mod host;
mod http2;
mod inspector;
mod loader;
mod modcache;
mod module;
mod napi;
mod native;
mod netpoll;
mod nodecompat;
mod osinfo;
mod out;
mod proto;
mod resolve;
mod sea;
mod snapshot;
mod tls;
mod transform;
mod vm;
mod watchdog;
mod websocket;
mod weburl;
mod worker;
mod zlib;

use host::{Cancel, Ev};
use proto::InMsg;
use std::io::{BufRead, Write};
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::Arc;

enum Cmd {
    Start(u64, Box<proto::JobSpec>),
    Cancel(u64),
    /// `{"op":"prewarm","n":k}`: fill the isolate pool before the jobs come. With
    /// a job, for jobs like that one.
    Prewarm(usize, Option<Box<proto::JobSpec>>),
    Shutdown,
}

/// V8's own settings for this process, fixed before the platform starts
/// because V8 reads them once.
///
/// `--max-semi-space-size=1` caps the young generation at 1 MB per semi-space
/// instead of the 8 MB default. The young generation is space V8 commits
/// whether or not a job fills it, and this runtime's jobs are one file's top
/// level: the module graph is compiled into the old generation, the young one
/// only holds the objects the top level makes on the way. A host serves those
/// jobs one isolate after another (`test` makes 227 for corpus A), so the
/// difference is paid 227 times, against one process ceiling.
///
/// Measured on corpus A (verify/cost.ps1's corpus, 2 ms sampler, three runs
/// each): host peak 40-41 MB before, 38 MB after; the heaviest single file
/// (`index.js`, 250 modules, ~180 ms) 39 -> 36 MB; per-file median unchanged
/// at 4 ms and wall 3.3 s -> 2.1 s. The session rows did not regress
/// (verify/arena.ps1: T1 0.32 -> 0.31 ms, T2 0.37 -> 0.34 ms, T3a 6.60 MB,
/// T3b 66.30 MB, all unchanged), which is what says the cap costs no
/// throughput a caller waits on.
///
/// 25 Dec 2026: 16, V8's own, and no longer 1. The room is only taken by a job
/// that fills it, so the small ones above are what they were (hello 7.0 MB,
/// a session 8.1 MB, 26 test files 34 MB at 1, 4, 8 and 16). A big one paid for
/// the 1 with its time: svelte-check over 344 files 33 s against 8.5, and more
/// memory, because everything that lived through one of its thousands of
/// scavenges was moved to the old generation and collected there.
///
/// `--maglev-disable-builtin-reducers`: Maglev's inlined `Array.prototype.sort`
/// asks a comparator in another order than the builtin does, so a seeded shuffle
/// (`sort(() => rnd() - 0.5)`) changes its answer when the code around it gets
/// hot, and a run does not replay. `fixtures/engine/sort-comparator.test.mjs`
/// fails without it. Six micro benchmarks (math, push, callbacks, strings, maps,
/// sort) moved by less than their noise.
///
/// `AETOX_V8_FLAGS` (space-separated) is appended after the default so one flag
/// can be overridden for an experiment or a workload; later flags win in V8's
/// parser, and the value is part of the code-cache key (codecache.rs).
fn v8_configure() {
    let mut flags = String::from("--max-semi-space-size=16 --maglev-disable-builtin-reducers");
    if let Ok(extra) = std::env::var("AETOX_V8_FLAGS") {
        let extra = extra.trim();
        if !extra.is_empty() {
            flags.push(' ');
            flags.push_str(extra);
        }
    }
    v8::V8::set_flags_from_string(&flags);
}

/// Threads V8 may compile and collect on beside the isolate's own: node's
/// default (`--v8-pool-size=4`). V8's is one per core, each of them made at
/// startup and nearly all of them asleep for the life of a job.
const V8_THREADS: u32 = 4;

fn start_v8(t0: std::time::Instant) {
    v8_configure();
    let platform = v8::new_default_platform(V8_THREADS, false).make_shared();
    host::timing("platform", t0);
    v8::V8::initialize_platform(platform);
    v8::V8::initialize();
    host::timing("v8-init", t0);
}

fn main() {
    // --print-module <name> prints the source the host answers for a bare
    // specifier and exits before V8 is set up: the browser test page serves the
    // same shim the host does, and there is one copy of it in this binary.
    let mut argv: Vec<String> = std::env::args().collect();
    // cargo runs its wrapper as `aetox-rt RUSTC ARGS`, with no room for a verb.
    if argv.len() > 1 && std::env::var_os(cli::cargo::WRAP_ENV).is_some() {
        let stem = std::path::Path::new(&argv[1]).file_stem().map(|s| s.to_string_lossy().into_owned());
        if stem.is_some_and(|s| s == "rustc" || s == "clippy-driver") {
            std::process::exit(cli::cargo::rustc(&argv[1..]));
        }
    }
    // go runs its tools through this binary, and a long line comes in a file.
    if let Some(code) = cli::golang::long_go_tool(&argv) {
        std::process::exit(code);
    }
    // The launcher that cmake writes in front of a compiler: every argument
    // after the verb is the compiler's.
    match argv.get(1).map(String::as_str) {
        Some(cli::cc::WRAP_VERB) => std::process::exit(cli::cc::wrap(&argv[2..])),
        Some(cli::cc::HEAD_VERB) => std::process::exit(cli::cc::cmd_head(&argv[2..])),
        _ => {}
    }
    // `--inspect[=host:port]` / `--inspect-brk[=host:port]` are taken out of
    // the line here, before `run` parses its own flags, so both orders work.
    inspector::remember(inspector::take_flags(&mut argv));
    // A compiled program (`aetox-rt compile`) is this same binary with a
    // trailer: no arguments means run what it carries, through the same job
    // path `run` uses. No trailer means nothing here fires and the binary is
    // the host it always was.
    if argv.len() == 1 {
        if let Some(payload) = sea::read_payload() {
            sea::run(payload);
        }
    }
    if argv.len() == 3 && argv[1] == "--print-module" {
        let src = module::builtin_source(&argv[2]);
        if src.is_empty() {
            eprintln!("aetox-rtd: no module named {:?}", argv[2]);
            std::process::exit(2);
        }
        print!("{}", src);
        return;
    }

    // --resolve [--cjs] <specifier>...: what the module resolver answers, one
    // line per specifier, without a V8 isolate — the differential test against
    // Node (`verify/resolve-diff.ps1`) runs through it, and so does anyone
    // asking "which file would this import load".
    if argv.get(1).map(String::as_str) == Some("--resolve") {
        resolve_cli(&argv[2..]);
    }

    // The front door. Every verb is answered in this process (`cli::dispatch`):
    // `run` here, the rest in `cli`. `--host` (or the env `rtd::Host::start`
    // sets) is the protocol loop, which is what the verbs spawn for `test`,
    // `mcp` and the rest.
    let host_mode = std::env::var_os("AETOX_RTD_MODE").is_some()
        || argv.get(1).map(String::as_str) == Some("--host");
    if !host_mode {
        match argv.get(1).map(String::as_str) {
            Some("--make-snapshot") => {}
            Some("run") => run_cli(&argv[2..]),
            // `aetox-rt <file>` — node's own spelling, and Bun's "naked
            // command" (bun.com/docs/runtime: `bun index.tsx` behaves like
            // `bun run index.tsx`). A verb named here still wins over a file of
            // the same name; that is Bun's documented rule for the shorthand.
            Some(other) if !is_verb(other) && entry_like(other) => run_cli(&argv[1..]),
            Some(other) => {
                if let Some(code) = cli::dispatch(&argv[1..]) {
                    std::process::exit(code);
                }
                // `aetox-rt -A app.js`: run's flags before the entry, the
                // shorthand the `--aetox` node shim relies on.
                if other.starts_with('-') && other != "--host" {
                    run_cli(&argv[1..]);
                }
                std::process::exit(cli::unknown(other))
            }
            None => {
                eprintln!(
                    "aetox-rt: run|test|build|dev|check|fetch|version (or --host for the protocol)"
                );
                std::process::exit(2);
            }
        }
    }

    // Host-line flags for the pool: `--max-pool=N` caps `prewarm`, and
    // `--max-heap=MB` is the ceiling a prewarmed isolate is built for — a job
    // is served from the pool only when its own ceiling is that same number,
    // because V8's heap limits are fixed when the isolate is made. Read here and
    // nowhere else; `run` parses its own `--max-heap` below.
    for a in argv.iter().skip(1) {
        if let Some(v) = a.strip_prefix("--max-pool=") {
            match v.parse::<usize>() {
                Ok(n) => host::set_max_pool(n),
                Err(_) => usage_exit(&format!("--max-pool={}", v)),
            }
        }
        if let Some(v) = a.strip_prefix("--max-heap=") {
            match parse_size_mb(v) {
                Some(mb) => host::set_pool_heap(mb),
                None => usage_exit(&format!("--max-heap={}", v)),
            }
        }
        // The audit log is opened here, before the first `ready`: one fd for
        // the process, and a job that names another path cannot move it.
        if let Some(v) = a.strip_prefix("--audit=") {
            host::audit_configure(v);
        }
        // A session's default: every job that does not say otherwise keeps its
        // realm (docs/RUN-01.md §4). A job that sends `stateful: false` still
        // gets a fresh isolate, so the flag sets a default and not a policy.
        if a == "--stateful" {
            host::set_stateful_default(true);
        }
        if a == "--no-stateful" {
            host::set_stateful_default(false);
        }
        if let Some(v) = a.strip_prefix("--max-realms=") {
            match v.parse::<usize>() {
                Ok(n) => host::set_realm_cap(n),
                Err(_) => usage_exit(&format!("--max-realms={}", v)),
            }
        }
        if let Some(v) = a.strip_prefix("--stateful=") {
            match v {
                "0" | "false" | "off" | "no" => host::set_stateful_default(false),
                "1" | "true" | "on" | "yes" => host::set_stateful_default(true),
                other => usage_exit(&format!("--stateful={}", other)),
            }
        }
    }
    // `AETOX_STATEFUL` is how a CLI that cannot pass host flags — the tools
    // binary spawns the host with no arguments — orders a session. The flag
    // above wins over it because it is the more specific statement.
    if let Some(v) = std::env::var_os("AETOX_STATEFUL") {
        if argv.iter().skip(1).all(|a| !a.starts_with("--stateful") && a != "--no-stateful") {
            match v.to_str().unwrap_or("").trim() {
                "0" | "false" | "off" | "no" => host::set_stateful_default(false),
                "" => {}
                _ => host::set_stateful_default(true),
            }
        }
    }

    let t_main = std::time::Instant::now();
    start_v8(t_main);

    // --make-snapshot <path>: build the prelude's startup blob with this
    // build's own bridge and reference table, for `embedded-snapshot` to carry.
    // The creator must be the host: the blob's functions travel as external
    // references, and a blob made with a different table is a V8 fatal at
    // restore. `verify/build-windows.ps1` runs this between its two builds.
    if argv.len() == 3 && argv[1] == "--make-snapshot" {
        match crate::snapshot::create_with(
            host::prelude_resource(),
            crate::native::external_references(),
            crate::native::install_bridge,
        ) {
            Some(blob) => {
                let bytes = crate::snapshot::bytes(&blob);
                // Beside it, the system it was made on: the prelude has asked
                // for process.platform by now, and the answer is in the blob.
                // And the text it was made from. build.rs refuses another of either.
                let made_on = format!("{}-{} {}", std::env::consts::OS, std::env::consts::ARCH, env!("AETOX_PRELUDE_HASH"));
                if let Err(e) = std::fs::write(&argv[2], &bytes)
                    .and_then(|()| std::fs::write(format!("{}.target", argv[2]), made_on))
                {
                    eprintln!("aetox-rtd: write {}: {}", argv[2], e);
                    std::process::exit(2);
                }
                eprintln!("aetox-rtd: snapshot {} bytes -> {}", bytes.len(), argv[2]);
            }
            None => {
                eprintln!("aetox-rtd: V8 refused to create the snapshot");
                std::process::exit(2);
            }
        }
        return;
    }

    let (ctx_tx, ctx_rx) = mpsc::channel::<Cmd>();
    let (ev_tx, ev_rx) = mpsc::channel::<Ev>();

    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        let mut lock = stdin.lock();
        let mut line = String::new();
        loop {
            line.clear();
            match lock.read_line(&mut line) {
                Ok(0) => {
                    let _ = ctx_tx.send(Cmd::Shutdown);
                    break;
                }
                Ok(_) => {
                    let t = line.trim();
                    if t.is_empty() {
                        continue;
                    }
                    let t_parse = std::time::Instant::now();
                    let parsed = serde_json::from_str::<InMsg>(t);
                    host::timing("json-in", t_parse);
                    match parsed {
                        Ok(InMsg::JobStart { id, job, .. }) => {
                            if ctx_tx.send(Cmd::Start(id, job)).is_err() {
                                break;
                            }
                        }
                        Ok(InMsg::JobCancel { id, .. }) => {
                            if ctx_tx.send(Cmd::Cancel(id)).is_err() {
                                break;
                            }
                        }
                        Ok(InMsg::Prewarm { n, job, .. }) => {
                            if ctx_tx.send(Cmd::Prewarm(n, job)).is_err() {
                                break;
                            }
                        }
                        Ok(InMsg::Shutdown { .. }) => {
                            let _ = ctx_tx.send(Cmd::Shutdown);
                            break;
                        }
                        Err(e) => eprintln!("aetox-rtd: bad line: {}", e),
                    }
                }
                Err(_) => {
                    let _ = ctx_tx.send(Cmd::Shutdown);
                    break;
                }
            }
        }
    });

    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::with_capacity(64 * 1024, stdout.lock());
    let _ = writeln!(out, "{}", serde_json::json!({"v":0,"ev":"ready"}));
    let _ = out.flush();
    host::timing("ready", t_main);

    let mut current: Option<(u64, Arc<Cancel>)> = None;
    let mut queue: Vec<(u64, Box<proto::JobSpec>)> = Vec::new();
    let mut pending = 0usize;
    let mut shutting_down = false;

    loop {
        if shutting_down && pending == 0 && current.is_none() {
            break;
        }
        if pending == 0 && current.is_none() && !queue.is_empty() {
            let (id, spec) = queue.remove(0);
            let cancel = Cancel::new();
            let tx = ev_tx.clone();
            current = Some((id, cancel.clone()));
            pending = 1;
            let t_spawn = std::time::Instant::now();
            host::start_job(id, *spec, cancel, tx);
            host::timing("dispatch", t_spawn);
        }

        // Everything said since the last wait goes out in one write: a job's
        // start, its lines and its result are three events and one syscall.
        let _ = out.flush();
        // Wait on the channel that can move: a running job's events, or, with
        // none, the next command. Polling the command channel every 10 ms here
        // was the per-file floor itself: the result line waited for the next
        // tick, and the job behind it waited for the drain that follows
        // (docs/reports/2026-12-08-floor-accounting.md).
        let cmd = if current.is_some() {
            match ev_rx.recv_timeout(std::time::Duration::from_millis(10)) {
                Ok(Ev::Line(l)) => {
                    let _ = writeln!(out, "{}", l);
                    None
                }
                Ok(Ev::Done) => {
                    pending = 0;
                    current = None;
                    None
                }
                Err(mpsc::RecvTimeoutError::Timeout) => ctx_rx.try_recv().ok(),
                Err(mpsc::RecvTimeoutError::Disconnected) => Some(Cmd::Shutdown),
            }
        } else {
            match ctx_rx.recv() {
                Ok(c) => Some(c),
                Err(_) => Some(Cmd::Shutdown),
            }
        };

        if let Some(cmd) = cmd {
            match cmd {
                Cmd::Start(id, spec) => {
                    if current.is_some() {
                        queue.push((id, spec));
                    } else {
                        let cancel = Cancel::new();
                        let tx = ev_tx.clone();
                        current = Some((id, cancel.clone()));
                        pending = 1;
                        let t_spawn = std::time::Instant::now();
                        host::start_job(id, *spec, cancel, tx);
                        host::timing("dispatch", t_spawn);
                    }
                }
                Cmd::Prewarm(n, job) => {
                    if let Some(j) = &job {
                        host::set_pool_heap(j.limits.clone().unwrap_or_default().heap_mb);
                        if j.stateful == Some(true) {
                            host::warm_realm(j);
                        }
                    }
                    // The answer is a protocol line, not a log: the caller waits
                    // for it to know the pool is ready before it sends a job.
                    let k = host::prewarm(n);
                    let _ = writeln!(
                        out,
                        "{}",
                        serde_json::json!({"v":0,"ev":"prewarmed","n":k})
                    );
                }
                Cmd::Cancel(id) => {
                    if let Some((cur, c)) = &current {
                        if *cur == id {
                            c.cancelled.store(true, Ordering::SeqCst);
                            c.stop();
                        }
                    }
                    queue.retain(|(qid, _)| *qid != id);
                }
                Cmd::Shutdown => {
                    // The CLI owns this host's stdin, so EOF means it is gone
                    // and will never send another line. A job that never ends
                    // has to die with it: waiting for the job is how a killed
                    // gate left an aetox-rtd at 99 % CPU for 48 minutes
                    // (docs/reports/2026-12-06-job-families.md:62-67).
                    if let Some((_, c)) = &current {
                        c.cancelled.store(true, Ordering::SeqCst);
                        c.stop();
                    }
                    queue.clear();
                    shutting_down = true;
                    while let Ok(ev) = ev_rx.try_recv() {
                        match ev {
                            Ev::Line(l) => {
                                let _ = writeln!(out, "{}", l);
                            }
                            Ev::Done => {
                                pending = 0;
                                current = None;
                            }
                        }
                    }
                    if pending == 0 && current.is_none() {
                        break;
                    }
                }
            }
        }

        loop {
            match ev_rx.try_recv() {
                Ok(Ev::Line(l)) => {
                    let _ = writeln!(out, "{}", l);
                }
                Ok(Ev::Done) => {
                    pending = 0;
                    current = None;
                    break;
                }
                Err(_) => break,
            }
        }
    }

    let _ = out.flush();
    modcache::finish();
    // The report is written once every job has run: `run` starts one host and
    // `test` starts one per worker, so the numbers have to be gathered from the
    // process that measured them, not from a job.
    if let Err(e) = coverage::write_report() {
        eprintln!("aetox-rt: {}", e);
    }
    if std::env::var_os("AETOX_TIMING").is_some() {
        // `jobs` is what ran; `isolates` is what was built for them. A session
        // is one isolate serving many jobs, and a summary that printed only the
        // first number would read as a session that never ran anything.
        eprintln!(
            "timing host-summary jobs={} isolates={} job-total={:.2} ms teardown={:.2} ms",
            host::JOBRUNS.load(Ordering::SeqCst),
            host::JOBS.load(Ordering::SeqCst),
            host::JOBTOTAL_NS.load(Ordering::SeqCst) as f64 / 1e6,
            host::TEARDOWN_NS.load(Ordering::SeqCst) as f64 / 1e6,
        );
        // Where the socket time went, not where the JS time went: one line, at
        // exit, beside the summary above.
        timing_sockets();
    }
}

/// `--resolve [--cjs] <specifier>...`: one line per specifier, the answer the
/// module resolver gives for it, tab-separated — `spec<TAB>path`, or
/// `spec<TAB>!<why not>`. Each is resolved as if a file in the directory the
/// command ran in imported it, which is the question `require.resolve` and
/// `import.meta.resolve` answer from that directory. `verify/resolve-diff.ps1`
/// compares this output with Node's, specifier by specifier.
fn resolve_cli(args: &[String]) -> ! {
    let mut require = false;
    let mut specs: Vec<&str> = Vec::new();
    for a in args {
        match a.as_str() {
            "--cjs" | "--require" => require = true,
            "--esm" | "--import" => require = false,
            other => specs.push(other),
        }
    }
    if specs.is_empty() {
        eprintln!("aetox-rt: --resolve [--cjs] <specifier>...");
        std::process::exit(2);
    }
    let cwd = std::env::current_dir().unwrap_or_default();
    let store = cwd.join(".aetox-rt").join("store");
    // The importer is a file that does not exist; only its directory is read,
    // and that directory is the one the command was typed in.
    let importer = cwd.join("@aetox-resolve-probe.mjs");
    let one = |s: &str| s.replace(['\t', '\n', '\r'], " ");
    let mut code = 0;
    for spec in specs {
        if require {
            match loader::resolve_cjs(spec, &cwd, &cwd, &store) {
                Some(p) => println!("{}\t{}", spec, p.display()),
                None => {
                    code = 1;
                    println!("{}\t!cannot be resolved", spec);
                }
            }
            continue;
        }
        match loader::resolve(spec, Some(&importer), &cwd, &store) {
            Ok(loader::Resolved::Builtin(b)) => println!("{}\tbuiltin:{}", spec, b),
            Ok(loader::Resolved::File(p)) => println!("{}\t{}", spec, p.display()),
            Err(e) => {
                code = 1;
                println!("{}\t!{}", spec, one(&e));
            }
        }
    }
    std::process::exit(code);
}

fn usage_exit(msg: &str) -> ! {
    eprintln!("aetox-rt: run: {}", msg);
    std::process::exit(2);
}

fn flag_value(args: &[String], i: &mut usize, inline: Option<&str>) -> Option<String> {
    if let Some(v) = inline {
        return Some(v.to_string());
    }
    *i += 1;
    args.get(*i).cloned()
}

fn parse_duration_ms(s: &str) -> Option<u64> {
    let t = s.trim();
    let (num, unit) = if let Some(v) = t.strip_suffix("ms") {
        (v, 1.0)
    } else if let Some(v) = t.strip_suffix('s') {
        (v, 1000.0)
    } else if let Some(v) = t.strip_suffix('m') {
        (v, 60_000.0)
    } else if let Some(v) = t.strip_suffix('h') {
        (v, 3_600_000.0)
    } else {
        (t, 1000.0)
    };
    num.trim()
        .parse::<f64>()
        .ok()
        .map(|n| (n * unit).round() as u64)
}

fn parse_size_mb(s: &str) -> Option<u64> {
    let t = s.trim().to_ascii_lowercase();
    let (num, mult) = if let Some(v) = t.strip_suffix("gb") {
        (v, 1024.0)
    } else if let Some(v) = t.strip_suffix("mb") {
        (v, 1.0)
    } else if let Some(v) = t.strip_suffix("kb") {
        (v, 1.0 / 1024.0)
    } else if let Some(v) = t.strip_suffix('g') {
        (v, 1024.0)
    } else if let Some(v) = t.strip_suffix('m') {
        (v, 1.0)
    } else {
        (t.as_str(), 1.0)
    };
    num.trim()
        .parse::<f64>()
        .ok()
        .map(|n| (n * mult).round() as u64)
}

fn granted_env(names: &[String]) -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    for name in names {
        if name == "*" {
            for (k, v) in std::env::vars() {
                out.insert(k, v);
            }
            continue;
        }
        if let Ok(v) = std::env::var(name) {
            out.insert(name.clone(), v);
        }
    }
    out
}

/// Every grant at once, which is what `-A`/`--allow-all` means (Deno's own
/// words for the flag: it "grants everything and turns the sandbox off
/// entirely"). The grant check functions already answer `*`.
fn allow_all() -> proto::Allow {
    let all = || vec!["*".to_string()];
    proto::Allow {
        fs: all(),
        net: all(),
        env: all(),
        run: all(),
        native: all(),
    }
}

/// A terminal event read the way a program's own stdout/stderr expects it.
/// Raw mode has no event stream to print, so the three endings are written as
/// Node writes them: an uncaught error on stderr with its location, the kill
/// line with the reason and the time, and `process.exit(n)` as nothing at all —
/// the status is the whole answer.
fn raw_terminal(line: &str) -> Option<i32> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    match v.get("ev")?.as_str()? {
        "job.result" => {
            if !v.get("ok").and_then(|b| b.as_bool()).unwrap_or(false) {
                return Some(1);
            }
            // `process.exitCode` is the status a process that ends by itself
            // exits with, so a job that succeeded still may not be status 0.
            let asked = crate::native::PROCESS_EXIT.load(Ordering::SeqCst);
            Some(if asked > 0 { asked & 0xFF } else { 0 })
        }
        "job.error" => {
            let msg = v.get("message").and_then(|m| m.as_str()).unwrap_or("");
            let asked = crate::native::PROCESS_EXIT.load(Ordering::SeqCst);
            if asked >= 0 && msg == format!("process.exit({})", asked) {
                return Some(asked & 0xFF);
            }
            let mut text = String::new();
            if let Some(loc) = v.get("loc") {
                let file = loc.get("file").and_then(|f| f.as_str()).unwrap_or("");
                let ln = loc.get("line").and_then(|n| n.as_u64()).unwrap_or(0);
                let col = loc.get("col").and_then(|n| n.as_u64()).unwrap_or(0);
                if !file.is_empty() {
                    text.push_str(&format!("{}:{}\n", file, ln));
                }
                text.push_str(msg);
                text.push('\n');
                if !file.is_empty() && ln > 0 {
                    text.push_str(&format!("\n    at {}:{}:{}\n", file, ln, col));
                }
            } else {
                text.push_str(msg);
                text.push('\n');
            }
            host::raw_write(2, text.as_bytes());
            Some(if asked >= 0 { asked & 0xFF } else { 1 })
        }
        "job.killed" => {
            let reason = v.get("reason").and_then(|r| r.as_str()).unwrap_or("killed");
            let ms = v.get("ms").and_then(|m| m.as_u64()).unwrap_or(0);
            host::raw_write(
                2,
                format!("aetox-rt: killed ({}) after {} ms\n", reason, ms).as_bytes(),
            );
            Some(1)
        }
        _ => None,
    }
}

fn terminal_code(line: &str) -> Option<i32> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    match v.get("ev")?.as_str()? {
        "job.result" => Some(if v.get("ok").and_then(|b| b.as_bool()).unwrap_or(false) {
            0
        } else {
            1
        }),
        "job.error" | "job.killed" => Some(1),
        _ => None,
    }
}

/// `aetox-rt run` in this process: the flags `run` takes, one job, the
/// terminal event printed and its exit code kept. The RSS cap is the one thing
/// that stays in the tools binary — it watches from outside, and no process
/// can watch itself after the fact.
/// The extensions `aetox-rt <file>` recognises without asking the filesystem,
/// plus the one case an extension cannot cover: a path that exists.
fn entry_like(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    [".js", ".mjs", ".cjs", ".ts", ".mts", ".cts", ".tsx", ".jsx"]
        .iter()
        .any(|e| lower.ends_with(e))
}

/// The verbs this binary and the tools binary answer to. A verb takes
/// precedence over a file of the same name (Bun's documented rule for the
/// shorthand), so `aetox-rt test` is the test runner even if a file `test`
/// sits in the directory.
fn is_verb(s: &str) -> bool {
    matches!(
        s,
        "run"
            | "test"
            | "build"
            | "dev"
            | "check"
            | "fetch"
            | "install"
            | "compile"
            | "version"
            | "help"
            | "serve"
            | "mcp"
            | "py"
            | "go"
            | "cargo"
            | "cmake"
            | "sandbox"
            | "x"
    ) || s.starts_with('-')
}

/// The nearest `package.json` from `dir` upwards and the line its `scripts`
/// object gives for `name`: npm runs a script from the package's own directory
/// with the nearest manifest's fields in the environment.
fn find_script(dir: &std::path::Path, name: &str) -> Option<(std::path::PathBuf, String)> {
    let mut at = dir.to_path_buf();
    loop {
        let pkg = at.join("package.json");
        if let Ok(text) = std::fs::read_to_string(&pkg) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(cmd) = v.get("scripts").and_then(|s| s.get(name)) {
                    if let Some(cmd) = cmd.as_str() {
                        return Some((at, cmd.to_string()));
                    }
                }
            }
        }
        if !at.pop() {
            return None;
        }
    }
}

fn run_cli(args: &[String]) -> ! {
    let mut allow = proto::Allow::default();
    // D1: the program's bytes on fd 1/2 by default, the event stream under
    // `--json` (which is what every gate that parses a line gets).
    let mut json_out = false;
    let mut timeout_ms = 30_000u64;
    let mut heap_mb = 64u64;
    let mut max_rss_mb = 0u64;
    let mut deterministic = false;
    let mut audit: Option<String> = None;
    let mut coverage: Option<String> = None;
    let mut script_aetox = false;
    let mut watch = false;
    // What this runtime cannot run goes to Node, in the sandbox of the system.
    let mut fallback = std::env::var("AETOX_FALLBACK").is_ok_and(|v| v == "node");
    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--" {
            i += 1;
            break;
        }
        // `-A` is Deno's spelling and node has no flag here, so it is matched
        // before the long-flag scan rather than as one of them.
        if a == "-A" {
            allow = allow_all();
            i += 1;
            continue;
        }
        if !a.starts_with("--") {
            break;
        }
        let (name, inline) = match a.split_once('=') {
            Some((n, v)) => (n, Some(v)),
            None => (a, None),
        };
        match name {
            "--deterministic" => deterministic = true,
            "--watch" => watch = true,
            // D1: the JSON event stream, byte for byte what `run` printed
            // before raw output became the default.
            "--json" => json_out = true,
            // Deno's `-A`: every grant at once (docs.deno.com security page:
            // "-A (--allow-all) grants everything and turns the sandbox off
            // entirely"). For `run <script>` it also decides which runtime a
            // `node` in the script is, which is Bun's `--bun` inverted.
            "--allow-all" => allow = allow_all(),
            "--fallback" => match flag_value(args, &mut i, inline).as_deref() {
                Some("node") => fallback = true,
                Some("off") => fallback = false,
                v => usage_exit(&format!("--fallback={}: want node or off", v.unwrap_or_default())),
            },
            "--aetox" => script_aetox = true,
            // The grant audit: one JSONL line per decision, in a file the host
            // opens and holds. It is not a grant and grants nothing.
            "--audit" => audit = Some(flag_value(args, &mut i, inline).unwrap_or_default()),
            // --coverage and --coverage=DIR both name a report directory, and
            // neither takes a separate argument: `run --coverage app.js` has
            // app.js as its entry, not as the report's home.
            "--coverage" => coverage = Some(inline.unwrap_or("coverage").to_string()),
            "--workers" => {
                let _ = flag_value(args, &mut i, inline);
            }
            "--allow-fs" | "--allow-net" | "--allow-env" | "--allow-run" | "--allow-native" => {
                let v = flag_value(args, &mut i, inline).unwrap_or_default();
                let list = match name {
                    "--allow-fs" => &mut allow.fs,
                    "--allow-net" => &mut allow.net,
                    "--allow-env" => &mut allow.env,
                    "--allow-run" => &mut allow.run,
                    _ => &mut allow.native,
                };
                list.push(v);
            }
            "--timeout" => {
                let v = flag_value(args, &mut i, inline).unwrap_or_default();
                match parse_duration_ms(&v) {
                    Some(ms) => timeout_ms = ms,
                    None => usage_exit(&format!("--timeout={}", v)),
                }
            }
            "--max-heap" => {
                let v = flag_value(args, &mut i, inline).unwrap_or_default();
                match parse_size_mb(&v) {
                    Some(mb) => heap_mb = mb,
                    None => usage_exit(&format!("--max-heap={}", v)),
                }
            }
            "--max-rss" => {
                let v = flag_value(args, &mut i, inline).unwrap_or_default();
                match parse_size_mb(&v) {
                    Some(mb) => max_rss_mb = mb,
                    None => usage_exit(&format!("--max-rss={}", v)),
                }
            }
            _ => usage_exit(&format!("flag provided but not defined: {}", name)),
        }
        i += 1;
    }
    let first = match args.get(i) {
        Some(e) => e.clone(),
        None => usage_exit("want a <file.ts|.js|.mjs>, or a package.json script name"),
    };
    let argv_rest: Vec<String> = args[i + 1..].to_vec();
    // `run <script>`: a first positional that is no file but a script of the
    // nearest package.json is the project's own script — pre<name> then <name>
    // then post<name>, npm's shell, npm's PATH — and the tools binary runs it.
    // D5: `node` inside the script is real node unless `--aetox` says otherwise,
    // which is Bun's documented default with `--bun` as the override.
    if !entry_like(&first) && !std::path::Path::new(&first).is_file() {
        let here = std::env::current_dir().unwrap_or_default();
        match find_script(&here, &first) {
            Some((dir, _cmd)) => {
                let mut fwd: Vec<String> = vec![
                    "run-script".to_string(),
                    "--dir".to_string(),
                    dir.display().to_string(),
                ];
                if script_aetox {
                    fwd.push("--aetox".to_string());
                }
                fwd.push("--".to_string());
                fwd.push(first.clone());
                fwd.extend(argv_rest.iter().cloned());
                std::process::exit(cli::scripts::cmd_run_script(&fwd[1..]));
            }
            None => usage_exit(&format!(
                "no file {:?}, and no script {:?} in the nearest package.json",
                first, first
            )),
        }
    }
    let entry = first;
    if coverage.is_some() && inspector::configured().is_some() {
        // One V8 inspector per isolate: the profiler's session would take the
        // debug delegate from the debugger, and breakpoints would stop arriving
        // with nothing said. Named here rather than degraded quietly.
        usage_exit("--coverage cannot be combined with --inspect");
    }
    if max_rss_mb > 0 || watch {
        // The RSS cap watches from outside, and --watch wants a fresh host per
        // run: both are the driver's `run`, not this in-process one.
        std::process::exit(cli::run::cmd_run(args));
    }
    let entry = if entry.is_empty()
        || std::path::Path::new(&entry).is_absolute()
        || entry.starts_with("./")
        || entry.starts_with("../")
    {
        entry
    } else {
        format!("./{}", entry)
    };
    let cwd = std::env::current_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    if let Some(cfg) = inspector::configured() {
        // The listener is up before the job exists, so a debugger that is
        // already waiting finds the target on its first poll rather than
        // racing the program it came to stop.
        match inspector::start(&cfg, &entry, &cwd) {
            Ok(url) => eprintln!("Debugger listening on {}", url),
            Err(e) => {
                eprintln!("aetox-rt: --inspect: {}", e);
                std::process::exit(1);
            }
        }
        if cfg.brk {
            eprintln!("For help, see: https://nodejs.org/en/docs/inspector");
        }
    }
    coverage::remember(coverage);
    coverage::reset_report();
    let spec = proto::JobSpec {
        entry,
        cwd: Some(cwd),
        argv: argv_rest,
        env: granted_env(&allow.env),
        allow,
        limits: Some(proto::Limits {
            heap_mb,
            timeout_ms,
        }),
        deterministic: deterministic.then_some(proto::Deterministic {
            clock_ms: 1_700_000_000_000.0,
            seed: 42,
        }),
        audit,
        raw: !json_out,
        // `run` is one file in one process, which is the case a realm has
        // nothing to offer: no second call, and a kept isolate at exit is
        // memory nobody gets back.
        stateful: Some(false),
    };
    // The record `replay` reads, on disk before the job starts: a job that hangs
    // or takes the process down is the one worth replaying.
    if let Some(path) = spec.audit.as_deref().filter(|p| !p.is_empty()) {
        if let Err(e) = cli::audit::write_job(path, 1, &cli::audit::job_of(&spec)) {
            eprintln!("aetox-rt: audit record {}: {}", path, e);
        }
    }

    run_one(spec, fallback)
}

/// The socket counters, at process exit and only under `AETOX_TIMING`. Two exits
/// need it: the host loop's tail, beside the summary it prints there, and a
/// one-job `run`, which ends at `std::process::exit` and never reaches that
/// block. With the variable unset nothing is formatted and nothing is written.
fn timing_sockets() {
    if std::env::var_os("AETOX_TIMING").is_some() {
        eprintln!("{}", crate::native::socket_report());
    }
}

/// One job, one process, the terminal event's exit status: the tail `run` and a
/// compiled program share, so `app.exe` and `aetox-rt run app.mjs` cannot drift
/// apart in how a job is started or how its status is read.
fn run_one(spec: proto::JobSpec, fallback: bool) -> ! {
    let t_v8 = std::time::Instant::now();
    // Raw mode is a property of the job, and it is read before the spec moves
    // into the job's thread: everything else in this loop follows from it.
    let raw = spec.raw;
    let (tx, rx) = mpsc::channel::<Ev>();
    let cancel = Cancel::new();
    let entry = spec.entry.clone();
    let cwd = host::job_cwd(&spec);
    let again = fallback.then(|| spec.clone());
    let mut heard = false;
    ahead::expect_entry();
    // V8 starts on the job's thread, and every thread that uses it descends from
    // that one (`new_default_platform` asks for that). This thread has nothing
    // to do until the first event, so it gets the entry ready.
    std::thread::spawn(move || {
        start_v8(t_v8);
        host::run_job(spec, 1, cancel, tx)
    });
    host::touch_snapshot();
    host::prime_paths(&entry, &cwd);
    ahead::prepare_entry(&entry, &cwd);
    let mut code = 2;
    while let Ok(ev) = rx.recv() {
        match ev {
            Ev::Line(l) => {
                let on_node = again.as_ref().and_then(|s| cli::confine::node::instead(&l, s, heard || host::RAW_WROTE.load(Ordering::SeqCst)));
                if let Some(c) = on_node {
                    code = c;
                } else if raw {
                    // The program's own bytes already went to the fds from the
                    // isolate's thread; the only lines left worth acting on are
                    // the ones that end the job.
                    if let Some(c) = raw_terminal(&l) {
                        code = c;
                    }
                } else {
                    heard |= l.contains("\"ev\":\"out\"") || l.contains("\"ev\":\"err\"");
                    cli::println_line(&l);
                    if let Some(c) = terminal_code(&l) {
                        code = c;
                    }
                }
            }
            Ev::Done => break,
        }
    }
    if let Err(e) = coverage::write_report() {
        eprintln!("aetox-rt: {}", e);
        // A job that ran and said why it failed keeps its own status: the
        // report's absence is not a reason to overwrite that answer.
        if code == 0 {
            code = 2;
        }
    }
    modcache::finish();
    timing_sockets();
    host::timing("exit", t_v8);
    std::process::exit(code);
}
