//! aetox-rtd — the V8 host. Speaks protocol v0 on stdio.

mod host;
mod loader;
mod module;
mod napi;
mod native;
mod osinfo;
mod proto;
mod snapshot;
mod strip;
mod tls;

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
    let argv: Vec<String> = std::env::args().collect();
    if argv.len() == 3 && argv[1] == "--print-module" {
        let src = module::builtin_source(&argv[2]);
        if src.is_empty() {
            eprintln!("aetox-rtd: no module named {:?}", argv[2]);
            std::process::exit(2);
        }
        print!("{}", src);
        return;
    }

    let t_main = std::time::Instant::now();
    let platform = v8::new_default_platform(0, false).make_shared();
    v8::V8::initialize_platform(platform);
    v8::V8::initialize();
    host::timing("v8-init", t_main);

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

        let cmd = match ctx_rx.recv_timeout(std::time::Duration::from_millis(10)) {
            Ok(c) => Some(c),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => Some(Cmd::Shutdown),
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
}
