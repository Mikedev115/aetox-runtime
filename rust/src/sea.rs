//! The `compile` trailer: a program carried inside the host binary.
//!
//! `aetox-rt compile app.mjs -o app.exe` writes the host binary with this
//! trailer at the very end and nothing else changed:
//!
//! ```text
//! <host bytes><"AETOXSEA\0", 9 bytes><payload length, u64 LE><payload>
//!            <payload length, u64 LE><"AETOXSEA\0", 9 bytes>
//! ```
//!
//! The footer repeats the header, so the trailer is found from the last 17
//! bytes of the file: a host with no trailer answers after one small read
//! instead of scanning its own 60 MB executable for a magic that is not there.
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

/// Read this executable's trailer, if it has one.
///
/// The footer — length, then magic — is the file's last 17 bytes, and the header
/// it repeats must sit exactly `length` bytes before it with the same length.
/// The magic's own bytes live in the host's read-only data, so a footer alone is
/// not proof; the header agreeing with it is.
pub fn read_payload() -> Option<Payload> {
    let exe = std::env::current_exe().ok()?;
    let mut f = std::fs::File::open(exe).ok()?;
    let len = f.metadata().ok()?.len();
    let header = (MAGIC.len() + 8) as u64;
    if len < 2 * header {
        return None;
    }
    f.seek(SeekFrom::Start(len - header)).ok()?;
    let mut foot = [0u8; 17];
    f.read_exact(&mut foot).ok()?;
    if &foot[8..] != MAGIC {
        return None;
    }
    let plen = u64::from_le_bytes(foot[..8].try_into().ok()?);
    let at = len.checked_sub(2 * header)?.checked_sub(plen)?;
    trailer_at(&mut f, at, len - header)
}

/// The magic at `at`: read the length and the payload, and answer only if the
/// payload ends exactly at `end`, where the footer begins.
fn trailer_at(f: &mut std::fs::File, at: u64, end: u64) -> Option<Payload> {
    let header = (MAGIC.len() + 8) as u64;
    if at + header > end {
        return None;
    }
    f.seek(SeekFrom::Start(at)).ok()?;
    let mut head = [0u8; 17];
    f.read_exact(&mut head).ok()?;
    if &head[..MAGIC.len()] != MAGIC {
        return None;
    }
    let plen = u64::from_le_bytes(head[MAGIC.len()..].try_into().ok()?);
    if plen == 0 || at + header + plen != end {
        return None;
    }
    let mut body = vec![0u8; plen as usize];
    f.read_exact(&mut body).ok()?;
    parse(&body)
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
    crate::run_one(spec, false)
}
