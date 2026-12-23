//! The on-disk code cache for user modules — ESM and CommonJS.
//!
//! The research note (`docs/notes/2026-12-10-M-memory-cache.md`) is the reason
//! each choice here is the one Node or V8 forced:
//!
//! * Node generates a module's V8 code cache on the first load and writes it
//!   *at exit*, which is why this collects during a job and flushes once, at
//!   the end of `module::execute`, instead of writing per module.
//! * Node's default key carries the module's absolute path and therefore breaks
//!   when a checkout moves (`#portability-of-the-compile-cache`); this key does
//!   not, because V8 already refuses any entry whose *source* differs
//!   (`CachedData::kSourceMismatch`) and the path buys nothing but that
//!   invalidation.
//! * Node turns its cache off under V8 coverage because deserialised functions
//!   report less precise coverage. So does this, and not with a warning.
//! * Node recommends a tmpdir and never evicts; this keeps a byte ceiling and
//!   evicts, because a build machine runs the same 20k modules for a year.
//!
//! Nothing here can change what a program does. A cache entry is bytecode V8
//! either consumes or rejects against the source string it was handed; a
//! rejected entry costs one compile and is replaced. That is the property that
//! makes "off under `--coverage`, on everywhere else" a safe default rather
//! than a semantic risk.

use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// The cache's own layout version. Bumping it orphans every entry, which is
/// what a change to the key's ingredients requires.
const FORMAT: u32 = 1;
/// Bytes on disk before the oldest entries are dropped.
const CEILING: u64 = 256 << 20;
/// An entry larger than this is not written: TypeScript's own bytecode is
/// ~10 MB, and past this a miss costs less than the disk it would take.
const MAX_ENTRY: usize = 16 << 20;
/// A source smaller than this is neither consulted nor stored. One entry costs
/// three file syscalls to read (~0.3 ms each here, 6104 entries averaging
/// 3.2 KB), while compiling a module this small costs ~0.1 ms: below this size
/// a cache entry is a net loss. The measurement that set it is
/// `.aetox-rt/arena/next/K8-cache-probe.log` — 752 modules, cache on 263 ms of
/// instantiate against 184 ms with the cache off.
const MIN_SOURCE: usize = 32 << 10;

/// Whether a module's source is big enough for an entry to pay for itself.
/// Asked at the same place `enabled()` is, so a source under it is neither
/// loaded nor stored: the module compiles instead, which is what a miss does.
pub fn worth(source_len: usize) -> bool {
    source_len >= MIN_SOURCE
}

struct State {
    /// `None` once `enabled()` has said no, so the check runs once per process.
    dir: Option<Option<PathBuf>>,
    pending: Vec<(String, Vec<u8>)>,
    /// Keys loaded by this process, so eviction at flush keeps an entry the
    /// run just used even though a hit no longer rewrites its mtime.
    touched: HashSet<String>,
    hits: u32,
    misses: u32,
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| {
        Mutex::new(State {
            dir: None,
            pending: Vec::new(),
            touched: HashSet::new(),
            hits: 0,
            misses: 0,
        })
    })
}

/// Whether this process may use the cache at all.
///
/// `AETOX_DISABLE_COMPILE_CACHE=1` is Node's own off switch under another name
/// (`NODE_DISABLE_COMPILE_CACHE`). `--coverage` is the caveat the Node doc
/// names: functions V8 deserialised from a code cache report less precise
/// coverage, so a run that is measuring coverage must not read one.
pub fn enabled() -> bool {
    if std::env::var("AETOX_DISABLE_COMPILE_CACHE").map(|v| v == "1").unwrap_or(false) {
        return false;
    }
    if crate::coverage::requested() {
        return false;
    }
    true
}

/// `%LOCALAPPDATA%\aetox-rt\code-cache` on Windows,
/// `$XDG_CACHE_HOME/aetox-rt/code-cache` (or `~/.cache/...`) elsewhere.
pub fn default_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA")
            .map(|b| PathBuf::from(b).join("aetox-rt").join("code-cache"))
    }
    #[cfg(not(windows))]
    {
        let base = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
        Some(base.join("aetox-rt").join("code-cache"))
    }
}

/// The directory this process reads and writes, created on first write.
fn dir() -> Option<PathBuf> {
    let mut st = state().lock().ok()?;
    if st.dir.is_none() {
        st.dir = Some(if enabled() { default_dir() } else { None });
    }
    st.dir.clone().flatten()
}

/// The part of the key that does not depend on the source: the cache format,
/// the V8 this binary carries, the binary itself, and the deterministic
/// marker. `AETOX_V8_FLAGS` is hashed when it is set, because V8's own
/// `kFlagsMismatch` is a rejection this side cannot see coming.
fn prefix(deterministic: bool, kind: &str) -> Vec<u8> {
    let flags = std::env::var("AETOX_V8_FLAGS").unwrap_or_default();
    format!(
        "aetox-codecache\0{FORMAT}\0{}\0{}\0{}\0{}\0{}",
        v8::V8::get_version(),
        env!("CARGO_PKG_VERSION"),
        kind,
        if deterministic { "det" } else { "" },
        flags
    )
    .into_bytes()
}

/// `sha256(prefix + source)`, hex, which is also the entry's file name.
///
/// The source is the *final* text handed to V8 — after the TypeScript transform
/// and, for CommonJS, after the wrapper — because that is the string V8
/// compares its cached bytecode against.
pub fn key(source: &str, kind: &str, deterministic: bool) -> String {
    let mut h = Sha256::new();
    h.update(prefix(deterministic, kind));
    h.update(b"\0");
    h.update(source.as_bytes());
    let out = h.finalize();
    let mut s = String::with_capacity(64);
    for b in out.iter() {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

fn entry_path(dir: &std::path::Path, key: &str) -> PathBuf {
    // Two hex characters per level: a 20k-module project lands 20k files, and
    // one directory with 20k entries is the difference between a fast build and
    // a slow one on NTFS.
    dir.join(&key[0..2]).join(format!("{}.bin", key))
}

/// The cached bytecode for this key, or `None` when there is none to consume.
pub fn load(key: &str) -> Option<Vec<u8>> {
    let dir = dir()?;
    let path = entry_path(&dir, key);
    let timing = std::env::var_os("AETOX_TIMING").is_some();
    let t_read = std::time::Instant::now();
    let bytes = std::fs::read(&path).ok()?;
    if timing {
        crate::module::record_slow_read(
            t_read.elapsed().as_secs_f64() * 1000.0,
            &path.display().to_string(),
        );
    }
    if bytes.is_empty() || bytes.len() > MAX_ENTRY {
        return None;
    }
    if let Ok(mut st) = state().lock() {
        st.hits += 1;
        // A hit writes nothing: record it in memory only, so eviction at flush
        // does not drop an entry this run used. Entries age by store time.
        st.touched.insert(key.to_string());
    }
    Some(bytes)
}

/// Hold a module's bytecode until the job ends.
pub fn store(key: String, bytes: &[u8]) {
    if bytes.is_empty() || bytes.len() > MAX_ENTRY {
        return;
    }
    if let Ok(mut st) = state().lock() {
        st.misses += 1;
        st.pending.push((key, bytes.to_vec()));
    }
}

/// Write every entry this job produced, then bring the directory back under
/// its ceiling. Called once, from the end of `module::execute`.
///
/// A cache that cannot be written is not an error: the module compiles next
/// time exactly as it did this time, which is Node's posture too
/// (`compileCacheStatus.FAILED`).
pub fn flush() {
    let Some(dir) = dir() else { return };
    let (pending, touched) = {
        let Ok(mut st) = state().lock() else { return };
        (
            std::mem::take(&mut st.pending),
            std::mem::take(&mut st.touched),
        )
    };
    if pending.is_empty() {
        return;
    }
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    for (key, bytes) in pending {
        let path = entry_path(&dir, &key);
        if let Some(sub) = path.parent() {
            if std::fs::create_dir_all(sub).is_err() {
                continue;
            }
        }
        // Write-then-rename: a reader in another process sees the whole entry
        // or no entry, never half of one.
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, &bytes).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
    evict(&dir, &touched);
}

/// Drop the oldest entries until the tree fits under `CEILING`. Entries loaded
/// this run (`touched`) are kept and still count toward the total, so a hot
/// module is not dropped merely because a hit left its mtime old.
fn evict(dir: &std::path::Path, touched: &HashSet<String>) {
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
    let mut total: u64 = 0;
    let Ok(shards) = std::fs::read_dir(dir) else { return };
    for shard in shards.flatten() {
        let Ok(entries) = std::fs::read_dir(shard.path()) else { continue };
        for e in entries.flatten() {
            let Ok(md) = e.metadata() else { continue };
            if !md.is_file() {
                continue;
            }
            total += md.len();
            let path = e.path();
            if path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|k| touched.contains(k))
                .unwrap_or(false)
            {
                continue;
            }
            files.push((
                md.modified().unwrap_or(std::time::UNIX_EPOCH),
                md.len(),
                path,
            ));
        }
    }
    if total <= CEILING {
        return;
    }
    files.sort_by_key(|a| a.0);
    for (_, len, path) in files {
        if total <= CEILING {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}

/// One line for `AETOX_TIMING`, so a quiet-window run can say whether the cache
/// was asked for anything at all.
pub fn report() -> String {
    // `dir()` takes the same lock, so it is asked before it is held.
    let dir = dir().map(|d| d.display().to_string()).unwrap_or_else(|| "<off>".into());
    match state().lock() {
        Ok(st) => format!("code-cache {} hit, {} stored, dir {}", st.hits, st.misses, dir),
        Err(_) => "<poisoned>".into(),
    }
}
