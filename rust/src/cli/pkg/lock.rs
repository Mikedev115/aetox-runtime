//! The lockfile (internal/pkg/lock.go): package-lock v3's "packages" map,
//! keyed by install path. Ours is aetox-packages.lock.json; npm's
//! package-lock.json is read the same way.

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::collections::{BTreeMap, HashSet};

use super::registry::{PeerMeta, StrMap};
use super::resolve::{satisfies, sort_paths, Manifest, Tree};
use super::workspace::{local_spec_path, Workspace};
use crate::cli::go_quote;

pub const LOCK_FILE_NAME: &str = "aetox-packages.lock.json";
pub const NPM_LOCK_FILE_NAME: &str = "package-lock.json";
pub const LOCKFILE_VERSION: i64 = 3;

fn f(b: &bool) -> bool {
    !*b
}
fn e(s: &str) -> bool {
    s.is_empty()
}

#[derive(Serialize, Deserialize, Default)]
pub struct Lockfile {
    #[serde(default, skip_serializing_if = "String::is_empty", deserialize_with = "ns")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty", deserialize_with = "ns")]
    pub version: String,
    #[serde(default, rename = "lockfileVersion")]
    pub lockfile_version: i64,
    #[serde(default)]
    pub requires: bool,
    #[serde(default)]
    pub packages: BTreeMap<String, LockPackage>,
}

fn ns<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}
fn nb<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(Option::<bool>::deserialize(d)?.unwrap_or_default())
}

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct LockPackage {
    #[serde(default, skip_serializing_if = "e", deserialize_with = "ns")]
    pub name: String,
    #[serde(default, skip_serializing_if = "e", deserialize_with = "ns")]
    pub version: String,
    #[serde(default, skip_serializing_if = "e", deserialize_with = "ns")]
    pub resolved: String,
    #[serde(default, skip_serializing_if = "e", deserialize_with = "ns")]
    pub integrity: String,
    #[serde(default, skip_serializing_if = "f", deserialize_with = "nb")]
    pub link: bool,
    #[serde(default, skip_serializing_if = "f", deserialize_with = "nb")]
    pub dev: bool,
    #[serde(default, skip_serializing_if = "f", deserialize_with = "nb")]
    pub optional: bool,
    #[serde(default, rename = "devOptional", skip_serializing_if = "f", deserialize_with = "nb")]
    pub dev_optional: bool,
    #[serde(default, skip_serializing_if = "f", deserialize_with = "nb")]
    pub peer: bool,
    #[serde(default, rename = "hasInstallScript", skip_serializing_if = "f", deserialize_with = "nb")]
    pub has_install_script: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bin: Option<Box<RawValue>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engines: Option<StrMap>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub libc: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dependencies: Option<StrMap>,
    #[serde(default, rename = "devDependencies", skip_serializing_if = "Option::is_none")]
    pub dev_dependencies: Option<StrMap>,
    #[serde(default, rename = "optionalDependencies", skip_serializing_if = "Option::is_none")]
    pub optional_dependencies: Option<StrMap>,
    #[serde(default, rename = "peerDependencies", skip_serializing_if = "Option::is_none")]
    pub peer_dependencies: Option<StrMap>,
    #[serde(default, rename = "peerDependenciesMeta", skip_serializing_if = "Option::is_none")]
    pub peer_dependencies_meta: Option<BTreeMap<String, PeerMeta>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspaces: Option<Vec<String>>,
}

static EMPTY: std::sync::OnceLock<StrMap> = std::sync::OnceLock::new();
fn or_empty(m: &Option<StrMap>) -> &StrMap {
    m.as_ref().unwrap_or_else(|| EMPTY.get_or_init(StrMap::new))
}

impl LockPackage {
    pub fn deps(&self) -> &StrMap {
        or_empty(&self.dependencies)
    }
    /// Normalise what Go's omitempty would have dropped on write: an empty
    /// map or list is absent, a null raw value is absent.
    fn normalise(&mut self) {
        if self.bin.as_ref().is_some_and(|b| b.get() == "null") {
            self.bin = None;
        }
        for m in [
            &mut self.engines,
            &mut self.dependencies,
            &mut self.dev_dependencies,
            &mut self.optional_dependencies,
            &mut self.peer_dependencies,
        ] {
            if m.as_ref().is_some_and(|m| m.is_empty()) {
                *m = None;
            }
        }
        for v in [&mut self.os, &mut self.cpu, &mut self.libc, &mut self.workspaces] {
            if v.as_ref().is_some_and(|v| v.is_empty()) {
                *v = None;
            }
        }
        if self.peer_dependencies_meta.as_ref().is_some_and(|m| m.is_empty()) {
            self.peer_dependencies_meta = None;
        }
    }

    /// bin name -> script, from npm's two spellings of the field.
    pub fn bin_path(&self, pkg_name: &str) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        let Some(b) = &self.bin else { return out };
        if let Ok(one) = serde_json::from_str::<String>(b.get()) {
            out.insert(short_name(pkg_name).to_string(), one);
            return out;
        }
        if let Ok(Some(many)) = serde_json::from_str::<Option<BTreeMap<String, String>>>(b.get()) {
            out.extend(many);
        }
        out
    }
}

pub fn short_name(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

pub fn pkg_dir_name(p: &str) -> String {
    const SEP: &str = "/node_modules/";
    if let Some(i) = p.rfind(SEP) {
        return p[i + SEP.len()..].to_string();
    }
    p.strip_prefix("node_modules/").unwrap_or(p).to_string()
}

pub fn read_lockfile(p: &str) -> Result<Lockfile, String> {
    let b = std::fs::read(p).map_err(|er| format!("read {}: {}", p, crate::cli::io_err(std::path::Path::new(p), er)))?;
    let mut lf: Lockfile =
        serde_json::from_slice(&b).map_err(|er| format!("{} is not a package-lock v3 document: {}", p, er))?;
    for v in lf.packages.values_mut() {
        v.normalise();
    }
    if lf.lockfile_version < 2 || lf.lockfile_version > LOCKFILE_VERSION {
        if lf.lockfile_version == 1 {
            return Err(format!(
                "{} is lockfile v1, which records no install tree; regenerate it with `npm install --package-lock-only`",
                p
            ));
        }
        return Err(format!("{} is lockfile v{}, want v{}", p, lf.lockfile_version, LOCKFILE_VERSION));
    }
    if lf.packages.is_empty() {
        return Err(format!("{} has no packages map", p));
    }
    if !lf.packages.contains_key("") {
        return Err(format!("{} has no root entry", p));
    }
    let mut linked = HashSet::new();
    for (k, pkg) in &lf.packages {
        if !pkg.link {
            continue;
        }
        if !install_path(k) {
            return Err(format!("{}: a link entry must sit in a node_modules, not at {}", p, go_quote(k)));
        }
        if pkg.resolved.is_empty() {
            return Err(format!("{}: a link entry with no directory to point at", p));
        }
        linked.insert(clean_link_target(&pkg.resolved));
    }
    for (k, pkg) in &lf.packages {
        if !valid_lock_path(k) {
            return Err(format!("{}: {} is not a path this installer writes", p, go_quote(k)));
        }
        if k.is_empty() || pkg.link {
            continue;
        }
        if !install_path(k) && !linked.contains(k) {
            return Err(format!("{}: {} is outside node_modules and is no link's target", p, go_quote(k)));
        }
        if pkg.version.is_empty() {
            return Err(format!("{}: {} has no version", p, k));
        }
        if !crate::cli::npmfetch::pkg_version_ok(&pkg.version) {
            return Err(format!(
                "{}: {} has version {}, which is not a version",
                p,
                k,
                go_quote(&pkg.version)
            ));
        }
        if !pkg.integrity.is_empty() && !pkg.integrity.starts_with("sha512-") {
            return Err(format!(
                "{}: {} has integrity {}, want sha512-<base64>",
                p,
                k,
                go_quote(&pkg.integrity)
            ));
        }
    }
    Ok(lf)
}

pub fn write_lockfile(p: &str, lf: &Lockfile) -> Result<(), String> {
    let mut b = crate::cli::json_indent(lf).into_bytes();
    b.push(b'\n');
    crate::cli::npmfetch::write_atomic(p, &b, 0o644)
}

impl Lockfile {
    pub fn paths(&self) -> Vec<String> {
        let mut out: Vec<String> = self.packages.keys().filter(|k| !k.is_empty()).cloned().collect();
        sort_paths(&mut out);
        out
    }

    fn answer(&self, dir: &str, name: &str) -> Option<&LockPackage> {
        if !dir.is_empty() {
            if let Some(p) = self.packages.get(&format!("{}/node_modules/{}", dir, name)) {
                return Some(p);
            }
        }
        self.packages.get(&format!("node_modules/{}", name))
    }

    pub fn check_sync(&self, m: &Manifest, ws: &[Workspace]) -> Result<(), String> {
        if !self.packages.contains_key("") {
            return Err(format!("{} has no root entry", LOCK_FILE_NAME));
        }
        let mut missing: Vec<String> = Vec::new();
        let mut wrong: Vec<String> = Vec::new();
        let check = |deps: &StrMap, dir: &str, missing: &mut Vec<String>, wrong: &mut Vec<String>| {
            for (name, spec) in deps {
                let Some(node) = self.answer(dir, name) else {
                    missing.push(format!("{}@{}", name, spec));
                    continue;
                };
                if node.link {
                    if local_spec_path(spec).is_some() || spec.starts_with("workspace:") {
                        continue;
                    }
                    match self.packages.get(&clean_link_target(&node.resolved)) {
                        Some(t) if !t.version.is_empty() => {
                            if let Ok(false) = satisfies(&t.version, spec) {
                                wrong.push(format!("{}@{} does not satisfy {}", name, t.version, spec));
                            }
                        }
                        _ => missing.push(format!("{}@{} (a link with no version behind it)", name, spec)),
                    }
                    continue;
                }
                if node.version.is_empty() {
                    missing.push(format!("{}@{}", name, spec));
                    continue;
                }
                match satisfies(&node.version, spec) {
                    Err(er) => missing.push(format!("{}@{} ({})", name, spec, er)),
                    Ok(false) => wrong.push(format!("{}@{} does not satisfy {}", name, node.version, spec)),
                    Ok(true) => {}
                }
            }
        };
        check(&m.dependencies, "", &mut missing, &mut wrong);
        check(&m.dev_dependencies, "", &mut missing, &mut wrong);
        check(&m.optional_dependencies, "", &mut missing, &mut wrong);
        for w in ws {
            check(&w.manifest.dependencies, &w.dir, &mut missing, &mut wrong);
            check(&w.manifest.dev_dependencies, &w.dir, &mut missing, &mut wrong);
            check(&w.manifest.optional_dependencies, &w.dir, &mut missing, &mut wrong);
            let link = self.packages.get(&format!("node_modules/{}", w.name));
            let ok = link.is_some_and(|l| {
                l.link && clean_link_target(&l.resolved) == crate::cli::tar::clean_slash(&w.dir)
            });
            if !ok {
                missing.push(format!("workspace {}@{} at {}", w.name, w.version, w.dir));
            }
        }
        let mut problems = Vec::new();
        if !missing.is_empty() {
            problems.push(format!("not in the lockfile: {}", missing.join(", ")));
        }
        if !wrong.is_empty() {
            problems.push(format!("out of range: {}", wrong.join(", ")));
        }
        if !problems.is_empty() {
            return Err(format!(
                "package.json and the lockfile are not in sync: {}",
                problems.join("; ")
            ));
        }
        Ok(())
    }
}

pub fn valid_lock_path(p: &str) -> bool {
    if p.is_empty() {
        return true;
    }
    if p.starts_with('/') || p.starts_with('\\') || p.contains(':') || p.contains('\\') {
        return false;
    }
    p.split('/').all(|s| !s.is_empty() && s != "." && s != "..")
}

pub fn install_path(p: &str) -> bool {
    p.is_empty() || p.starts_with("node_modules/") || p.contains("/node_modules/")
}

pub fn clean_link_target(resolved: &str) -> String {
    let t = resolved.strip_prefix("file:").unwrap_or(resolved);
    crate::cli::tar::clean_slash(&crate::cli::to_slash(t))
}

pub fn from_tree(t: &Tree) -> Lockfile {
    let ne = super::resolve::ne;
    let mut lf = Lockfile {
        name: t.manifest.name.clone(),
        version: t.manifest.version.clone(),
        lockfile_version: LOCKFILE_VERSION,
        requires: true,
        packages: BTreeMap::new(),
    };
    lf.packages.insert(
        String::new(),
        LockPackage {
            name: t.manifest.name.clone(),
            version: t.manifest.version.clone(),
            dependencies: ne(&t.manifest.dependencies),
            dev_dependencies: ne(&t.manifest.dev_dependencies),
            optional_dependencies: ne(&t.manifest.optional_dependencies),
            workspaces: if t.patterns.is_empty() { None } else { Some(t.patterns.clone()) },
            ..Default::default()
        },
    );
    for w in &t.workspaces {
        lf.packages.insert(
            w.dir.clone(),
            LockPackage {
                name: w.name.clone(),
                version: w.version.clone(),
                dependencies: ne(&w.manifest.dependencies),
                dev_dependencies: ne(&w.manifest.dev_dependencies),
                optional_dependencies: ne(&w.manifest.optional_dependencies),
                peer_dependencies: ne(&w.manifest.peer_dependencies),
                ..Default::default()
            },
        );
    }
    for p in t.paths() {
        let n = &t.nodes[&p];
        lf.packages.insert(p.clone(), n.lock());
        let Some(m) = (if n.link { n.manifest.as_ref() } else { None }) else { continue };
        if n.dir.starts_with("..") || lf.packages.contains_key(&n.dir) {
            continue;
        }
        let mut entry = LockPackage {
            name: m.name.clone(),
            version: n.version.clone(),
            dependencies: ne(&m.dependencies),
            optional_dependencies: ne(&m.optional_dependencies),
            peer_dependencies: ne(&m.peer_dependencies),
            ..Default::default()
        };
        if t.links.get(&n.dir).is_some_and(|l| l.install_dev) {
            entry.dev_dependencies = ne(&m.dev_dependencies);
        }
        lf.packages.insert(n.dir.clone(), entry);
    }
    lf
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn indent_matches_go() {
        let mut lf = Lockfile {
            name: "x".into(),
            lockfile_version: 3,
            requires: true,
            ..Default::default()
        };
        lf.packages.insert(
            "node_modules/a".into(),
            LockPackage {
                version: "1.0.0".into(),
                bin: Some(RawValue::from_string(r#"{ "a" : "b.js" }"#.into()).unwrap()),
                os: Some(vec!["linux".into()]),
                ..Default::default()
            },
        );
        let s = crate::cli::json_indent(&lf);
        assert_eq!(
            s,
            "{\n  \"name\": \"x\",\n  \"lockfileVersion\": 3,\n  \"requires\": true,\n  \"packages\": {\n    \"node_modules/a\": {\n      \"version\": \"1.0.0\",\n      \"bin\": {\n        \"a\": \"b.js\"\n      },\n      \"os\": [\n        \"linux\"\n      ]\n    }\n  }\n}"
        );
        assert!(valid_lock_path("node_modules/@a/b"));
        assert!(!valid_lock_path("node_modules/../x"));
        assert_eq!(pkg_dir_name("node_modules/a/node_modules/@s/b"), "@s/b");
    }
}
