//! `run --watch`: run once, then once more after every change under the entry's
//! directory, until Ctrl+C. A run that fails is the thing being watched for, so
//! its status is dropped and the watch waits for the next save.

use super::run::{exec_job, job_exit, print_terminal, Common};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

const WATCH_POLL: Duration = Duration::from_millis(200);
const WATCH_QUIET: Duration = Duration::from_millis(100);

static STOP: AtomicBool = AtomicBool::new(false);

/// The newest modification time under root, skipping installed, built and
/// hidden trees — the stamp `dev` rebuilds on and `run --watch` restarts on.
pub fn tree_stamp(root: &Path) -> Option<SystemTime> {
    let mut newest: Option<SystemTime> = None;
    fn walk(p: &Path, root: bool, newest: &mut Option<SystemTime>) {
        let Ok(rd) = std::fs::read_dir(p) else { return };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            if ft.is_dir() {
                if matches!(name.as_str(), "node_modules" | "dist" | ".git" | ".svelte-check") {
                    continue;
                }
                if name.starts_with('.') {
                    continue;
                }
                walk(&e.path(), false, newest);
                continue;
            }
            if let Ok(m) = e.metadata().and_then(|m| m.modified()) {
                if newest.is_none_or(|n| m > n) {
                    *newest = Some(m);
                }
            }
        }
        let _ = root;
    }
    walk(root, true, &mut newest);
    newest
}

fn stopped() -> bool {
    STOP.load(Ordering::SeqCst)
}

fn wait_change(root: &Path, base: Option<SystemTime>) -> Option<Option<SystemTime>> {
    loop {
        if stopped() {
            return None;
        }
        std::thread::sleep(WATCH_POLL);
        let mut cur = tree_stamp(root);
        if cur == base {
            continue;
        }
        loop {
            if stopped() {
                return None;
            }
            std::thread::sleep(WATCH_QUIET);
            let next = tree_stamp(root);
            if next == cur {
                return Some(cur);
            }
            cur = next;
        }
    }
}

pub fn watch_run(c: &Common, cwd: &str, rtd: PathBuf, entry: &str, argv: &[String]) -> i32 {
    let mut root = PathBuf::from(super::dir(entry));
    if !root.is_absolute() {
        root = PathBuf::from(super::join(&[cwd, &super::path_string(&root)]));
    }
    on_interrupt();
    let run = || {
        let term = exec_job(c, cwd, rtd.clone(), entry, argv, "");
        if stopped() {
            return 0;
        }
        print_terminal(&term);
        job_exit("run", &term)
    };
    let mut stamp = tree_stamp(&root);
    run();
    loop {
        match wait_change(&root, stamp) {
            None => return 0,
            Some(next) => {
                stamp = next;
                eprintln!("[watch] restart");
                run();
            }
        }
    }
}

/// Ctrl+C (and SIGTERM) set the stop flag instead of ending the process: the
/// watch then ends with status 0, the way it is meant to end.
pub fn on_interrupt() {
    #[cfg(unix)]
    {
        extern "C" fn handler(_: i32) {
            STOP.store(true, Ordering::SeqCst);
        }
        extern "C" {
            fn signal(sig: i32, h: extern "C" fn(i32)) -> usize;
        }
        unsafe {
            signal(2, handler);
            signal(15, handler);
        }
    }
    #[cfg(windows)]
    {
        extern "system" fn handler(_: u32) -> i32 {
            STOP.store(true, Ordering::SeqCst);
            1
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn SetConsoleCtrlHandler(h: extern "system" fn(u32) -> i32, add: i32) -> i32;
        }
        unsafe {
            SetConsoleCtrlHandler(handler, 1);
        }
    }
}

#[allow(dead_code)]
pub fn interrupted() -> bool {
    stopped()
}
