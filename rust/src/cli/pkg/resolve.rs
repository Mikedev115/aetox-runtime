//! Resolution (internal/pkg/resolve.go): which version an edge gets (the
//! highest the range accepts, Masterminds semver rules), and where its
//! directory goes (hoisting: as high as the names already claimed allow).

use serde::Deserialize;
use serde_json::value::RawValue;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Instant;

use super::lock::LockPackage;
use super::registry::{Client, Dist, RegErr, StrMap, Version};
use super::workspace::{expand_workspaces, local_spec_path, pjoin, Workspace};
use crate::cli::semver;
use crate::cli::{go_quote, report};

#[derive(Deserialize, Default, Clone)]
pub struct Manifest {
    #[serde(default, deserialize_with = "null_str")]
    pub name: String,
    #[serde(default, deserialize_with = "null_str")]
    pub version: String,
    #[serde(default, deserialize_with = "null_map")]
    pub dependencies: StrMap,
    #[serde(default, rename = "devDependencies", deserialize_with = "null_map")]
    pub dev_dependencies: StrMap,
    #[serde(default, rename = "optionalDependencies", deserialize_with = "null_map")]
    pub optional_dependencies: StrMap,
    #[serde(default, rename = "peerDependencies", deserialize_with = "null_map")]
    pub peer_dependencies: StrMap,
    #[serde(default)]
    pub overrides: Option<Box<RawValue>>,
    #[serde(default)]
    pub resolutions: Option<Box<RawValue>>,
    #[serde(default)]
    pub workspaces: Option<Box<RawValue>>,
}

fn null_str<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}
fn null_map<'de, D: serde::Deserializer<'de>>(d: D) -> Result<StrMap, D::Error> {
    Ok(Option::<StrMap>::deserialize(d)?.unwrap_or_default())
}

pub fn read_manifest(p: &str) -> Result<Manifest, String> {
    let b = std::fs::read(p).map_err(|e| format!("read {}: {}", p, crate::cli::io_err(std::path::Path::new(p), e)))?;
    serde_json::from_slice(&b).map_err(|e| format!("{} is not JSON: {}", p, e))
}

pub fn unsupported(name: &str, spec: &str, why: &str) -> String {
    format!("{}@{}: {}", name, spec, why)
}

// ---- overrides ----

#[derive(Clone, Default)]
struct Rule {
    if_spec: String,
    use_: String,
}

#[derive(Default)]
pub struct Overrides {
    global: HashMap<String, Rule>,
    scoped: HashMap<String, HashMap<String, Rule>>,
}

fn split_override_key(key: &str) -> (String, String) {
    match key.rfind('@') {
        Some(i) if i > 0 => (key[..i].to_string(), key[i + 1..].to_string()),
        _ => (key.to_string(), String::new()),
    }
}

pub fn parse_overrides(m: &Manifest) -> Result<Overrides, String> {
    let mut o = Overrides::default();
    if let Some(ov) = &m.overrides {
        let raw: Option<BTreeMap<String, Box<RawValue>>> =
            serde_json::from_str(ov.get()).map_err(|e| format!("package.json overrides: {}", e))?;
        for (key, val) in raw.unwrap_or_default() {
            let (name, if_spec) = split_override_key(&key);
            if let Ok(Some(nested)) = serde_json::from_str::<Option<BTreeMap<String, Box<RawValue>>>>(val.get()) {
                if !nested.is_empty() {
                    for (child, cv) in nested {
                        let use_: String = serde_json::from_str(cv.get()).map_err(|_| {
                            format!("package.json overrides.{}.{}: want a version, got {}", key, child, cv.get())
                        })?;
                        o.set_scoped(&name, &child, &use_);
                    }
                    continue;
                }
            }
            let use_: Option<String> = serde_json::from_str(val.get())
                .map_err(|_| format!("package.json overrides.{}: want a version, got {}", key, val.get()))?;
            o.set_global(&name, &if_spec, &use_.unwrap_or_default());
        }
    }
    if let Some(rs) = &m.resolutions {
        let raw: Option<BTreeMap<String, String>> =
            serde_json::from_str(rs.get()).map_err(|e| format!("package.json resolutions: {}", e))?;
        for (key, val) in raw.unwrap_or_default() {
            if let Some((parent, child)) = key.split_once('/') {
                o.set_scoped(parent, child, &val);
                continue;
            }
            o.set_global(&key, "", &val);
        }
    }
    Ok(o)
}

impl Overrides {
    fn set_global(&mut self, name: &str, _if_spec: &str, use_: &str) {
        // Go re-splits the name, so the if-spec of the original key is lost
        // unless the name itself still carries one; keep that behaviour.
        let (name, if_spec) = split_override_key(name);
        self.global.insert(
            name,
            Rule {
                if_spec,
                use_: use_.to_string(),
            },
        );
    }
    fn set_scoped(&mut self, parent: &str, child: &str, use_: &str) {
        self.scoped.entry(parent.to_string()).or_default().insert(
            child.to_string(),
            Rule {
                if_spec: String::new(),
                use_: use_.to_string(),
            },
        );
    }
    fn lookup(&self, parent: &str, name: &str) -> Option<Rule> {
        if let Some(m) = self.scoped.get(parent) {
            if let Some(r) = m.get(name) {
                return Some(r.clone());
            }
        }
        self.global.get(name).cloned()
    }
}

// ---- resolver ----

pub fn unsupported_spec(name: &str, spec: &str) -> Result<(), String> {
    for prefix in [
        "git:", "git+", "github:", "gitlab:", "bitbucket:", "http:", "https:", "npm:", "portal:", "patch:", "link:",
    ] {
        if spec.starts_with(prefix) {
            let why = if prefix == "npm:" {
                "aliased packages (npm:) are not installed yet"
            } else {
                "this kind of dependency is not installed yet"
            };
            return Err(unsupported(name, spec, why));
        }
    }
    Ok(())
}

/// Whether a concrete version is inside a range. A dist-tag cannot be checked
/// offline and is taken as satisfied.
pub fn satisfies(version: &str, spec: &str) -> Result<bool, String> {
    let v = semver::Version::parse(version).map_err(|_| format!("{} is not a version", go_quote(version)))?;
    let spec = spec.trim();
    if spec.is_empty() {
        return Ok(true);
    }
    unsupported_spec("", spec)?;
    match semver::Constraints::parse(spec) {
        Ok(c) => Ok(c.check(&v)),
        Err(_) => Ok(true),
    }
}

pub struct Resolver {
    pub client: Client,
    pub overrides: Overrides,
    picks: HashMap<String, (Version, Dist)>,
}

impl Resolver {
    pub fn new(client: Client, overrides: Overrides) -> Resolver {
        Resolver {
            client,
            overrides,
            picks: HashMap::new(),
        }
    }

    pub fn pick(&mut self, parent: &str, name: &str, spec: &str) -> Result<(Version, Dist), RegErr> {
        let mut spec = spec.to_string();
        if let Some(rule) = self.overrides.lookup(parent, name) {
            if rule.if_spec.is_empty() {
                spec = rule.use_.clone();
            } else if let Ok((v, _)) = self.pick_one(name, &spec) {
                if satisfies(v.v(), &rule.if_spec).unwrap_or(false) {
                    spec = rule.use_.clone();
                }
            }
        }
        let key = format!("{}\x00{}", name, spec);
        let p = match self.picks.get(&key) {
            Some(p) => p.clone(),
            None => {
                let p = self.pick_one(name, &spec)?;
                self.picks.insert(key, p.clone());
                p
            }
        };
        let deps: Vec<String> = p.0.deps().keys().cloned().collect();
        if !deps.is_empty() {
            self.client.prefetch(&deps);
        }
        Ok(p)
    }

    fn pick_one(&self, name: &str, spec: &str) -> Result<(Version, Dist), RegErr> {
        let mut spec = spec.trim().to_string();
        if spec.is_empty() {
            spec = "*".into();
        }
        unsupported_spec(name, &spec).map_err(RegErr::Other)?;
        let pack = self.client.packument(name)?;
        let constraint = match semver::Constraints::parse(&spec) {
            Ok(c) => c,
            Err(_) => {
                let Some(tag) = pack.dist_tags.get(&spec) else {
                    return Err(RegErr::Other(format!(
                        "{}@{}: not a version range, and the registry has no dist-tag {}",
                        name,
                        spec,
                        go_quote(&spec)
                    )));
                };
                let Some(rec) = pack.versions.get(tag) else {
                    return Err(RegErr::Other(format!(
                        "{}: dist-tag {} points at {}, which the registry does not publish",
                        name, spec, tag
                    )));
                };
                let d = rec.info().map_err(RegErr::Other)?;
                return Ok((rec.clone(), d));
            }
        };
        let mut best: Option<(&Version, semver::Version, &String)> = None;
        for (version, rec) in &pack.versions {
            let Ok(v) = semver::Version::parse(version) else { continue };
            if !constraint.check(&v) {
                continue;
            }
            let better = match &best {
                None => true,
                Some((_, bv, bs)) => {
                    let c = v.compare(bv);
                    // equal precedence: keep the lexically smaller key so the
                    // answer does not hang on map order
                    c > 0 || (c == 0 && version < *bs)
                }
            };
            if better {
                best = Some((rec, v, version));
            }
        }
        let Some((rec, _, _)) = best else {
            return Err(RegErr::NotFound(format!("{}@{}", name, spec)));
        };
        let d = rec.info().map_err(|e| RegErr::Other(format!("{}@{}: {}", name, rec.v(), e)))?;
        Ok((rec.clone(), d))
    }
}

// ---- the tree ----

#[derive(Clone, Copy, Default)]
pub struct Flags {
    pub dev: bool,
    pub optional: bool,
    pub peer: bool,
}

#[derive(Clone)]
pub struct LinkTarget {
    pub name: String,
    pub version: String,
    pub dir: String,
    pub manifest: Arc<Manifest>,
    pub install_dev: bool,
}

#[derive(Clone)]
pub struct Node {
    pub name: String,
    pub version: String,
    pub rec: Option<Version>,
    pub dist: Dist,
    pub dev: bool,
    pub optional: bool,
    pub peer: bool,
    pub link: bool,
    pub dir: String,
    pub manifest: Option<Arc<Manifest>>,
    pub children: BTreeMap<String, String>,
}

pub struct Tree {
    pub manifest: Arc<Manifest>,
    pub nodes: HashMap<String, Node>,
    pub root: String,
    pub workspaces: Vec<Workspace>,
    pub patterns: Vec<String>,
    levels: HashMap<String, HashMap<String, String>>,
    pub links: HashMap<String, LinkTarget>,
    link_nodes: HashMap<String, String>,
    ws_by_name: HashMap<String, Workspace>,
    pub res: Resolver,
    queue: std::collections::VecDeque<String>,
    expanded: std::collections::HashSet<String>,
}

fn err_s(e: RegErr) -> String {
    e.to_string()
}

impl Tree {
    pub fn new(m: Arc<Manifest>, res: Resolver, root: &str) -> Tree {
        let mut levels = HashMap::new();
        levels.insert(String::new(), HashMap::new());
        Tree {
            manifest: m,
            nodes: HashMap::new(),
            root: root.to_string(),
            workspaces: Vec::new(),
            patterns: Vec::new(),
            levels,
            links: HashMap::new(),
            link_nodes: HashMap::new(),
            ws_by_name: HashMap::new(),
            res,
            queue: Default::default(),
            expanded: Default::default(),
        }
    }

    pub fn build(&mut self) -> Result<(), String> {
        let start = Instant::now();
        let r = self.build_inner();
        self.res.client.wait();
        report::add_resolve(start.elapsed());
        r
    }

    fn build_inner(&mut self) -> Result<(), String> {
        self.load_workspaces()?;
        let m = self.manifest.clone();
        for (name, spec) in &m.dependencies {
            self.add("", name, spec, Flags::default())?;
        }
        for (name, spec) in &m.dev_dependencies {
            if m.dependencies.contains_key(name) {
                continue;
            }
            self.add(
                "",
                name,
                spec,
                Flags {
                    dev: true,
                    ..Default::default()
                },
            )?;
        }
        for (name, spec) in &m.optional_dependencies {
            if m.dependencies.contains_key(name) {
                continue;
            }
            self.add(
                "",
                name,
                spec,
                Flags {
                    optional: true,
                    ..Default::default()
                },
            )?;
        }
        self.drain()?;
        self.peers()
    }

    fn load_workspaces(&mut self) -> Result<(), String> {
        let pats = self.manifest.workspace_patterns()?;
        self.patterns = pats.clone();
        if pats.is_empty() {
            return Ok(());
        }
        if self.root.is_empty() {
            return Err("package.json declares workspaces, and the tree was built without the project directory".into());
        }
        let ws = expand_workspaces(&self.root, &pats)?;
        self.workspaces = ws.clone();
        for w in &ws {
            if let Some(prev) = self.ws_by_name.get(&w.name) {
                return Err(format!("workspaces {} and {} are both named {}", prev.dir, w.dir, w.name));
            }
            self.ws_by_name.insert(w.name.clone(), w.clone());
            self.links.insert(
                w.dir.clone(),
                LinkTarget {
                    name: w.name.clone(),
                    version: w.version.clone(),
                    dir: w.dir.clone(),
                    manifest: w.manifest.clone(),
                    install_dev: true,
                },
            );
        }
        for w in &ws {
            let tgt = self.links[&w.dir].clone();
            if let Some(cur) = self.levels[""].get(&tgt.name) {
                if let Some(n) = self.nodes.get(cur) {
                    if n.link && n.dir == tgt.dir {
                        continue;
                    }
                }
                return Err(format!(
                    "workspace {} is named {}, and so is the dependency already at node_modules/{}; npm cannot install both",
                    tgt.dir, tgt.name, tgt.name
                ));
            }
            self.add_link("", &tgt.name.clone(), &tgt, Flags::default());
        }
        Ok(())
    }

    fn drain(&mut self) -> Result<(), String> {
        while let Some(p) = self.queue.pop_front() {
            if !self.expanded.insert(p.clone()) {
                continue;
            }
            let Some(n) = self.nodes.get(&p) else { continue };
            let (parent, deps, opt, dev, ndev) = if n.link {
                let m = n.manifest.clone().unwrap_or_default();
                let dev = if self.links.get(&n.dir).is_some_and(|t| t.install_dev) {
                    m.dev_dependencies.clone()
                } else {
                    StrMap::new()
                };
                (n.dir.clone(), m.dependencies.clone(), m.optional_dependencies.clone(), dev, n.dev)
            } else {
                let r = n.rec.as_ref().unwrap();
                (p.clone(), r.deps().clone(), r.optional().clone(), StrMap::new(), n.dev)
            };
            for (name, spec) in &deps {
                self.add(
                    &parent,
                    name,
                    spec,
                    Flags {
                        dev: ndev,
                        ..Default::default()
                    },
                )?;
            }
            for (name, spec) in &dev {
                if deps.contains_key(name) {
                    continue;
                }
                self.add(
                    &parent,
                    name,
                    spec,
                    Flags {
                        dev: true,
                        ..Default::default()
                    },
                )?;
            }
            for (name, spec) in &opt {
                if deps.contains_key(name) {
                    continue;
                }
                self.add(
                    &parent,
                    name,
                    spec,
                    Flags {
                        dev: ndev,
                        optional: true,
                        ..Default::default()
                    },
                )?;
            }
        }
        Ok(())
    }

    fn add(&mut self, parent: &str, name: &str, spec: &str, f: Flags) -> Result<Option<String>, String> {
        let tgt = match self.link_for(parent, name, spec) {
            Ok(t) => t,
            Err(e) => {
                if f.optional {
                    return Ok(None);
                }
                return Err(e);
            }
        };
        if let Some(tgt) = tgt {
            return Ok(Some(self.add_link(parent, name, &tgt, f)));
        }
        let pn = self.parent_name(parent);
        let (rec, dist) = match self.res.pick(&pn, name, spec) {
            Ok(r) => r,
            Err(e) => {
                if f.optional {
                    return Ok(None);
                }
                return Err(err_s(e));
            }
        };
        let version = rec.v().to_string();
        let p = self.place(parent, name, &version);
        if let Some(n) = self.nodes.get_mut(&p) {
            n.dev |= f.dev;
            n.optional |= f.optional;
            n.peer |= f.peer;
            self.edge(parent, name, &p);
            return Ok(Some(p));
        }
        self.nodes.insert(
            p.clone(),
            Node {
                name: name.into(),
                version,
                rec: Some(rec),
                dist,
                dev: f.dev,
                optional: f.optional,
                peer: f.peer,
                link: false,
                dir: String::new(),
                manifest: None,
                children: BTreeMap::new(),
            },
        );
        self.queue.push_back(p.clone());
        self.edge(parent, name, &p);
        Ok(Some(p))
    }

    fn add_link(&mut self, parent: &str, name: &str, tgt: &LinkTarget, f: Flags) -> String {
        let p = self.place(parent, name, &tgt.version);
        if let Some(n) = self.nodes.get_mut(&p) {
            n.dev |= f.dev;
            n.optional |= f.optional;
            n.peer |= f.peer;
            self.edge(parent, name, &p);
            return p;
        }
        self.nodes.insert(
            p.clone(),
            Node {
                name: name.into(),
                version: tgt.version.clone(),
                rec: None,
                dist: Dist::default(),
                dev: f.dev,
                optional: f.optional,
                peer: f.peer,
                link: true,
                dir: tgt.dir.clone(),
                manifest: Some(tgt.manifest.clone()),
                children: BTreeMap::new(),
            },
        );
        self.link_nodes.insert(tgt.dir.clone(), p.clone());
        self.queue.push_back(p.clone());
        self.edge(parent, name, &p);
        p
    }

    fn link_for(&mut self, parent: &str, name: &str, spec: &str) -> Result<Option<LinkTarget>, String> {
        if let Some(rel) = local_spec_path(spec) {
            let from = self.dir_of(parent);
            return self.local_target(&from, name, spec, &rel).map(Some);
        }
        let Some(ws) = self.ws_by_name.get(name).cloned() else {
            if spec.starts_with("workspace:") {
                return Err(unsupported(name, spec, "no workspace in this project has that name"));
            }
            return Ok(None);
        };
        if let Some(want) = spec.strip_prefix("workspace:") {
            if !workspace_accepts(want, &ws.version) {
                return Err(format!("{}@{}: workspace {} holds version {}", name, spec, ws.dir, ws.version));
            }
            return Ok(self.links.get(&ws.dir).cloned());
        }
        match satisfies(&ws.version, spec) {
            Ok(true) => Ok(self.links.get(&ws.dir).cloned()),
            _ => Ok(None),
        }
    }

    fn local_target(&mut self, from: &str, name: &str, spec: &str, rel: &str) -> Result<LinkTarget, String> {
        if self.root.is_empty() {
            return Err(unsupported(
                name,
                spec,
                "a directory can only be linked into a project whose root is known",
            ));
        }
        let rel_slash = crate::cli::to_slash(rel);
        let mut dir = crate::cli::tar::clean_slash(&pjoin(&[from, &rel_slash]));
        if dir.is_empty() {
            dir = ".".into();
        }
        let mut abs = crate::cli::join(&[&self.root, &dir.replace('/', std::path::MAIN_SEPARATOR_STR)]);
        if super::workspace::is_abs(rel) {
            abs = rel.to_string();
            dir = match crate::cli::rel(&self.root, rel) {
                Ok(d) => crate::cli::to_slash(&d),
                Err(_) => crate::cli::to_slash(rel),
            };
        }
        if let Some(t) = self.links.get(&dir) {
            return Ok(t.clone());
        }
        let m = read_manifest(&crate::cli::join(&[&abs, "package.json"]))
            .map_err(|_| format!("{}@{} names {}, which holds no package.json", name, spec, dir))?;
        let v = if m.version.is_empty() { "0.0.0".to_string() } else { m.version.clone() };
        let tgt = LinkTarget {
            name: name.into(),
            version: v,
            dir: dir.clone(),
            manifest: Arc::new(m),
            install_dev: false,
        };
        self.links.insert(dir, tgt.clone());
        Ok(tgt)
    }

    fn dir_of(&self, parent: &str) -> String {
        if parent.is_empty() {
            return String::new();
        }
        match self.nodes.get(parent) {
            Some(n) if n.link => n.dir.clone(),
            _ => parent.to_string(),
        }
    }

    fn edge(&mut self, parent: &str, name: &str, p: &str) {
        if parent.is_empty() {
            return;
        }
        if let Some(n) = self.nodes.get_mut(parent) {
            n.children.insert(name.into(), p.into());
            return;
        }
        if let Some(np) = self.link_nodes.get(parent).cloned() {
            if let Some(n) = self.nodes.get_mut(&np) {
                n.children.insert(name.into(), p.into());
            }
        }
    }

    fn parent_name(&self, p: &str) -> String {
        if p.is_empty() {
            return self.manifest.name.clone();
        }
        if let Some(n) = self.nodes.get(p) {
            return n.name.clone();
        }
        if let Some(t) = self.links.get(p) {
            if !t.manifest.name.is_empty() {
                return t.manifest.name.clone();
            }
        }
        super::lock::pkg_dir_name(p)
    }

    fn version_at(&self, p: &str) -> Option<&str> {
        self.nodes.get(p).map(|n| n.version.as_str())
    }

    fn place(&mut self, parent: &str, name: &str, version: &str) -> String {
        for lvl in levels_of(parent) {
            let cur = self.levels.get(&lvl).and_then(|m| m.get(name)).cloned();
            if let Some(cur) = cur {
                if self.version_at(&cur) == Some(version) {
                    return cur;
                }
                continue;
            }
            let p = pjoin(&[&lvl, "node_modules", name]);
            self.levels.entry(lvl).or_default().insert(name.into(), p.clone());
            return p;
        }
        let mut lvl = parent.to_string();
        while let Some(cur) = self.levels.get(&lvl).and_then(|m| m.get(name)).cloned() {
            if self.version_at(&cur) == Some(version) {
                return cur;
            }
            lvl = cur;
        }
        let p = pjoin(&[&lvl, "node_modules", name]);
        self.levels.entry(lvl).or_default().insert(name.into(), p.clone());
        p
    }

    fn peers(&mut self) -> Result<(), String> {
        for _ in 0..10 {
            let mut added = false;
            for p in self.paths() {
                let n = &self.nodes[&p];
                if n.link {
                    continue;
                }
                let rec = n.rec.clone().unwrap();
                let ndev = n.dev;
                for (name, spec) in rec.peers() {
                    let optional = rec
                        .peer_dependencies_meta
                        .as_ref()
                        .and_then(|m| m.get(name))
                        .map(|m| m.optional)
                        .unwrap_or(false);
                    let (done, found) = self.peer_state(&p, name, spec);
                    if done || (optional && !found) {
                        continue;
                    }
                    let before = self.nodes.len();
                    self.add(
                        &p,
                        name,
                        spec,
                        Flags {
                            dev: ndev,
                            peer: true,
                            optional,
                        },
                    )?;
                    if self.nodes.len() > before {
                        added = true;
                    }
                }
            }
            self.drain()?;
            if !added {
                return Ok(());
            }
        }
        Ok(())
    }

    fn peer_state(&self, p: &str, name: &str, spec: &str) -> (bool, bool) {
        for lvl in levels_of(p).iter().rev() {
            let Some(cur) = self.levels.get(lvl).and_then(|m| m.get(name)) else { continue };
            let Some(n) = self.nodes.get(cur) else { return (false, true) };
            return (satisfies(&n.version, spec).unwrap_or(false), true);
        }
        (false, false)
    }

    pub fn paths(&self) -> Vec<String> {
        let mut out: Vec<String> = self.nodes.keys().cloned().collect();
        sort_paths(&mut out);
        out
    }
}

pub fn sort_paths(out: &mut [String]) {
    out.sort_by(|a, b| {
        let (da, db) = (a.matches('/').count(), b.matches('/').count());
        da.cmp(&db).then_with(|| a.cmp(b))
    });
}

fn workspace_accepts(want: &str, version: &str) -> bool {
    match want.trim() {
        "" | "*" | "^" | "~" => true,
        w => satisfies(version, w).unwrap_or(false),
    }
}

pub fn levels_of(parent: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    if parent.is_empty() {
        return out;
    }
    let mut parts = parent.split("/node_modules/");
    let mut cur = parts.next().unwrap_or("").to_string();
    out.push(cur.clone());
    for part in parts {
        cur = format!("{}/node_modules/{}", cur, part);
        out.push(cur.clone());
    }
    out
}

fn non_empty(m: &StrMap) -> Option<StrMap> {
    if m.is_empty() {
        None
    } else {
        Some(m.clone())
    }
}

impl Node {
    pub fn lock(&self) -> LockPackage {
        if self.link {
            return LockPackage {
                resolved: self.dir.clone(),
                link: true,
                ..Default::default()
            };
        }
        let r = self.rec.as_ref().unwrap();
        LockPackage {
            name: self.name.clone(),
            version: self.version.clone(),
            resolved: self.dist.tarball.clone(),
            integrity: self.dist.integrity.clone(),
            dev: self.dev,
            optional: self.optional,
            dev_optional: self.dev && self.optional,
            peer: self.peer,
            bin: r.bin_raw().map(|b| b.to_owned()),
            engines: r.engines.clone().filter(|m| !m.is_empty()),
            os: r.os.clone().filter(|v| !v.is_empty()),
            cpu: r.cpu.clone().filter(|v| !v.is_empty()),
            libc: r.libc.clone().filter(|v| !v.is_empty()),
            dependencies: r.dependencies.as_ref().and_then(non_empty),
            optional_dependencies: r.optional_dependencies.as_ref().and_then(non_empty),
            peer_dependencies: r.peer_dependencies.as_ref().and_then(non_empty),
            peer_dependencies_meta: r.peer_dependencies_meta.clone().filter(|m| !m.is_empty()),
            ..Default::default()
        }
    }
}

pub(super) fn ne(m: &StrMap) -> Option<StrMap> {
    non_empty(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn levels() {
        assert_eq!(levels_of(""), vec![""]);
        assert_eq!(
            levels_of("node_modules/a/node_modules/b"),
            vec!["", "node_modules/a", "node_modules/a/node_modules/b"]
        );
        assert!(satisfies("1.2.3", "^1.0.0").unwrap());
        assert!(!satisfies("2.0.0", "^1.0.0").unwrap());
        assert!(satisfies("2.0.0", "latest").unwrap());
        assert!(satisfies("1.0.0", "git+ssh://x").is_err());
    }
}
