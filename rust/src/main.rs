//! aetox-rtd — the V8 host. Speaks protocol v0 on stdio.

mod coverage;
mod host;
mod http2;
mod inspector;
mod loader;
mod module;
mod napi;
mod native;
mod nodecompat;
mod osinfo;
mod proto;
mod resolve;
mod sea;
mod snapshot;
mod tls;
mod transform;
mod vm;
mod websocket;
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
    Shutdown,
}

fn main() {
    // --print-module <name> prints the source the host answers for a bare
    // specifier and exits before V8 is set up: the browser test page serves the
    // same shim the host does, and there is one copy of it in this binary.
    let mut argv: Vec<String> = std::env::args().collect();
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

    // The front door. `run` is this process — one binary start instead of the
    // Go CLI plus a spawned host — and every other subcommand is the Go tools
    // binary beside it. `--host` (or the env rtd.Start sets) is the protocol
    // loop, which is what the tools spawn for `test`, `build` and the rest.
    let host_mode = std::env::var_os("AETOX_RTD_MODE").is_some()
        || argv.get(1).map(String::as_str) == Some("--host");
    if !host_mode {
        match argv.get(1).map(String::as_str) {
            Some("--make-snapshot") => {}
            Some("run") => run_cli(&argv[2..]),
            Some(other) => {
                // `aetox-rt app.ts` is `run app.ts`, the way `node app.ts` is
                // node and `bun app.ts` is bun: a file where a verb would stand
                // is a file, not a command nobody has. A leading grant flag
                // (`aetox-rt -A app.ts`) is the same sentence and has to reach
                // the same place, or `-A` becomes a command called "-A".
                if is_script(other) || is_run_flag(other) {
                    run_cli(&argv[1..])
                }
                forward_tools(&argv[1..], other)
            }
            None => {
                eprintln!(
                    "aetox-rt: run|test|build|dev|check|fetch|version (or --host for the protocol)"
                );
                std::process::exit(2);
            }
        }
    }

    let t_main = std::time::Instant::now();
    let platform = v8::new_default_platform(0, false).make_shared();
    v8::V8::initialize_platform(platform);
    v8::V8::initialize();
    host::timing("v8-init", t_main);

    // --make-snapshot <path>: build the prelude's startup blob with this
    // build's own bridge and reference table, for `embedded-snapshot` to carry.
    // The creator must be the host: the blob's functions travel as external
    // references, and a blob made with a different table is a V8 fatal at
    // restore. `verify/build-windows.ps1` runs this between its two builds.
    if argv.len() == 3 && argv[1] == "--make-snapshot" {
        match crate::snapshot::create_with(
            host::PRELUDE,
            crate::native::external_references(),
            crate::native::install_bridge,
        ) {
            Some(blob) => {
                let bytes = crate::snapshot::bytes(&blob);
                if let Err(e) = std::fs::write(&argv[2], &bytes) {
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
                    match serde_json::from_str::<InMsg>(t) {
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
    let mut out = stdout.lock();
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
            std::thread::spawn(move || host::run_job(*spec, id, cancel, tx));
        }

        // Wait on the channel that can move: a running job's events, or, with
        // none, the next command. Polling the command channel every 10 ms here
        // was the per-file floor itself: the result line waited for the next
        // tick, and the job behind it waited for the drain that follows
        // (docs/reports/2026-12-08-floor-accounting.md).
        let cmd = if current.is_some() {
            match ev_rx.recv_timeout(std::time::Duration::from_millis(10)) {
                Ok(Ev::Line(l)) => {
                    let _ = writeln!(out, "{}", l);
                    let _ = out.flush();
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
                        std::thread::spawn(move || host::run_job(*spec, id, cancel, tx));
                    }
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
                                let _ = out.flush();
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
                    let _ = out.flush();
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
    // The report is written once every job has run: `run` starts one host and
    // `test` starts one per worker, so the numbers have to be gathered from the
    // process that measured them, not from a job.
    if let Err(e) = coverage::write_report() {
        eprintln!("aetox-rt: {}", e);
    }
    if std::env::var_os("AETOX_TIMING").is_some() {
        let jobs = host::JOBS.load(Ordering::SeqCst);
        eprintln!(
            "timing host-summary jobs={} job-total={:.2} ms teardown={:.2} ms",
            jobs,
            host::JOBTOTAL_NS.load(Ordering::SeqCst) as f64 / 1e6,
            host::TEARDOWN_NS.load(Ordering::SeqCst) as f64 / 1e6,
        );
    }
}

/// The tools binary that carries the subcommands this one does not: build,
/// dev, check, fetch and the test runner's driver.
/// A name the front door should treat as a script: an existing file, or a name
/// that ends in an extension this runtime compiles. The extension alone is
/// enough — a missing `app.ts` belongs to the loader, which names the file it
/// looked for, not to a verb list that has never heard of it.
fn is_script(s: &str) -> bool {
    if s.is_empty() || s.starts_with('-') {
        return false;
    }
    if std::path::Path::new(s).is_file() {
        return true;
    }
    let lower = s.to_ascii_lowercase();
    [".js", ".mjs", ".cjs", ".ts", ".mts", ".cts", ".tsx", ".jsx"]
        .iter()
        .any(|e| lower.ends_with(e))
}

/// The flags `run` owns, which may stand in front of the entry with no verb
/// beside them. `-e`/`-p` are deliberately absent: those are the eval verb and
/// live in the tools binary.
fn is_run_flag(s: &str) -> bool {
    matches!(s, "-A" | "--allow-all" | "--json" | "--deterministic" | "--watch")
        || s.starts_with("--allow-")
        || s.starts_with("--timeout")
        || s.starts_with("--max-heap")
        || s.starts_with("--max-rss")
        || s.starts_with("--coverage")
}

fn tools_path() -> std::path::PathBuf {
    if let Some(p) = std::env::var_os("AETOX_RT_TOOLS") {
        return p.into();
    }
    let name = if cfg!(windows) {
        "aetox-rt-tools.exe"
    } else {
        "aetox-rt-tools"
    };
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_default()
        .join(name)
}

fn forward_tools(args: &[String], sub: &str) -> ! {
    let tools = tools_path();
    let status = std::process::Command::new(&tools)
        .args(args)
        .stdin(std::process::Stdio::inherit())
        .stdout(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::inherit())
        .status();
    match status {
        Ok(s) => std::process::exit(s.code().unwrap_or(2)),
        Err(e) => {
            eprintln!("aetox-rt: {} needs {}: {}", sub, tools.display(), e);
            std::process::exit(2);
        }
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

/// The status a `process.exit(n)` line carries. `cb_exit` throws the status in
/// the message (`native.rs`), because the throw is what stops the program, and
/// every other reader of the event would otherwise see a bare error: node's
/// status is the whole content of that line.
fn exit_status(msg: &str) -> Option<i32> {
    let rest = msg.strip_prefix("process.exit(")?;
    let n = rest.strip_suffix(')')?.parse::<i32>().ok()?;
    // Node's own masking: `process.exit(256)` is 0 and `-1` is 255.
    Some(n & 0xFF)
}

fn terminal_code(line: &str) -> Option<i32> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    match v.get("ev")?.as_str()? {
        "job.result" => Some(if v.get("ok").and_then(|b| b.as_bool()).unwrap_or(false) {
            0
        } else {
            1
        }),
        "job.error" => {
            let msg = v.get("message").and_then(|m| m.as_str()).unwrap_or("");
            Some(exit_status(msg).unwrap_or(1))
        }
        "job.killed" => Some(1),
        _ => None,
    }
}

/// A terminal event in raw mode, where the protocol's own line is not printed:
/// the program's status, and node's words for the ways a program ends badly.
/// `Some(n)` is the status to exit with; `None` means the line asked for
/// nothing.
fn raw_terminal(line: &str) -> Option<i32> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    match v.get("ev")?.as_str()? {
        "job.start" => None,
        // Nothing in raw mode produces these two — the bytes went straight to
        // the fd — and if something did they are still the program's output.
        "out" => {
            let t = v.get("text").and_then(|t| t.as_str()).unwrap_or("");
            println!("{}", t);
            let _ = std::io::stdout().flush();
            None
        }
        "err" => {
            let t = v.get("text").and_then(|t| t.as_str()).unwrap_or("");
            eprintln!("{}", t);
            None
        }
        "job.result" => Some(if v.get("ok").and_then(|b| b.as_bool()).unwrap_or(false) {
            0
        } else {
            1
        }),
        "job.error" => {
            let msg = v.get("message").and_then(|m| m.as_str()).unwrap_or("");
            if let Some(n) = exit_status(msg) {
                return Some(n);
            }
            let code = v.get("code").and_then(|c| c.as_str()).unwrap_or("");
            // Node's first line is where the throw happened; the event carries
            // the file and line, so that is the line it prints. The stack is
            // not in the event and is not invented here.
            if let Some(loc) = v.get("loc").filter(|l| !l.is_null()) {
                let f = loc.get("file").and_then(|f| f.as_str()).unwrap_or("");
                let ln = loc.get("line").and_then(|l| l.as_u64()).unwrap_or(0);
                if !f.is_empty() {
                    eprintln!("{}:{}", f, ln);
                }
            }
            eprintln!("{}", msg);
            if !code.is_empty() && code != "error" {
                eprintln!("code: {}", code);
            }
            Some(1)
        }
        "job.killed" => {
            let reason = v.get("reason").and_then(|r| r.as_str()).unwrap_or("killed");
            let ms = v.get("ms").and_then(|m| m.as_u64()).unwrap_or(0);
            eprintln!("aetox-rt: killed ({}) after {} ms", reason, ms);
            Some(1)
        }
        _ => None,
    }
}

/// The script `name` names in the nearest package.json, walking up from the
/// working directory the way every package manager resolves one. `None` when
/// the name is a path, or nothing above defines it — then the loader gets it
/// and says the file is missing, which is what node says too.
fn package_script(name: &str) -> Option<String> {
    if name.is_empty() || name.contains('/') || name.contains('\\') || name.starts_with('.') {
        return None;
    }
    let mut dir = std::env::current_dir().ok()?;
    loop {
        let manifest = dir.join("package.json");
        if let Ok(text) = std::fs::read_to_string(&manifest) {
            let v: serde_json::Value = serde_json::from_str(&text).ok()?;
            if v.get("scripts")?.get(name)?.as_str().is_some() {
                return Some(name.to_string());
            }
            return None;
        }
        if !dir.pop() {
            return None;
        }
    }
}

/// `aetox-rt run` in this process: the flags `run` takes, one job, the
/// terminal event printed and its exit code kept. The RSS cap is the one thing
/// that stays in the tools binary — it watches from outside, and no process
/// can watch itself after the fact.
fn run_cli(args: &[String]) -> ! {
    let mut allow = proto::Allow::default();
    let mut timeout_ms = 30_000u64;
    let mut heap_mb = 64u64;
    let mut max_rss_mb = 0u64;
    let mut deterministic = false;
    let mut json = false;
    let mut coverage: Option<String> = None;
    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--" {
            i += 1;
            break;
        }
        // Deno's one token for every grant (`-A` / `--allow-all`), and the
        // only short flag `run` takes: it is checked before the `--` guard
        // below, which would otherwise read it as the entry.
        if a == "-A" || a == "--allow-all" {
            allow.fs = vec!["*".to_string()];
            allow.net = vec!["*".to_string()];
            allow.env = vec!["*".to_string()];
            allow.run = vec!["*".to_string()];
            allow.native = vec!["*".to_string()];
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
            // The protocol this verb has always spoken, byte for byte, for the
            // gates and fixtures that parse it (overnight brief D1). Off by
            // default now that a program's stdout is its own.
            "--json" => json = true,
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
    let entry = match args.get(i) {
        Some(e) => e.clone(),
        None => usage_exit("want a <file.ts|.js|.mjs>"),
    };
    let argv_rest: Vec<String> = args[i + 1..].to_vec();
    // `aetox-rt run build`, where "build" is a script in the nearest
    // package.json (S5). A bare name with no path in it that the manifest
    // defines is the script and not a file: the Go side owns the order, the
    // environment and the shell npm documents, so this forwards rather than
    // growing a second implementation of them here.
    if let Some(script) = package_script(&entry) {
        let mut full: Vec<String> = vec!["run-script".to_string(), script];
        full.extend(argv_rest.iter().cloned());
        forward_tools(&full, "run-script");
    }
    if coverage.is_some() && inspector::configured().is_some() {
        // One V8 inspector per isolate: the profiler's session would take the
        // debug delegate from the debugger, and breakpoints would stop arriving
        // with nothing said. Named here rather than degraded quietly.
        usage_exit("--coverage cannot be combined with --inspect");
    }
    if max_rss_mb > 0 {
        let mut full = vec!["run".to_string()];
        full.extend(args.iter().cloned());
        forward_tools(&full, "run");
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
    };

    run_one(spec, !json)
}

/// One job, one process, the terminal event's exit status: the tail `run` and a
/// compiled program share, so `app.exe` and `aetox-rt run app.mjs` cannot drift
/// apart in how a job is started or how its status is read.
fn run_one(spec: proto::JobSpec, raw: bool) -> ! {
    let platform = v8::new_default_platform(0, false).make_shared();
    v8::V8::initialize_platform(platform);
    v8::V8::initialize();

    let (tx, rx) = mpsc::channel::<Ev>();
    let cancel = Cancel::new();
    std::thread::spawn(move || {
        // The mode is the job's, and the job is built on that thread.
        host::set_raw_mode(raw);
        host::run_job(spec, 1, cancel, tx)
    });
    let mut code = 2;
    while let Ok(ev) = rx.recv() {
        match ev {
            Ev::Line(l) => {
                let c = if raw {
                    // The program's output has already gone to the fd; what is
                    // left is how it ended.
                    raw_terminal(&l)
                } else {
                    println!("{}", l);
                    let _ = std::io::stdout().flush();
                    terminal_code(&l)
                };
                if let Some(c) = c {
                    code = c;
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
    std::process::exit(code);
}
