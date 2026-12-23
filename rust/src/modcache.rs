//! Package files as V8 wants them, one pack per project.
//!
//! A package graph is many small files: zod is 96, the AI SDK 750. Opening each
//! costs more than compiling it (on Windows every open is a virus scan), and the
//! per-file code cache (`codecache.rs`) made that worse, one more open per file,
//! which is why it leaves small files alone. A pack is one file holding, for
//! every package file a project has loaded, the text V8 was given and the
//! bytecode that text turned into *after it ran*, lazily compiled functions
//! included. A graph then costs one open, and a read per module from it.
//!
//! An entry is used only for the file it was made from: the file's stamp and its
//! directory's are asked first, every time (`FileStamp`). An entry that does not
//! match, a pack that does not parse, bytecode V8 rejects: each means the file
//! is read and compiled as if there were no pack, and written again.
//!
//! Nothing is kept in memory but the index. A session's realm already holds the
//! modules it loaded, and a second copy of them would be paid for by every
//! session for the sake of a realm that is rarely rebuilt.

use crate::host::FileStamp;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

/// Bump to orphan every pack: a change to the layout, or to what is done to a
/// file's text before V8 sees it.
const FORMAT: u32 = 1;
const MAGIC: &[u8; 8] = b"AETOXPK1";
/// A project whose packages come to more than this keeps its files unpacked.
const MAX_PACK: u64 = 96 << 20;
/// Bytes of packs kept before the ones written longest ago are dropped.
const CEILING: u64 = 512 << 20;
/// How long new entries wait for more before the pack is written: a graph
/// arrives over a few calls, and each write is the whole file.
const SETTLE: Duration = Duration::from_millis(400);

pub type Stamps = (FileStamp, FileStamp);

/// What a file was compiled as. A `package.json` can change that and leave the
/// file alone, and the two are different texts.
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Esm,
    Cjs,
}

/// One file, ready for V8.
pub struct Unit {
    pub text: String,
    pub code: Vec<u8>,
}

type Index = HashMap<String, Meta>;
type Fresh = HashMap<String, (Stamps, Arc<Unit>)>;

struct Meta {
    stamps: Stamps,
    at: u64,
    text: u32,
    code: u32,
}

struct Pack {
    file: Option<std::fs::File>,
    index: Index,
    /// Made since the pack was last written.
    fresh: Fresh,
}

#[derive(Default)]
struct State {
    packs: HashMap<PathBuf, Pack>,
    /// Jobs still turning modules into entries, and whether the writer is asleep
    /// on entries it has not written.
    making: usize,
    writing: bool,
    flush: bool,
}

struct Store {
    state: Mutex<State>,
    bell: Condvar,
}

fn store() -> &'static Store {
    static S: OnceLock<Store> = OnceLock::new();
    S.get_or_init(|| Store { state: Mutex::default(), bell: Condvar::new() })
}

impl Store {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// `AETOX_DISABLE_COMPILE_CACHE=1` and `--coverage` turn this off with the
/// per-file cache, for the reasons given there.
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::codecache::enabled() && dir().is_some())
}

pub fn dir() -> Option<PathBuf> {
    static D: OnceLock<Option<PathBuf>> = OnceLock::new();
    D.get_or_init(|| crate::codecache::default_dir().map(|d| d.with_file_name("packs"))).clone()
}

/// The directory a file's pack is for, and the file's name in it: everything up
/// to the outermost `node_modules`, or the store.
fn place(abs: &Path, store: &Path, kind: Kind) -> Option<(PathBuf, String)> {
    let name = |rel: &Path| Some(format!("{}{}", if kind == Kind::Cjs { "c:" } else { "m:" }, rel.to_str()?));
    let mut root = PathBuf::new();
    for c in abs.components() {
        root.push(c);
        if c.as_os_str() == "node_modules" {
            let name = name(abs.strip_prefix(&root).ok()?)?;
            return Some((root, name));
        }
    }
    Some((store.to_path_buf(), name(abs.strip_prefix(store).ok()?)?))
}

fn pack_path(root: &Path) -> Option<PathBuf> {
    let mut h = Sha256::new();
    h.update(format!(
        "{FORMAT}\0{}\0{}\0{}\0{}",
        v8::V8::get_version(),
        env!("CARGO_PKG_VERSION"),
        std::env::var("AETOX_V8_FLAGS").unwrap_or_default(),
        root.display()
    ));
    let name: String = h.finalize().iter().take(16).map(|b| format!("{b:02x}")).collect();
    Some(dir()?.join(format!("{name}.pack")))
}

#[cfg(windows)]
fn read_at(f: &std::fs::File, buf: &mut [u8], at: u64) -> Option<()> {
    use std::os::windows::fs::FileExt;
    let mut done = 0;
    while done < buf.len() {
        match f.seek_read(&mut buf[done..], at + done as u64) {
            Ok(n) if n > 0 => done += n,
            _ => return None,
        }
    }
    Some(())
}

#[cfg(not(windows))]
fn read_at(f: &std::fs::File, buf: &mut [u8], at: u64) -> Option<()> {
    use std::os::unix::fs::FileExt;
    f.read_exact_at(buf, at).ok()
}

struct Cursor<'a>(&'a [u8]);

impl Cursor<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        if self.0.len() < n {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn stamp(&mut self) -> Option<FileStamp> {
        Some((self.u64()?, self.u64()?, self.u64()?))
    }
}

/// `MAGIC, u64 length of the index, sha256 of the index, index, bodies`. The
/// digest is what says a pack cut short, or one a disk returned wrong, is none.
const HEAD: usize = 8 + 8 + 32;

fn open(path: &Path) -> Option<(std::fs::File, Index)> {
    let file = std::fs::File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    let mut head = [0u8; HEAD];
    read_at(&file, &mut head, 0)?;
    if &head[..8] != MAGIC {
        return None;
    }
    let len = u64::from_le_bytes(head[8..16].try_into().ok()?);
    if len > size.checked_sub(HEAD as u64)? {
        return None;
    }
    let mut raw = vec![0u8; len as usize];
    read_at(&file, &mut raw, HEAD as u64)?;
    if Sha256::digest(&raw)[..] != head[16..48] {
        return None;
    }
    let bodies = HEAD as u64 + len;
    let mut c = Cursor(&raw);
    let n = c.u32()? as usize;
    let mut index = HashMap::with_capacity(n);
    for _ in 0..n {
        let name = c.u32()? as usize;
        let name = std::str::from_utf8(c.take(name)?).ok()?.to_string();
        let m = Meta { stamps: (c.stamp()?, c.stamp()?), at: bodies + c.u64()?, text: c.u32()?, code: c.u32()? };
        if m.at + u64::from(m.text) + u64::from(m.code) > size {
            return None;
        }
        index.insert(name, m);
    }
    Some((file, index))
}

fn load(root: &Path) -> Pack {
    let (file, index) = match pack_path(root).and_then(|p| open(&p)) {
        Some((f, i)) => (Some(f), i),
        None => (None, HashMap::new()),
    };
    Pack { file, index, fresh: HashMap::new() }
}

fn body(file: &std::fs::File, m: &Meta) -> Option<Unit> {
    let mut raw = vec![0u8; m.text as usize + m.code as usize];
    read_at(file, &mut raw, m.at)?;
    let code = raw.split_off(m.text as usize);
    Some(Unit { text: String::from_utf8(raw).ok()?, code })
}

/// The entry for this file, when it is this file's.
pub fn get(abs: &Path, project_store: &Path, kind: Kind, stamps: &Stamps) -> Option<Arc<Unit>> {
    let (root, name) = place(abs, project_store, kind)?;
    let mut g = store().lock();
    let p = g.packs.entry(root).or_insert_with_key(|r| load(r));
    if let Some((s, u)) = p.fresh.get(&name) {
        return (s == stamps).then(|| u.clone());
    }
    let m = p.index.get(&name).filter(|m| m.stamps == *stamps)?;
    body(p.file.as_ref()?, m).map(Arc::new)
}

/// A job is about to hand entries over. Said before the job reports its end, so
/// that a process told to stop there still waits for them (`finish`).
pub fn expect() {
    store().lock().making += 1;
}

/// The entries `expect` announced.
pub fn put(units: Vec<(PathBuf, Kind, Stamps, Unit)>, project_store: &Path) {
    let s = store();
    let mut g = s.lock();
    g.making = g.making.saturating_sub(1);
    let mut any = false;
    for (abs, kind, stamps, unit) in units {
        let Some((root, name)) = place(&abs, project_store, kind) else { continue };
        let p = g.packs.entry(root).or_insert_with_key(|r| load(r));
        p.fresh.insert(name, (stamps, Arc::new(unit)));
        any = true;
    }
    if any && !g.writing {
        g.writing = true;
        std::thread::spawn(write_soon);
    }
    s.bell.notify_all();
}

fn write_soon() {
    let s = store();
    let mut g = s.lock();
    if !g.flush {
        g = s.bell.wait_timeout_while(g, SETTLE, |st| !st.flush).unwrap_or_else(|e| e.into_inner()).0;
    }
    let work: Vec<(PathBuf, Fresh)> = g
        .packs
        .iter()
        .filter(|(_, p)| !p.fresh.is_empty())
        .map(|(r, p)| (r.clone(), p.fresh.clone()))
        .collect();
    drop(g);
    let done: Vec<_> = work.into_iter().map(|(root, fresh)| (write(&root, &fresh), root, fresh)).collect();
    let mut g = s.lock();
    for (written, root, fresh) in done {
        let Some(p) = g.packs.get_mut(&root) else { continue };
        // Written or not, they leave memory: what could not be stored once is
        // compiled again next time, as it was this time.
        p.fresh.retain(|k, (st, _)| fresh.get(k).is_none_or(|(w, _)| w != st));
        if let Some((f, i)) = written {
            p.file = Some(f);
            p.index = i;
        }
    }
    let more = g.packs.values().any(|p| !p.fresh.is_empty());
    g.writing = more;
    s.bell.notify_all();
    drop(g);
    if more {
        write_soon();
    }
}

/// The pack on disk now with these entries over it, as a new file in its place.
/// Another process may have written since this one read it, so what is merged
/// with is what is there; two writing at once lose one side's additions, which
/// that side makes again.
fn write(root: &Path, fresh: &Fresh) -> Option<(std::fs::File, Index)> {
    let path = pack_path(root)?;
    std::fs::create_dir_all(path.parent()?).ok()?;
    let old = open(&path);
    let mut index = Vec::new();
    let mut at = 0u64;
    let mut line = |name: &str, s: &Stamps, text: u32, code: u32| {
        index.extend_from_slice(&(name.len() as u32).to_le_bytes());
        index.extend_from_slice(name.as_bytes());
        for n in [s.0 .0, s.0 .1, s.0 .2, s.1 .0, s.1 .1, s.1 .2, at] {
            index.extend_from_slice(&n.to_le_bytes());
        }
        index.extend_from_slice(&text.to_le_bytes());
        index.extend_from_slice(&code.to_le_bytes());
        at += u64::from(text) + u64::from(code);
    };
    let kept: Vec<(&String, &Meta)> =
        old.iter().flat_map(|(_, i)| i.iter()).filter(|(n, _)| !fresh.contains_key(*n)).collect();
    for (n, m) in &kept {
        line(n, &m.stamps, m.text, m.code);
    }
    let made: Vec<_> = fresh.iter().collect();
    for (n, (s, u)) in &made {
        line(n, s, u.text.len() as u32, u.code.len() as u32);
    }
    if at > MAX_PACK {
        return None;
    }
    let mut raw = ((kept.len() + made.len()) as u32).to_le_bytes().to_vec();
    raw.append(&mut index);

    // Written beside it and renamed over it: a reader sees one pack or the other.
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let wrote = (|| {
        let mut f = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(&tmp).ok()?);
        f.write_all(MAGIC).ok()?;
        f.write_all(&(raw.len() as u64).to_le_bytes()).ok()?;
        f.write_all(&Sha256::digest(&raw)).ok()?;
        f.write_all(&raw).ok()?;
        for (_, m) in &kept {
            let mut b = vec![0u8; m.text as usize + m.code as usize];
            read_at(&old.as_ref()?.0, &mut b, m.at)?;
            f.write_all(&b).ok()?;
        }
        for (_, (_, u)) in &made {
            f.write_all(u.text.as_bytes()).ok()?;
            f.write_all(&u.code).ok()?;
        }
        f.flush().ok()
    })();
    if wrote.is_none() || std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }
    evict(path.parent()?, &path);
    open(&path)
}

fn evict(dir: &Path, keep: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<_> = entries
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort();
    for (_, len, path) in files {
        if total <= CEILING {
            return;
        }
        if path != keep && std::fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}

/// Write what is waiting, now. A process calls this last; it returns at once
/// when nothing is.
pub fn finish() {
    let s = store();
    let mut g = s.lock();
    if g.making == 0 && !g.writing {
        return;
    }
    g.flush = true;
    s.bell.notify_all();
    let _ = s.bell.wait_timeout_while(g, Duration::from_secs(5), |st| st.making > 0 || st.writing);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_what_follows_the_outermost_node_modules() {
        let abs = |s: &str| if cfg!(windows) { PathBuf::from(format!("C:/{s}")) } else { PathBuf::from(format!("/{s}")) };
        let (root, name) = place(&abs("p/node_modules/a/node_modules/b/i.js"), &abs("p/store"), Kind::Esm).unwrap();
        assert_eq!(root, abs("p/node_modules"));
        assert_eq!(Path::new(name.strip_prefix("m:").unwrap()), Path::new("a/node_modules/b/i.js"));
        assert_eq!(place(&abs("p/store/x/i.js"), &abs("p/store"), Kind::Cjs).unwrap().0, abs("p/store"));
        assert!(place(&abs("p/src/i.js"), &abs("p/store"), Kind::Esm).is_none());
    }

    #[test]
    fn a_damaged_pack_is_no_pack() {
        let d = std::env::temp_dir().join(format!("aetox-pack-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("x.pack");
        assert!(open(&p).is_none());
        let mut raw = 1u32.to_le_bytes().to_vec();
        raw.extend_from_slice(&1u32.to_le_bytes());
        raw.push(b'a');
        for n in [1u64, 2, 3, 4, 5, 6, 0] {
            raw.extend_from_slice(&n.to_le_bytes());
        }
        raw.extend_from_slice(&3u32.to_le_bytes());
        raw.extend_from_slice(&2u32.to_le_bytes());
        let mut whole = MAGIC.to_vec();
        whole.extend_from_slice(&(raw.len() as u64).to_le_bytes());
        whole.extend_from_slice(&Sha256::digest(&raw));
        whole.extend_from_slice(&raw);
        whole.extend_from_slice(b"txtCC");
        std::fs::write(&p, &whole).unwrap();
        let (f, i) = open(&p).unwrap();
        let u = body(&f, &i["a"]).unwrap();
        assert_eq!((u.text.as_str(), &u.code[..], i["a"].stamps), ("txt", &b"CC"[..], ((1, 2, 3), (4, 5, 6))));
        drop(f);
        for cut in [0, 7, HEAD, whole.len() - 1] {
            std::fs::write(&p, &whole[..cut]).unwrap();
            assert!(open(&p).is_none(), "cut at {cut}");
        }
        let mut bent = whole.clone();
        bent[HEAD + 6] ^= 1;
        std::fs::write(&p, &bent).unwrap();
        assert!(open(&p).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }
}
