//! The `compile` trailer: a program carried inside the host binary.
//!
//! `aetox-rt compile app.mjs -o app.exe` writes the host binary with this
//! trailer at the very end and nothing else changed:
//!
//! ```text
//! <host bytes><"AETOXSEA\0", 9 bytes><payload length, u64 LE><payload>
//! ```
//!
//! The payload is a version byte, the entry's file name and directory (each
//! length-prefixed UTF-8, u32 LE, relative order: name then directory), then the
//! bundled source. `cmd/aetox-rt/compile.go` writes both halves of that format,
//! so the two move together.
//!
//! At startup with no arguments the host reads its own executable
//! (`std::env::current_exe`), finds the trailer and runs the program through the
//! same path `run` uses — one JobSpec, one job, the same isolate, the same event
//! lines. No trailer means nothing changes: the binary is the host it always
//! was, usage and all.

use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

pub const MAGIC: &[u8; 9] = b"AETOXSEA\0";
const VERSION: u8 = 1;

/// What a compiled executable carries.
pub struct Payload {
    /// The entry's file name at compile time, e.g. `app.mjs`.
    pub name: String,
    /// The directory the entry was compiled from. The program runs with its
    /// entry named inside this directory, so a require the bundler could not
    /// inline still resolves where the source lived.
    pub dir: PathBuf,
    /// The bundled program: one ES module.
    pub source: String,
}

/// How much of the executable is read per step when looking for the trailer.
/// The payload is at the very end, so its size plus the 17-byte header decides
/// how many steps are needed — one for any program under a megabyte.
const CHUNK: u64 = 1 << 20;

/// Read this executable's trailer, if it has one.
///
/// The trailer is `<magic><length><payload>`, so the length is *before* the
/// payload and cannot be read from the last eight bytes; the magic is found by
/// walking back from the end, and a candidate is the trailer only when the
/// length after it lands exactly on the end of the file. The magic's own bytes
/// live in the host's read-only data, so finding one is not proof — that check
/// is what tells the constant apart from a trailer.
pub fn read_payload() -> Option<Payload> {
    let exe = std::env::current_exe().ok()?;
    let mut f = std::fs::File::open(exe).ok()?;
    let len = f.metadata().ok()?.len();
    let header = (MAGIC.len() + 8) as u64;
    if len <= header {
        return None;
    }
    let mut end = len;
    while end > 0 {
        let start = end.saturating_sub(CHUNK);
        let size = (end - start) as usize;
        let mut buf = vec![0u8; size];
        f.seek(SeekFrom::Start(start)).ok()?;
        f.read_exact(&mut buf).ok()?;
        let mut from = buf.len();
        while let Some(pos) = rfind(&buf[..from], MAGIC) {
            let at = start + pos as u64;
            if let Some(p) = trailer_at(&mut f, at, len) {
                return Some(p);
            }
            from = pos;
        }
        end = start;
    }
    None
}

/// The magic at `at`: read the length and the payload, and answer only if the
/// payload ends exactly where the file does.
fn trailer_at(f: &mut std::fs::File, at: u64, len: u64) -> Option<Payload> {
    let header = (MAGIC.len() + 8) as u64;
    if at + header > len {
        return None;
    }
    f.seek(SeekFrom::Start(at + MAGIC.len() as u64)).ok()?;
    let mut raw = [0u8; 8];
    f.read_exact(&mut raw).ok()?;
    let plen = u64::from_le_bytes(raw);
    if plen == 0 || at + header + plen != len {
        return None;
    }
    let mut body = vec![0u8; plen as usize];
    f.read_exact(&mut body).ok()?;
    parse(&body)
}

fn rfind(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if hay.len() < needle.len() {
        return None;
    }
    (0..=hay.len() - needle.len())
        .rev()
        .find(|&i| &hay[i..i + needle.len()] == needle)
}

fn parse(body: &[u8]) -> Option<Payload> {
    let mut i = 0usize;
    if *body.get(i)? != VERSION {
        return None;
    }
    i += 1;
    let name = take_str(body, &mut i)?;
    let dir = take_str(body, &mut i)?;
    let source = String::from_utf8(body.get(i..)?.to_vec()).ok()?;
    Some(Payload {
        name,
        dir: PathBuf::from(dir),
        source,
    })
}

fn take_str(body: &[u8], i: &mut usize) -> Option<String> {
    let end = i.checked_add(4)?;
    let len = u32::from_le_bytes(body.get(*i..end)?.try_into().ok()?) as usize;
    *i = end;
    let stop = i.checked_add(len)?;
    let s = String::from_utf8(body.get(*i..stop)?.to_vec()).ok()?;
    *i = stop;
    Some(s)
}

/// Run the embedded program. The entry is named inside the compile-time
/// directory but its source is the bundle, held in memory: the file it names
/// need not exist, and the proof of this feature is exactly that it runs after
/// the source is gone.
pub fn run(p: Payload) -> ! {
    let cwd = std::env::current_dir()
        .map(|d| d.display().to_string())
        .unwrap_or_default();
    let path = p.dir.join(&p.name);
    let entry = path.display().to_string();
    crate::module::set_virtual_entry(path, p.source);
    let spec = crate::proto::JobSpec {
        entry,
        cwd: Some(cwd),
        argv: Vec::new(),
        env: std::collections::BTreeMap::new(),
        allow: crate::proto::Allow::default(),
        // The same defaults `run` starts from: a compiled program that hangs
        // or eats the heap has to end like any other job.
        limits: Some(crate::proto::Limits {
            heap_mb: 64,
            timeout_ms: 30_000,
        }),
        deterministic: None,
        // A compiled program carries no audit log: its grants are the ones it
        // was built with, and `aetox-rt compile` is where they are named.
        audit: None,
        // One program, one process: there is no second call to keep a realm for.
        stateful: Some(false),
        // A compiled program *is* a program: its stdout is its own bytes, the
        // same as `aetox-rt run` gives the source it was built from.
        raw: true,
    };
    crate::run_one(spec)
}
