//! What is done before it is asked for, in the time nobody is waiting.
//!
//! Three things, for the two ways this runtime starts:
//!
//!   * `run`: V8 takes a few milliseconds to start and needs one thread. The
//!     other one finds the entry, reads it and strips its types meanwhile
//!     (`prepare_entry`).
//!   * a session: its realm goes through the motions of a call before the first
//!     one (`module::rehearse`), and links the packages this project's calls
//!     imported last (`recent`). It evaluates none of them: a package's top
//!     level is code with effects, and it runs when a call asks for it.
//!   * a session nobody has called yet gives back the memory all of that took
//!     (`rest`).

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, OnceLock};

// ---- the entry of a one-file run -------------------------------------------

struct Entry {
    spelling: String,
    abs: PathBuf,
    /// The text V8 compiles; nothing when the job has to do it itself (a
    /// CommonJS file, or one whose failure it must report).
    text: Option<String>,
}

#[derive(Default)]
struct Coming {
    /// Nobody is preparing one: `done` is how a job knows not to wait.
    expected: bool,
    done: bool,
    entry: Option<Entry>,
}

static COMING: (Mutex<Coming>, Condvar) =
    (Mutex::new(Coming { expected: false, done: false, entry: None }), Condvar::new());

/// Said before the job's thread starts, so that it waits for `prepare_entry`
/// instead of doing the same work beside it.
pub fn expect_entry() {
    COMING.0.lock().unwrap_or_else(|e| e.into_inner()).expected = true;
}

/// Find, read and transform the entry. Whatever goes wrong here is left to the
/// job, which meets it again and says so in its own words.
pub fn prepare_entry(spelling: &str, cwd: &Path) {
    let made = std::panic::catch_unwind(|| {
        let store = cwd.join(".aetox-rt").join("store");
        let abs = match crate::loader::resolve(spelling, None, cwd, &store) {
            Ok(crate::loader::Resolved::File(p)) => p,
            _ => return None,
        };
        let text = (crate::loader::format_of(&abs) == crate::loader::Format::Esm)
            .then(|| std::fs::read_to_string(&abs).ok())
            .flatten()
            .and_then(|raw| {
                let display = crate::loader::display_name(&abs, cwd, Some(spelling), true);
                crate::module::strip_types(raw, &abs, &display).ok()
            });
        Some(Entry { spelling: spelling.to_string(), abs, text })
    });
    let mut g = COMING.0.lock().unwrap_or_else(|e| e.into_inner());
    g.entry = made.ok().flatten();
    g.done = true;
    COMING.1.notify_all();
}

/// Where the entry is, when `prepare_entry` found it.
pub fn entry_path(spelling: &str) -> Option<PathBuf> {
    let mut g = COMING.0.lock().unwrap_or_else(|e| e.into_inner());
    while g.expected && !g.done {
        g = COMING.1.wait(g).unwrap_or_else(|e| e.into_inner());
    }
    g.entry.as_ref().filter(|e| e.spelling == spelling).map(|e| e.abs.clone())
}

/// The entry's text, once: a file loaded again is a file read again.
pub fn entry_text(abs: &Path) -> Option<String> {
    let mut g = COMING.0.lock().unwrap_or_else(|e| e.into_inner());
    g.entry.as_mut().filter(|e| e.abs == abs)?.text.take()
}

// ---- a session's packages ---------------------------------------------------

/// The entry of the job that is nobody's: a session's realm before its first
/// call.
pub const REHEARSAL: &str = "aetox:rehearsal";

/// What a rehearsal may link. A session that never imports them holds them for
/// nothing, so a large graph is left where it stops being small.
pub const MOST_MODULES: u32 = 300;
pub const MOST_BYTES: usize = 3 << 20;

/// A project file's import that led into a package: who asked, and for what.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Import(pub PathBuf, pub String);

/// How many a project's list holds.
const KEPT: usize = 16;

fn lists() -> &'static Mutex<HashMap<PathBuf, Vec<Import>>> {
    static L: OnceLock<Mutex<HashMap<PathBuf, Vec<Import>>>> = OnceLock::new();
    L.get_or_init(Mutex::default)
}

fn list_path(cwd: &Path) -> Option<PathBuf> {
    if !crate::modcache::enabled() {
        return None;
    }
    let name: String = Sha256::digest(cwd.to_string_lossy().as_bytes())
        .iter()
        .take(16)
        .map(|b| format!("{b:02x}"))
        .collect();
    Some(crate::modcache::dir()?.join(format!("{name}.recent")))
}

/// The packages this project's calls imported, the latest first. A list that
/// does not read is an empty one.
pub fn recent(cwd: &Path) -> Vec<Import> {
    let mut g = lists().lock().unwrap_or_else(|e| e.into_inner());
    g.entry(cwd.to_path_buf())
        .or_insert_with(|| {
            list_path(cwd)
                .and_then(|p| std::fs::read(p).ok())
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default()
        })
        .clone()
}

/// Put a call's imports on the project's list. Written only when one of them is
/// new there, which in a session is seldom.
pub fn remember(cwd: &Path, made: Vec<Import>) {
    let old = recent(cwd);
    // Two files of one directory asking for one package ask the same question.
    let same = |a: &Import, b: &Import| a.1 == b.1 && a.0.parent() == b.0.parent();
    if made.iter().all(|m| old.iter().any(|o| same(o, m))) {
        return;
    }
    let mut new: Vec<Import> = Vec::new();
    for i in made.into_iter().chain(old) {
        if new.len() < KEPT && !new.iter().any(|n| same(n, &i)) {
            new.push(i);
        }
    }
    if let Some(path) = list_path(cwd) {
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        let wrote = path
            .parent()
            .is_some_and(|d| std::fs::create_dir_all(d).is_ok())
            && serde_json::to_vec(&new).is_ok_and(|b| std::fs::write(&tmp, b).is_ok())
            && std::fs::rename(&tmp, &path).is_ok();
        if !wrote {
            let _ = std::fs::remove_file(&tmp);
        }
    }
    lists().lock().unwrap_or_else(|e| e.into_inner()).insert(cwd.to_path_buf(), new);
}

// ---- what a rehearsal linked, when a call comes -------------------------------

type Stamps = std::sync::Arc<HashMap<PathBuf, crate::host::FileStamp>>;

/// One look at the files a rehearsal linked: the job it was for, what the
/// filesystem's generation was (`loader::FS_GEN`), and whether every file was
/// still the one that was linked.
struct Look {
    job: u64,
    generation: u64,
    same: bool,
}

static LINKED: Mutex<Vec<(Stamps, Option<Look>)>> = Mutex::new(Vec::new());

fn all_linked() -> std::sync::MutexGuard<'static, Vec<(Stamps, Option<Look>)>> {
    LINKED.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn linked(stamps: Stamps) {
    all_linked().push((stamps, None));
}

fn generation() -> u64 {
    crate::loader::FS_GEN.load(std::sync::atomic::Ordering::SeqCst)
}

/// The session's first call has come, and the thread that took it has nothing to
/// do until the first event: look at the files now, beside the job that may
/// import them. A session whose first call did not is not asked again.
pub fn look_at_linked(job: u64) {
    // One graph to a lock: the job may want the first while this is at the last.
    while let Some((stamps, seen)) = all_linked().iter_mut().find(|(_, seen)| seen.is_none()) {
        // Before the look: a write beside it makes it a look that does not count.
        let generation = generation();
        *seen = Some(Look { job, generation, same: crate::module::unchanged(stamps) });
    }
}

/// Whether this job may use the graph with these stamps. The look made for it
/// counts unless the job has written a file since; without one, its files are
/// looked at here.
pub fn linked_still_true(job: u64, stamps: &Stamps) -> bool {
    let look = {
        let mut g = all_linked();
        let at = g.iter().position(|(s, _)| std::sync::Arc::ptr_eq(s, stamps));
        at.and_then(|i| g.swap_remove(i).1)
    };
    match look {
        Some(l) if l.job == job && l.generation == generation() => l.same,
        _ => crate::module::unchanged(stamps),
    }
}

// ---- rest ---------------------------------------------------------------------

/// Give the machine back the memory this process holds and is not using. What
/// the next call needs of it comes back page by page as it is touched, from
/// memory as long as nobody else wanted it.
#[cfg(windows)]
pub fn rest() {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn SetProcessWorkingSetSize(process: isize, min: usize, max: usize) -> i32;
    }
    unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) };
}

/// Linux has no such call for a process's own pages, short of swapping them out.
#[cfg(not(windows))]
pub fn rest() {}
