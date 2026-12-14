//! bench measures aetox-rt, node, bun and deno on the same corpora with one
//! measure: wall clock, and peak RSS summed over the whole process tree and
//! sampled every 4 ms. It exists because the tables this repository quoted were
//! measured on different disks — aetox-rt off /mnt/d (9p) and the corpora off
//! ext4 — and a ratio taken across two mounts is a ratio about the mounts.
//!
//!     cargo run --release -p aetox-dev-tools --bin bench -- -frontend D:\Aetox\Aetox\desktop\frontend
//!
//! Every family prints one row per runtime. A runtime that cannot run a corpus
//! prints FAILED with its exit code: a cost from files that did not run is not a
//! number (docs/RUN-02.md §5, C5).

use aetox_dev_tools::{tree_rss, Flags};
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

struct Row {
    family: String,
    runtime: String,
    files: usize,
    wall_ms: f64,
    peak_mb: f64,
    exit: i32,
    note: String,
}

fn fail(msg: String) -> ! {
    eprintln!("bench: {msg}");
    std::process::exit(2);
}

fn abs(p: &str) -> PathBuf {
    let p = PathBuf::from(p);
    if p.is_absolute() {
        p
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    }
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// One command: wall ms, peak RSS of the whole tree (MB), exit code, and its
/// merged output (kept small).
fn measured(dir: &Path, bin: &str, args: &[String]) -> (f64, f64, i32, String) {
    measured_every(dir, bin, args, Duration::from_millis(4))
}

/// `measured` at a chosen sampling interval. Eight writers at once share one
/// machine, so that row samples at 20 ms: the point of it is the total the
/// group costs, not a 4 ms reading of it.
fn measured_every(dir: &Path, bin: &str, args: &[String], every: Duration) -> (f64, f64, i32, String) {
    let began = Instant::now();
    let mut child = match Command::new(bin).args(args).current_dir(dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
        Ok(c) => c,
        Err(e) => return (0.0, 0.0, -1, e.to_string()),
    };
    let pid = child.id();
    let pump = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut keep = Vec::new();
            if let Some(mut r) = r {
                let mut chunk = [0u8; 64 * 1024];
                while let Ok(n) = r.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    if keep.len() < 512 * 1024 {
                        keep.extend_from_slice(&chunk[..n]);
                    }
                }
            }
            String::from_utf8_lossy(&keep).into_owned()
        })
    };
    let out = pump(child.stdout.take().map(|r| Box::new(r) as Box<dyn Read + Send>));
    let err = pump(child.stderr.take().map(|r| Box::new(r) as Box<dyn Read + Send>));
    let done = Arc::new(AtomicBool::new(false));
    let watcher = {
        let done = done.clone();
        // The first sample is taken before the first tick: a warm run can be
        // over in under 20 ms, and a sampler that waits records nothing.
        std::thread::spawn(move || {
            let mut peak = tree_rss(pid);
            while !done.load(Ordering::SeqCst) {
                std::thread::sleep(every);
                peak = peak.max(tree_rss(pid));
            }
            peak
        })
    };
    let status = child.wait();
    done.store(true, Ordering::SeqCst);
    let peak = watcher.join().unwrap_or(0);
    let wall = began.elapsed().as_micros() as f64 / 1000.0;
    let mut text = out.join().unwrap_or_default();
    text.push_str(&err.join().unwrap_or_default());
    let code = match status {
        Ok(st) => st.code().unwrap_or(-1),
        Err(e) => {
            text.push_str(&e.to_string());
            -1
        }
    };
    (wall, peak as f64 / (1024.0 * 1024.0), code, text)
}

fn file_args(rt: &str, f: &str) -> Vec<String> {
    match rt {
        "node" => vec!["--experimental-strip-types".into(), f.into()],
        "bun" => vec![f.into()],
        // The floor corpus is CommonJS .js with no "type" field; deno reads that
        // as ESM and refuses it until the flag says otherwise.
        _ => vec!["run".into(), "-A".into(), "--unstable-detect-cjs".into(), f.into()],
    }
}

/// One file a process, the way node/bun/deno have to; the peak is the largest
/// tree total any single process reached.
fn loop_corpus(dir: &Path, bin: &str, files: &[String], rt: &str) -> (f64, f64, i32, usize) {
    let began = Instant::now();
    let (mut peak, mut exit, mut ok_n) = (0.0f64, 0, 0);
    for f in files {
        let (_, p, code, _) = measured(dir, bin, &file_args(rt, f));
        peak = peak.max(p);
        if code == 0 {
            ok_n += 1;
        } else if exit == 0 {
            exit = code;
        }
    }
    (began.elapsed().as_micros() as f64 / 1000.0, peak, exit, ok_n)
}

/// The list in eight processes at once, each taking every eighth file: the wall
/// of the slowest and the peak of the whole group.
fn eight(dir: &Path, bin: &str, files: &[String], rt: &str) -> (f64, f64, i32) {
    let mut shards: Vec<Vec<String>> = vec![Vec::new(); 8];
    for (i, f) in files.iter().enumerate() {
        shards[i % 8].push(f.clone());
    }
    let began = Instant::now();
    let handles: Vec<_> = shards
        .into_iter()
        .map(|shard| {
            let (dir, bin, rt) = (dir.to_path_buf(), bin.to_string(), rt.to_string());
            std::thread::spawn(move || {
                let (mut peak, mut code) = (0.0f64, 0);
                for f in &shard {
                    let (_, p, c, _) = measured_every(&dir, &bin, &file_args(&rt, f), Duration::from_millis(20));
                    peak = peak.max(p);
                    if c != 0 && code == 0 {
                        code = c;
                    }
                }
                (peak, code)
            })
        })
        .collect();
    let results: Vec<(f64, i32)> = handles.into_iter().map(|h| h.join().unwrap_or((0.0, -1))).collect();
    let wall = began.elapsed().as_micros() as f64 / 1000.0;
    let peak = results.iter().map(|r| r.0).fold(0.0, f64::max);
    let exit = results.iter().map(|r| r.1).find(|&c| c != 0).unwrap_or(0);
    (wall, peak, exit)
}

fn startup(dir: &Path, cmd: &[String], runs: i64) -> (Vec<f64>, Vec<f64>, i32) {
    let (mut walls, mut peaks, mut exit) = (Vec::new(), Vec::new(), 0);
    for _ in 0..runs {
        let (w, p, code, _) = measured(dir, &cmd[0], &cmd[1..]);
        walls.push(w);
        peaks.push(p);
        if code != 0 {
            exit = code;
        }
    }
    (walls, peaks, exit)
}

fn js_files(dir: &Path) -> Vec<String> {
    fn walk(d: &Path, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            match e.file_type() {
                Ok(t) if t.is_dir() => walk(&p, out),
                Ok(_) => {
                    if matches!(p.extension().and_then(|x| x.to_str()), Some("js" | "mjs" | "ts" | "mts")) {
                        out.push(s(&p));
                    }
                }
                Err(_) => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, &mut out);
    out.sort();
    out
}

fn have(bin: &str) -> bool {
    if bin.contains('/') || bin.contains(std::path::MAIN_SEPARATOR) {
        return Path::new(bin).is_file();
    }
    let exts: &[&str] = if cfg!(windows) { &["", ".exe", ".cmd", ".bat"] } else { &[""] };
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| exts.iter().any(|e| d.join(format!("{bin}{e}")).is_file())))
        .unwrap_or(false)
}

fn median(xs: &[f64]) -> f64 {
    if xs.is_empty() {
        return 0.0;
    }
    let mut v = xs.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let m = v.len() / 2;
    if v.len() % 2 == 1 {
        v[m]
    } else {
        (v[m - 1] + v[m]) / 2.0
    }
}

/// Local "YYYY-MM-DD HH:MM" without a time crate: UTC, which the table says.
fn stamp() -> String {
    let secs = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let r = secs.rem_euclid(86_400);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02} UTC", r / 3600, r % 3600 / 60)
}

fn render(rows: &[Row], frontend: &str, aetox: &str, node: &str, took: Duration) -> String {
    let mut b = String::new();
    b.push_str(&format!("runtime bench — {} — {}\n", std::env::consts::OS, stamp()));
    b.push_str(&format!("frontend: {frontend}\n"));
    b.push_str(&format!("aetox: {aetox} · node: {node}\n"));
    b.push_str("measure: wall clock and peak RSS of the whole process tree, sampled every 4 ms; every corpus is read on the same disk\n");
    b.push_str(&format!("took: {:.0} s\n\n", took.as_secs_f64()));
    b.push_str("family       runtime    files   wall_ms   peak_mb   ms/file   note\n");
    for r in rows {
        let mut per = if r.files > 0 && r.wall_ms > 0.0 { format!("{:.2}", r.wall_ms / r.files as f64) } else { String::new() };
        let (mut wall, mut peak) = (format!("{:.0}", r.wall_ms), format!("{:.1}", r.peak_mb));
        if r.exit != 0 {
            wall = "FAILED".into();
            peak = "—".into();
            per = "—".into();
        }
        b.push_str(&format!("{:<12} {:<10} {:>5}   {:>8}  {:>8}  {:>8}   {}\n", r.family, r.runtime, r.files, wall, peak, per, r.note));
    }
    b
}

fn main() {
    let known = ["repo", "frontend", "aetox", "node", "bun", "deno", "runs", "workers", "only", "out"];
    let f = Flags::parse(std::env::args().skip(1), &[], &known).unwrap_or_else(|e| fail(e));
    let repo = abs(&f.str("repo", "."));
    let mut aetox = f.str("aetox", "");
    let (node, bun, deno) = (f.str("node", "node"), f.str("bun", "bun"), f.str("deno", "deno"));
    let runs = f.int("runs", 5).unwrap_or_else(|e| fail(e));
    let workers = f.int("workers", 8).unwrap_or_else(|e| fail(e));
    let only = f.str("only", "");
    let out = f.str("out", "");
    if aetox.is_empty() {
        aetox = s(&repo.join("bin").join(if cfg!(windows) { "aetox-rt.exe" } else { "aetox-rt" }));
    }
    if !Path::new(&aetox).is_file() {
        fail(format!("aetox binary {aetox}: not a file"));
    }
    let frontend = f.str("frontend", "");
    if frontend.is_empty() {
        fail("-frontend is required: the corpora are node_modules trees inside a project".into());
    }
    let fe = abs(&frontend);
    let floor = fe.join("node_modules").join("aria-query");
    let esm = fe.join("node_modules").join("svelte").join("src").join("compiler");
    let empty = s(&repo.join("fixtures").join("ts").join("empty.ts"));
    let compile = s(&repo.join("fixtures").join("svelte").join("compile.mjs"));
    let want: HashSet<String> = only.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
    let run = |name: &str| want.is_empty() || want.contains(name);
    let floor_files = js_files(&floor);
    let esm_files = js_files(&esm);
    if floor_files.is_empty() || esm_files.is_empty() {
        fail(format!("corpora missing: {} files under {}, {} under {}", floor_files.len(), s(&floor), esm_files.len(), s(&esm)));
    }
    let bin_of = |rt: &str| match rt {
        "node" => node.clone(),
        "bun" => bun.clone(),
        _ => deno.clone(),
    };
    let began = Instant::now();
    let mut rows: Vec<Row> = Vec::new();
    let mut add = |r: Row| {
        println!("  {} · {} · {:.1} ms · {:.1} MB · exit {}", r.family, r.runtime, r.wall_ms, r.peak_mb, r.exit);
        rows.push(r);
    };
    let row = |family: &str, runtime: &str, files: usize, wall_ms: f64, peak_mb: f64, exit: i32, note: String| Row {
        family: family.into(),
        runtime: runtime.into(),
        files,
        wall_ms,
        peak_mb,
        exit,
        note,
    };
    let v = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<String>>();

    // ---- 1. startup: one empty file, the shape a person types ----------------
    if run("startup") {
        for rt in ["aetox-rt", "node", "bun", "deno"] {
            let cmd = match rt {
                "aetox-rt" => v(&[&aetox, "run", &empty]),
                "node" => v(&[&node, "--experimental-strip-types", &empty]),
                "bun" => v(&[&bun, &empty]),
                _ => v(&[&deno, "run", "-A", &empty]),
            };
            if !have(&cmd[0]) {
                add(row("startup", rt, 1, 0.0, 0.0, -1, "not on PATH".into()));
                continue;
            }
            let (walls, peaks, exit) = startup(&repo, &cmd, runs);
            let note = if walls.len() <= 1 { "cold only".to_string() } else { format!("warm median of {} · cold {:.1} ms", walls.len() - 1, walls[0]) };
            let warm = if walls.len() > 1 { median(&walls[1..]) } else { 0.0 };
            add(row("startup", rt, 1, warm, peaks.iter().cloned().fold(0.0, f64::max), exit, note));
        }
    }

    // ---- 2/3. corpora: one host against one process a file -------------------
    for (family, dir, files) in [("floor", &floor, &floor_files), ("esm", &esm, &esm_files)] {
        if !run(family) {
            continue;
        }
        // aetox-rt runs the directory in one host, a fresh isolate a file.
        let args = v(&["test", "--timeout=60s", &format!("--allow-fs={}", s(&fe)), &s(dir)]);
        let (w, p, exit, _) = measured(&fe, &aetox, &args);
        add(row(family, "aetox-rt", files.len(), w, p, exit, "one host, one isolate a file".into()));
        // The others have no directory mode: one process a file, the loop in
        // this binary so the measure (whole tree, 4 ms) is the same one.
        for rt in ["node", "bun", "deno"] {
            let bin = bin_of(rt);
            if !have(&bin) {
                add(row(family, rt, files.len(), 0.0, 0.0, -1, "not on PATH".into()));
                continue;
            }
            let (w, p, exit, ok_n) = loop_corpus(&fe, &bin, files, rt);
            add(row(family, rt, files.len(), w, p, exit, format!("one process a file, {}/{} exited 0", ok_n, files.len())));
        }
    }

    // ---- 4. one body-heavy job: 20 components, 258 modules -------------------
    if run("svelte") {
        for rt in ["aetox-rt", "node", "bun", "deno"] {
            // Two grants, because the driver lives in the repo and the svelte
            // tree it imports lives under the frontend's node_modules.
            let c = match rt {
                "aetox-rt" => v(&[&aetox, "run", &format!("--allow-fs={}", s(&repo)), &format!("--allow-fs={}", s(&fe)), "--timeout=120s", &compile]),
                "node" => v(&[&node, &compile]),
                "bun" => v(&[&bun, &compile]),
                _ => v(&[&deno, "run", "-A", "--node-modules-dir=manual", "--unstable-detect-cjs", &compile]),
            };
            if !have(&c[0]) {
                add(row("svelte", rt, 20, 0.0, 0.0, -1, "not on PATH".into()));
                continue;
            }
            let (w, p, exit, _) = measured(&repo, &c[0], &c[1..]);
            add(row("svelte", rt, 20, w, p, exit, "compile 20 components, 258 modules".into()));
        }
    }

    // ---- 5. eight jobs at once ----------------------------------------------
    if run("eight") {
        let args = v(&["test", &format!("--workers={workers}"), "--timeout=60s", &format!("--allow-fs={}", s(&fe)), &s(&floor)]);
        let (w, p, exit, _) = measured(&fe, &aetox, &args);
        add(row("eight", "aetox-rt", floor_files.len(), w, p, exit, format!("{workers} hosts, fresh isolate a file")));
        for rt in ["node", "bun", "deno"] {
            let bin = bin_of(rt);
            if !have(&bin) {
                add(row("eight", rt, floor_files.len(), 0.0, 0.0, -1, "not on PATH".into()));
                continue;
            }
            let (w, p, exit) = eight(&fe, &bin, &floor_files, rt);
            add(row("eight", rt, floor_files.len(), w, p, exit, "8 processes, one eighth of the list each".into()));
        }
    }

    let table = render(&rows, &frontend, &aetox, &node, began.elapsed());
    println!();
    print!("{table}");
    if !out.is_empty() {
        if let Err(e) = std::fs::write(&out, &table) {
            fail(format!("write {out}: {e}"));
        }
    }
    if rows.iter().any(|r| r.exit != 0) {
        std::process::exit(1);
    }
}
