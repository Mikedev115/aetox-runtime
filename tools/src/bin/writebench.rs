//! writebench: copy a tree with whole-file writes, N workers, and print what the
//! copy cost per file.
//!
//! It is the control for the extractor's wall: the same tree, the same disk, no
//! inflate and no hardlink pass — only the writes an extractor cannot avoid.
//!
//!     writebench -src <dir> -dst <dir> -workers 8
//!     files=14766 bytes=141127289 ms=1823 us_per_file=123

use aetox_dev_tools::Flags;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Instant;

fn walk(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let ft = e.file_type()?;
        let p = e.path();
        if ft.is_dir() {
            walk(root, &p, out)?;
        } else if ft.is_file() {
            out.push(p.strip_prefix(root).expect("under src").to_path_buf());
        }
    }
    Ok(())
}

fn main() {
    let f = match Flags::parse(std::env::args().skip(1), &[], &["src", "dst", "workers"]) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("writebench: {e}");
            std::process::exit(2);
        }
    };
    let (src, dst) = (f.str("src", ""), f.str("dst", ""));
    let workers = f.int("workers", 8).unwrap_or(0);
    if src.is_empty() || dst.is_empty() || workers < 1 {
        eprintln!("usage: writebench -src DIR -dst DIR -workers N");
        std::process::exit(2);
    }
    let (src, dst) = (PathBuf::from(src), PathBuf::from(dst));
    let start = Instant::now();
    // One list first, so every worker sees the same set and the directories can
    // be made once, before any file lands in them.
    let mut list = Vec::with_capacity(16384);
    if let Err(e) = walk(&src, &src, &mut list) {
        eprintln!("writebench: scan {}: {e}", src.display());
        std::process::exit(1);
    }
    list.sort();
    let dirs: BTreeSet<PathBuf> = list.iter().map(|r| r.parent().map(Path::to_path_buf).unwrap_or_default()).collect();
    for d in &dirs {
        if let Err(e) = std::fs::create_dir_all(dst.join(d)) {
            eprintln!("writebench: mkdir {}: {e}", dst.join(d).display());
            std::process::exit(1);
        }
    }
    let files = Arc::new(AtomicI64::new(0));
    let bytes = Arc::new(AtomicI64::new(0));
    let first_err: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let (tx, rx) = mpsc::sync_channel::<PathBuf>(workers as usize * 8);
    let rx = Arc::new(Mutex::new(rx));
    let handles: Vec<_> = (0..workers)
        .map(|_| {
            let (rx, files, bytes, first_err, src, dst) = (rx.clone(), files.clone(), bytes.clone(), first_err.clone(), src.clone(), dst.clone());
            std::thread::spawn(move || loop {
                let Ok(rel) = rx.lock().unwrap().recv() else { return };
                let fail = |e: std::io::Error| {
                    first_err.lock().unwrap().get_or_insert(e.to_string());
                };
                let data = match std::fs::read(src.join(&rel)) {
                    Ok(d) => d,
                    Err(e) => {
                        fail(e);
                        continue;
                    }
                };
                if let Err(e) = std::fs::write(dst.join(&rel), &data) {
                    fail(e);
                    continue;
                }
                files.fetch_add(1, Ordering::Relaxed);
                bytes.fetch_add(data.len() as i64, Ordering::Relaxed);
            })
        })
        .collect();
    for rel in list {
        let _ = tx.send(rel);
    }
    drop(tx);
    for h in handles {
        let _ = h.join();
    }
    if let Some(e) = first_err.lock().unwrap().as_ref() {
        eprintln!("writebench: copy: {e}");
        std::process::exit(1);
    }
    let elapsed = start.elapsed();
    let n = files.load(Ordering::Relaxed);
    let per = if n > 0 { elapsed.as_micros() as i64 / n } else { 0 };
    println!("files={} bytes={} ms={} us_per_file={}", n, bytes.load(Ordering::Relaxed), elapsed.as_millis(), per);
}
