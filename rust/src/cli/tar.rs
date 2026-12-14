//! Package tarballs: gzip, then tar. The system tar does the writing when there
//! is one (fourteen thousand small files are sixteen times faster through it,
//! measured: docs in the store's history), and the reader here is the fallback,
//! with the same rules: the tarball's root directory is stripped, nothing may
//! land outside the package, and links and devices are not a package's files.

use std::io::Write;
use std::path::Path;
use std::sync::OnceLock;

/// A gzip member (or several) to its raw bytes.
pub fn gunzip(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(isize_hint(data));
    let mut rest = data;
    let mut first = true;
    while !rest.is_empty() {
        if rest.len() < 18 || rest[0] != 0x1f || rest[1] != 0x8b {
            if first {
                return Err("gzip: invalid header".into());
            }
            break;
        }
        first = false;
        if rest[2] != 8 {
            return Err("gzip: unsupported compression method".into());
        }
        let flg = rest[3];
        let mut i = 10usize;
        if flg & 4 != 0 {
            let xlen = u16::from_le_bytes([rest[i], rest[i + 1]]) as usize;
            i += 2 + xlen;
        }
        if flg & 8 != 0 {
            while i < rest.len() && rest[i] != 0 {
                i += 1;
            }
            i += 1;
        }
        if flg & 16 != 0 {
            while i < rest.len() && rest[i] != 0 {
                i += 1;
            }
            i += 1;
        }
        if flg & 2 != 0 {
            i += 2;
        }
        if i > rest.len() {
            return Err("gzip: truncated header".into());
        }
        let mut st = miniz_oxide::inflate::stream::InflateState::new(miniz_oxide::DataFormat::Raw);
        let input = &rest[i..];
        let mut consumed = 0usize;
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let r = miniz_oxide::inflate::stream::inflate(
                &mut st,
                &input[consumed..],
                &mut buf,
                miniz_oxide::MZFlush::None,
            );
            consumed += r.bytes_consumed;
            out.extend_from_slice(&buf[..r.bytes_written]);
            match r.status {
                Ok(miniz_oxide::MZStatus::StreamEnd) => break,
                Ok(_) => {
                    if r.bytes_consumed == 0 && r.bytes_written == 0 {
                        return Err("gzip: unexpected EOF".into());
                    }
                }
                Err(e) => return Err(format!("gzip: {:?}", e)),
            }
        }
        let after = i + consumed + 8;
        if after > rest.len() {
            return Err("gzip: unexpected EOF".into());
        }
        rest = &rest[after..];
    }
    Ok(out)
}

/// The uncompressed size the trailer claims, when it is worth preallocating.
fn isize_hint(data: &[u8]) -> usize {
    if data.len() < 18 {
        return 0;
    }
    let n = u32::from_le_bytes(data[data.len() - 4..].try_into().unwrap()) as usize;
    if !(16..=64 << 20).contains(&n) {
        return 0;
    }
    n
}

pub struct Entry<'a> {
    pub name: String,
    pub kind: u8,
    pub mode: u32,
    pub body: &'a [u8],
}

fn octal(b: &[u8]) -> u64 {
    if !b.is_empty() && b[0] & 0x80 != 0 {
        // base-256
        let mut v: u64 = (b[0] & 0x7f) as u64;
        for &x in &b[1..] {
            v = (v << 8) | x as u64;
        }
        return v;
    }
    let s = String::from_utf8_lossy(b);
    let t = s.trim_matches(|c: char| c == '\0' || c == ' ');
    u64::from_str_radix(t, 8).unwrap_or(0)
}

fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|&x| x == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

fn pax_records(body: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = body;
    while !rest.is_empty() {
        let Some(sp) = rest.iter().position(|&b| b == b' ') else { break };
        let Ok(n) = std::str::from_utf8(&rest[..sp]).unwrap_or("").parse::<usize>() else { break };
        if n == 0 || n > rest.len() {
            break;
        }
        let rec = &rest[sp + 1..n];
        let rec = rec.strip_suffix(b"\n").unwrap_or(rec);
        if let Some(eq) = rec.iter().position(|&b| b == b'=') {
            out.push((
                String::from_utf8_lossy(&rec[..eq]).into_owned(),
                String::from_utf8_lossy(&rec[eq + 1..]).into_owned(),
            ));
        }
        rest = &rest[n..];
    }
    out
}

/// The entries of a tar archive, PAX and GNU long names applied.
pub fn entries(tar: &[u8]) -> Result<Vec<Entry<'_>>, String> {
    let mut out = Vec::new();
    let mut off = 0usize;
    let mut long_name: Option<String> = None;
    let mut pax_path: Option<String> = None;
    let mut global_path: Option<String> = None;
    while off + 512 <= tar.len() {
        let h = &tar[off..off + 512];
        if h.iter().all(|&b| b == 0) {
            break;
        }
        let size = octal(&h[124..136]) as usize;
        let kind = h[156];
        let body_start = off + 512;
        let body_end = body_start
            .checked_add(size)
            .filter(|&e| e <= tar.len())
            .ok_or_else(|| "read tarball: unexpected EOF".to_string())?;
        let body = &tar[body_start..body_end];
        off = body_start + size.div_ceil(512) * 512;
        match kind {
            b'L' => {
                long_name = Some(cstr(body));
                continue;
            }
            b'x' => {
                for (k, v) in pax_records(body) {
                    if k == "path" {
                        pax_path = Some(v);
                    }
                }
                continue;
            }
            b'g' => {
                for (k, v) in pax_records(body) {
                    if k == "path" {
                        global_path = Some(v);
                    }
                }
                continue;
            }
            _ => {}
        }
        let mut name = cstr(&h[0..100]);
        let magic = &h[257..263];
        if magic.starts_with(b"ustar") {
            let prefix = cstr(&h[345..500]);
            if !prefix.is_empty() && magic == b"ustar\0" {
                name = format!("{}/{}", prefix, name);
            }
        }
        if let Some(n) = long_name.take() {
            name = n;
        }
        if let Some(n) = pax_path.take().or_else(|| global_path.clone()) {
            name = n;
        }
        let mode = (octal(&h[100..108]) & 0o7777) as u32;
        let kind = if kind == 0 { b'0' } else { kind };
        out.push(Entry { name, kind, mode, body });
    }
    Ok(out)
}

/// path.Clean for slash paths.
pub fn clean_slash(p: &str) -> String {
    let rooted = p.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for s in p.split('/') {
        match s {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|l| *l != "..") {
                    parts.pop();
                } else if !rooted {
                    parts.push("..");
                }
            }
            s => parts.push(s),
        }
    }
    let j = parts.join("/");
    if rooted {
        format!("/{}", j)
    } else if j.is_empty() {
        ".".into()
    } else {
        j
    }
}

/// extractTgz: the in-process extractor.
pub fn extract_tgz(data: &[u8], dest: &Path) -> Result<(), String> {
    let tar = gunzip(data).map_err(|e| format!("tarball is not gzip: {}", e))?;
    let mut root = String::new();
    let mut created = std::collections::HashSet::new();
    let dest_s = super::path_string(dest);
    for e in entries(&tar)? {
        let name = clean_slash(e.name.strip_prefix("./").unwrap_or(&e.name));
        let first = name.trim_start_matches('/').split('/').next().unwrap_or("").to_string();
        if root.is_empty() {
            if first.is_empty() || first == "." || first == ".." {
                continue;
            }
            root = first;
        }
        if name == root || !name.starts_with(&format!("{}/", root)) {
            continue;
        }
        let rel = clean_slash(&format!("/{}", &name[root.len() + 1..]));
        let rel = rel.trim_start_matches('/');
        if rel.is_empty() || rel == "." {
            continue;
        }
        let target = super::join(&[&dest_s, &rel.replace('/', std::path::MAIN_SEPARATOR_STR)]);
        if !target.starts_with(&format!("{}{}", dest_s, std::path::MAIN_SEPARATOR)) {
            continue;
        }
        match e.kind {
            b'5' => {
                if created.insert(target.clone()) {
                    std::fs::create_dir_all(&target).map_err(|x| x.to_string())?;
                }
            }
            b'0' | b'7' => {
                let dir = super::dir(&target);
                if created.insert(dir.clone()) {
                    std::fs::create_dir_all(&dir).map_err(|x| x.to_string())?;
                }
                let mode = if e.mode & 0o777 == 0 { 0o644 } else { e.mode & 0o777 };
                write_mode(Path::new(&target), e.body, mode).map_err(|x| x.to_string())?;
            }
            _ => {}
        }
    }
    if root.is_empty() {
        return Err("tarball is empty".into());
    }
    Ok(())
}

pub fn write_mode(p: &Path, body: &[u8], mode: u32) -> std::io::Result<()> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(mode);
    }
    let _ = mode;
    let mut f = o.open(p)?;
    f.write_all(body)
}

struct SysTar {
    bin: Option<std::path::PathBuf>,
    flags: std::sync::Mutex<Vec<String>>,
}

fn sys_tar() -> &'static SysTar {
    static T: OnceLock<SysTar> = OnceLock::new();
    T.get_or_init(|| {
        let bin = super::replay::look_path("tar");
        let mut flags = Vec::new();
        if let Some(b) = &bin {
            let out = std::process::Command::new(b).arg("--help").output();
            let help = out
                .map(|o| {
                    let mut s = String::from_utf8_lossy(&o.stdout).into_owned();
                    s.push_str(&String::from_utf8_lossy(&o.stderr));
                    s
                })
                .unwrap_or_default();
            let bsd = help.contains("bsdtar") || help.contains("libarchive");
            for f in ["--no-same-owner", "--no-same-permissions"] {
                if help.contains(f) || bsd {
                    flags.push(f.to_string());
                }
            }
        }
        SysTar {
            bin,
            flags: std::sync::Mutex::new(flags),
        }
    })
}

fn run_tar(bin: &Path, data: &[u8], dest: &Path, flags: &[String]) -> Result<(), String> {
    let mut c = std::process::Command::new(bin);
    c.args(["-x", "-z", "-f", "-", "--strip-components=1"])
        .args(flags)
        .current_dir(dest)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    let mut stdin = child.stdin.take().unwrap();
    let data = data.to_vec();
    let w = std::thread::spawn(move || {
        let _ = stdin.write_all(&data);
    });
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let _ = w.join();
    if !out.status.success() {
        return Err(format!(
            "{}: {}: {}",
            bin.display(),
            super::rtd::exit_string(&out.status),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(())
}

/// extractWithTar: Ok(false) when there is no usable tar.
fn extract_with_tar(data: &[u8], dest: &Path) -> Result<bool, String> {
    let t = sys_tar();
    let Some(bin) = &t.bin else { return Ok(false) };
    if std::fs::create_dir_all(dest).is_err() {
        return Ok(false);
    }
    let flags = t.flags.lock().unwrap().clone();
    if run_tar(bin, data, dest, &flags).is_err() {
        if flags.is_empty() || run_tar(bin, data, dest, &[]).is_err() {
            return Ok(false);
        }
        t.flags.lock().unwrap().clear();
    }
    if let Err(e) = verify_tree(dest) {
        let _ = std::fs::remove_dir_all(dest);
        return Err(e);
    }
    Ok(true)
}

/// What tar produced, checked before anything is published from it.
fn verify_tree(dest: &Path) -> Result<(), String> {
    let md = std::fs::symlink_metadata(dest).map_err(|e| e.to_string())?;
    if !md.is_dir() {
        return Err(format!("{} is not a directory", dest.display()));
    }
    let mut odd = Vec::new();
    let mut kept = 0usize;
    fn walk(p: &Path, odd: &mut Vec<std::path::PathBuf>, kept: &mut usize) -> Result<(), String> {
        for e in std::fs::read_dir(p).map_err(|e| e.to_string())? {
            let e = e.map_err(|e| e.to_string())?;
            let ft = e.file_type().map_err(|e| e.to_string())?;
            if ft.is_dir() {
                *kept += 1;
                walk(&e.path(), odd, kept)?;
            } else if ft.is_file() {
                *kept += 1;
            } else {
                odd.push(e.path());
            }
        }
        Ok(())
    }
    walk(dest, &mut odd, &mut kept)?;
    for p in odd {
        let r = if p.is_dir() && !std::fs::symlink_metadata(&p).map(|m| m.file_type().is_symlink()).unwrap_or(false) {
            std::fs::remove_dir_all(&p)
        } else {
            std::fs::remove_file(&p)
        };
        r.map_err(|e| format!("remove {}: {}", p.display(), e))?;
    }
    if kept == 0 {
        return Err(format!("{} holds no files", dest.display()));
    }
    Ok(())
}

/// extractPackage: the system tar, else the in-process reader.
pub fn extract_package(data: &[u8], dest: &Path) -> Result<(), String> {
    let start = std::time::Instant::now();
    let ok = extract_with_tar(data, dest)?;
    if !ok {
        extract_tgz(data, dest)?;
    }
    super::report::add_extract(start.elapsed());
    Ok(())
}
