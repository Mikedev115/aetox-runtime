//! The package store (internal/npmfetch): download a tarball, verify its
//! sha512, extract it, record it. `fetch` keeps one flat
//! store/node_modules/<name> tree; `install` keeps packages/<name>/<version>/
//! and hardlinks node_modules trees out of it.

use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256, Sha512};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

pub const DEFAULT_REGISTRY: &str = "https://registry.npmjs.org";
const MAX_TARBALL: usize = 256 << 20;

fn re(p: &str) -> regex::Regex {
    regex::Regex::new(p).unwrap()
}
pub fn pkg_name_ok(s: &str) -> bool {
    static R: OnceLock<regex::Regex> = OnceLock::new();
    R.get_or_init(|| re(r"^(@[a-z0-9][a-z0-9._~-]*/)?[a-z0-9][a-z0-9._~-]*$")).is_match(s)
}
pub fn pkg_version_ok(s: &str) -> bool {
    static R: OnceLock<regex::Regex> = OnceLock::new();
    R.get_or_init(|| re(r"^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$")).is_match(s)
}

#[derive(Deserialize, Clone)]
pub struct LockEntry {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub integrity: String,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct IndexEntry {
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub path: String,
}

#[derive(Serialize)]
pub struct Line {
    pub v: i32,
    pub ev: &'static str,
    pub name: String,
    pub version: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cached: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
}

pub struct Store {
    pub root: String,
    pub registry: String,
    pub refresh: bool,
}

pub fn registry_from_env() -> String {
    let r = std::env::var("AETOX_NPM_REGISTRY").unwrap_or_default();
    let r = if r.is_empty() { DEFAULT_REGISTRY.to_string() } else { r };
    r.strip_suffix('/').map(str::to_string).unwrap_or(r)
}

pub fn open_store(cwd: &str) -> Store {
    Store {
        root: super::join(&[cwd, ".aetox-rt", "store"]),
        registry: registry_from_env(),
        refresh: false,
    }
}

/// Go's json error text is not reproducible; the prefix is what callers read.
fn json_err(e: &serde_json::Error) -> String {
    e.to_string()
}

pub fn read_lock(p: &str) -> Result<Vec<LockEntry>, String> {
    let b = std::fs::read(p).map_err(|e| format!("read {}: {}", p, super::io_err_op("open", Path::new(p), &e)))?;
    let entries: Vec<LockEntry> = serde_json::from_slice(&b)
        .map_err(|e| format!("{} is not a JSON array of {{name,version,integrity}}: {}", p, json_err(&e)))?;
    for (i, e) in entries.iter().enumerate() {
        if !pkg_name_ok(&e.name) {
            return Err(format!("{} entry {}: {} is not an npm package name", p, i, super::go_quote(&e.name)));
        }
        if !pkg_version_ok(&e.version) {
            return Err(format!("{} entry {}: {} is not an npm version", p, i, super::go_quote(&e.version)));
        }
        if e.integrity.is_empty() {
            return Err(format!("{} entry {} needs name, version and integrity", p, i));
        }
        if !e.integrity.starts_with("sha512-") {
            return Err(format!(
                "{}: {} has integrity {}, want sha512-<base64>",
                p,
                e.name,
                super::go_quote(&e.integrity)
            ));
        }
    }
    Ok(entries)
}

impl Store {
    fn index_path(&self) -> String {
        super::join(&[&self.root, "index.json"])
    }

    fn load_index(&self) -> Result<BTreeMap<String, IndexEntry>, String> {
        let p = self.index_path();
        let b = match std::fs::read(&p) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
            Err(e) => return Err(super::io_err_op("open", Path::new(&p), &e)),
        };
        if b.iter().all(|c| c.is_ascii_whitespace()) {
            return Ok(BTreeMap::new());
        }
        serde_json::from_slice(&b).map_err(|e| format!("{} is corrupt: {}", p, json_err(&e)))
    }

    fn save_index(&self, idx: &BTreeMap<String, IndexEntry>) -> Result<(), String> {
        let mut b = super::json_indent(idx).into_bytes();
        b.push(b'\n');
        std::fs::create_dir_all(&self.root).map_err(|e| super::io_err_op("mkdir", Path::new(&self.root), &e))?;
        write_atomic(&self.index_path(), &b, 0o644)
    }

    pub fn fetch(&self, entries: &[LockEntry]) -> (Vec<Line>, Result<(), String>) {
        let mut idx = match self.load_index() {
            Ok(i) => i,
            Err(e) => return (Vec::new(), Err(e)),
        };
        let mut lines = Vec::new();
        let mut failed = Vec::new();
        for e in entries {
            let mut line = Line {
                v: 0,
                ev: "fetch",
                name: e.name.clone(),
                version: e.version.clone(),
                ok: false,
                cached: false,
                error: String::new(),
            };
            let dest = super::join(&[&self.root, "node_modules", &from_slash(&e.name)]);
            if !self.refresh {
                if let Some(cur) = idx.get(&e.name) {
                    if cur.version == e.version && Path::new(&dest).exists() {
                        line.ok = true;
                        line.cached = true;
                        lines.push(line);
                        continue;
                    }
                }
            }
            match self.install(e, &dest) {
                Err(err) => {
                    failed.push(format!("{}: {}", e.name, err));
                    line.error = err;
                    lines.push(line);
                    continue;
                }
                Ok((sum, got)) => {
                    if got != e.version {
                        let err = format!("tarball holds {}@{}, lockfile says {}", e.name, got, e.version);
                        failed.push(format!("{}: {}", e.name, err));
                        line.error = err;
                        lines.push(line);
                        continue;
                    }
                    let base = super::dir(&super::dir(&self.root));
                    let rel = match super::rel(&base, &dest) {
                        Ok(r) => r,
                        Err(er) => return (lines, Err(er)),
                    };
                    idx.insert(
                        e.name.clone(),
                        IndexEntry {
                            version: got,
                            sha256: sum,
                            path: super::to_slash(&rel),
                        },
                    );
                    line.ok = true;
                    lines.push(line);
                }
            }
        }
        if let Err(e) = self.save_index(&idx) {
            return (lines, Err(e));
        }
        if !failed.is_empty() {
            return (lines, Err(failed.join("; ")));
        }
        (lines, Ok(()))
    }

    fn install(&self, e: &LockEntry, dest: &str) -> Result<(String, String), String> {
        let url = tarball_url(&self.registry, &e.name, &e.version);
        let data = download(&url)?;
        let want = e.integrity.strip_prefix("sha512-").unwrap_or(&e.integrity);
        let got = base64::engine::general_purpose::STANDARD.encode(Sha512::digest(&data));
        if got != want {
            return Err(format!(
                "integrity mismatch for {}@{} from {}: want sha512-{}, got sha512-{}",
                e.name, e.version, url, want, got
            ));
        }
        let digest = hex(&Sha256::digest(&data));
        let tmp = self.tmp_dir(&e.name)?;
        let _g = RemoveOnDrop(tmp.clone());
        super::tar::extract_package(&data, Path::new(&tmp))?;
        let version = package_version(&tmp).map_err(|x| format!("{}: {}", e.name, x))?;
        let parent = super::dir(dest);
        std::fs::create_dir_all(&parent).map_err(|x| super::io_err_op("mkdir", Path::new(&parent), &x))?;
        move_into_place(&tmp, dest).map_err(|x| format!("move {} into place: {}", e.name, x))?;
        Ok((digest, version))
    }

    fn tmp_dir(&self, name: &str) -> Result<String, String> {
        let t = super::join(&[&self.root, ".tmp"]);
        std::fs::create_dir_all(&t).map_err(|x| super::io_err_op("mkdir", Path::new(&t), &x))?;
        super::mkdir_temp(Some(Path::new(&t)), &format!("{}-*", sanitize(name))).map(|p| super::path_string(&p))
    }

    pub fn package_dir(&self, name: &str, version: &str) -> String {
        super::join(&[&self.root, "packages", &from_slash(name), version])
    }
}

struct RemoveOnDrop(String);
impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn from_slash(s: &str) -> String {
    s.replace('/', std::path::MAIN_SEPARATOR_STR)
}

pub fn hex(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        s.push_str(&format!("{:02x}", x));
    }
    s
}

fn package_version(dir: &str) -> Result<String, String> {
    let p = super::join(&[dir, "package.json"]);
    let b = std::fs::read(&p)
        .map_err(|e| format!("no package.json in the tarball: {}", super::io_err_op("open", Path::new(&p), &e)))?;
    #[derive(Deserialize)]
    struct P {
        #[serde(default)]
        version: serde_json::Value,
    }
    let pkg: P = serde_json::from_slice(&b).map_err(|e| format!("package.json is not JSON: {}", json_err(&e)))?;
    match pkg.version {
        serde_json::Value::String(s) if !s.is_empty() => Ok(s),
        serde_json::Value::String(_) | serde_json::Value::Null => Err("package.json has no version".into()),
        _ => Err("package.json is not JSON: json: cannot unmarshal into Go struct field .version of type string".into()),
    }
}

pub fn download(url: &str) -> Result<Vec<u8>, String> {
    let start = Instant::now();
    let resp = super::http::client()
        .get(url, &[("User-Agent", "aetox-rt/0.3.4"), ("Accept", "application/octet-stream")], MAX_TARBALL + 1)
        .map_err(|e| format!("GET {}: {}", url, e))?;
    if resp.status != 200 {
        return Err(format!("GET {}: HTTP {}", url, resp.status));
    }
    if resp.body.len() > MAX_TARBALL {
        return Err(format!("GET {}: larger than {} MB", url, MAX_TARBALL >> 20));
    }
    super::report::add_fetch(start.elapsed(), resp.body.len());
    Ok(resp.body)
}

pub fn tarball_url(registry: &str, name: &str, version: &str) -> String {
    let short = name.rsplit('/').next().unwrap_or(name);
    format!("{}/{}/-/{}-{}.tgz", registry, name, short, version)
}

pub fn move_into_place(tmp: &str, dest: &str) -> Result<(), String> {
    remove_all(dest).map_err(|e| super::io_err_op("unlinkat", Path::new(dest), &e))?;
    if std::fs::rename(tmp, dest).is_ok() {
        return Ok(());
    }
    if let Err(e) = copy_tree(Path::new(tmp), Path::new(dest)) {
        let _ = remove_all(dest);
        return Err(e);
    }
    Ok(())
}

/// os.RemoveAll: no error for a missing path, links are removed not followed.
pub fn remove_all(p: &str) -> std::io::Result<()> {
    match std::fs::symlink_metadata(p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(m) => {
            if m.is_dir() {
                std::fs::remove_dir_all(p)
            } else {
                match std::fs::remove_file(p) {
                    Ok(()) => Ok(()),
                    // a directory symlink or junction on Windows
                    Err(_) if cfg!(windows) => std::fs::remove_dir(p),
                    Err(e) => Err(e),
                }
            }
        }
    }
}

pub fn copy_tree(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for e in std::fs::read_dir(src).map_err(|e| e.to_string())? {
        let e = e.map_err(|e| e.to_string())?;
        let ft = e.file_type().map_err(|e| e.to_string())?;
        let target = dst.join(e.file_name());
        if ft.is_dir() {
            copy_tree(&e.path(), &target)?;
        } else if ft.is_file() {
            std::fs::copy(e.path(), &target).map_err(|x| x.to_string())?;
        }
    }
    Ok(())
}

pub fn sanitize(name: &str) -> String {
    // strings.NewReplacer("/", "_", "@", "", "..", "_"): leftmost match, in order
    let mut out = String::new();
    let b = name.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'/' {
            out.push('_');
            i += 1;
        } else if b[i] == b'@' {
            i += 1;
        } else if b[i] == b'.' && i + 1 < b.len() && b[i + 1] == b'.' {
            out.push('_');
            i += 2;
        } else {
            let ch = name[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

pub fn write_atomic(p: &str, b: &[u8], mode: u32) -> Result<(), String> {
    let dir = super::dir(p);
    let base = super::base(p);
    static N: AtomicI64 = AtomicI64::new(0);
    let tmp = super::join(&[
        &dir,
        &format!(".{}.{}{}", base, std::process::id(), N.fetch_add(1, Ordering::Relaxed)),
    ]);
    if let Err(e) = super::tar::write_mode(Path::new(&tmp), b, mode) {
        let _ = std::fs::remove_file(&tmp);
        return Err(super::io_err_op("open", Path::new(&tmp), &e));
    }
    if let Err(e) = std::fs::rename(&tmp, p) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("rename {} {}: {}", tmp, p, super::os_err(&e)));
    }
    Ok(())
}

// ---- the versioned content store (store.go) ----

#[derive(Serialize, Deserialize, Default)]
struct PkgMeta {
    #[serde(default)]
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    integrity: String,
    #[serde(default)]
    sha256: String,
    #[serde(default)]
    files: i64,
    #[serde(default)]
    fetched: String,
}

pub struct Fetcher {
    pub store: Store,
    requests: AtomicI64,
    bytes: AtomicI64,
}

impl Fetcher {
    pub fn new(store: Store) -> Fetcher {
        Fetcher {
            store,
            requests: AtomicI64::new(0),
            bytes: AtomicI64::new(0),
        }
    }

    pub fn stats(&self) -> (i64, i64) {
        (self.requests.load(Ordering::Relaxed), self.bytes.load(Ordering::Relaxed))
    }

    /// name@version's extracted tree, and whether it was already there.
    pub fn ensure(&self, name: &str, version: &str, integrity: &str) -> Result<(String, bool), String> {
        if !pkg_name_ok(name) {
            return Err(format!("{} is not an npm package name", super::go_quote(name)));
        }
        if !pkg_version_ok(version) {
            return Err(format!("{}: {} is not an npm version", name, super::go_quote(version)));
        }
        let mut want = "";
        if !integrity.is_empty() {
            match integrity.strip_prefix("sha512-") {
                Some(w) => want = w,
                None => {
                    return Err(format!(
                        "{}@{}: integrity {} is not sha512-<base64>",
                        name,
                        version,
                        super::go_quote(integrity)
                    ))
                }
            }
        }
        let dest = self.store.package_dir(name, version);
        let meta_path = format!("{}.json", dest);
        if !self.store.refresh {
            if let Ok(b) = std::fs::read(&meta_path) {
                if let Ok(m) = serde_json::from_slice::<PkgMeta>(&b) {
                    if m.version == version
                        && (want.is_empty() || m.integrity == format!("sha512-{}", want))
                        && Path::new(&super::join(&[&dest, "package.json"])).exists()
                    {
                        return Ok((dest, true));
                    }
                }
            }
        }
        let (sum, files) = self.install(name, version, want, &dest)?;
        let m = PkgMeta {
            name: name.into(),
            version: version.into(),
            integrity: if want.is_empty() { String::new() } else { format!("sha512-{}", want) },
            sha256: sum,
            files: files as i64,
            fetched: super::gotime::now_rfc3339(),
        };
        let mut b = super::json_indent(&m).into_bytes();
        b.push(b'\n');
        if std::fs::create_dir_all(super::dir(&meta_path)).is_ok() {
            let _ = write_atomic(&meta_path, &b, 0o644);
        }
        Ok((dest, false))
    }

    fn install(&self, name: &str, version: &str, want: &str, dest: &str) -> Result<(String, usize), String> {
        let url = tarball_url(&self.store.registry, name, version);
        let data = download(&url)?;
        self.requests.fetch_add(1, Ordering::Relaxed);
        self.bytes.fetch_add(data.len() as i64, Ordering::Relaxed);
        let got = base64::engine::general_purpose::STANDARD.encode(Sha512::digest(&data));
        if !want.is_empty() && got != want {
            return Err(format!(
                "integrity mismatch for {}@{} from {}: want sha512-{}, got sha512-{}",
                name, version, url, want, got
            ));
        }
        let digest = hex(&Sha256::digest(&data));
        let tmp = self.store.tmp_dir(name)?;
        let _g = RemoveOnDrop(tmp.clone());
        super::tar::extract_package(&data, Path::new(&tmp))?;
        let claimed = package_version(&tmp).map_err(|x| format!("{}: {}", name, x))?;
        if claimed != version {
            return Err(format!("tarball of {} holds {}, wanted {}", name, claimed, version));
        }
        let n = count_files(Path::new(&tmp)).map_err(|e| e.to_string())?;
        let parent = super::dir(dest);
        std::fs::create_dir_all(&parent).map_err(|x| super::io_err_op("mkdir", Path::new(&parent), &x))?;
        move_into_place(&tmp, dest).map_err(|x| format!("move {} into place: {}", name, x))?;
        Ok((digest, n))
    }
}

pub fn count_files(dir: &Path) -> std::io::Result<usize> {
    let mut n = 0;
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        if e.file_type()?.is_dir() {
            n += count_files(&e.path())?;
        } else {
            n += 1;
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_urls() {
        assert!(pkg_name_ok("@types/node"));
        assert!(!pkg_name_ok("../x"));
        assert!(pkg_version_ok("1.2.3-beta.1+b"));
        assert_eq!(
            tarball_url("https://r", "@types/node", "1.0.0"),
            "https://r/@types/node/-/node-1.0.0.tgz"
        );
        assert_eq!(sanitize("@a/b..c"), "a_b_c");
    }
}
