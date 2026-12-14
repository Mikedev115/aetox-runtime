//! Workspaces and `file:` directories (internal/pkg/workspace.go): packages
//! the project's own tree already holds, linked into node_modules.

use super::resolve::{read_manifest, Manifest};
use crate::cli::join;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone)]
pub struct Workspace {
    pub name: String,
    pub version: String,
    pub dir: String,
    pub manifest: Arc<Manifest>,
}

impl Manifest {
    pub fn workspace_patterns(&self) -> Result<Vec<String>, String> {
        let raw = match &self.workspaces {
            Some(r) => r.get().trim().to_string(),
            None => return Ok(Vec::new()),
        };
        if raw.is_empty() || raw == "null" {
            return Ok(Vec::new());
        }
        if let Ok(list) = serde_json::from_str::<Option<Vec<String>>>(&raw) {
            return Ok(list.unwrap_or_default());
        }
        #[derive(serde::Deserialize)]
        struct Obj {
            #[serde(default)]
            packages: Option<Vec<String>>,
        }
        match serde_json::from_str::<Obj>(&raw) {
            Ok(o) => Ok(o.packages.unwrap_or_default()),
            Err(_) => Err(format!(
                "package.json workspaces: want a list or {{\"packages\": [...]}}, got {}",
                raw
            )),
        }
    }
}

pub fn expand_workspaces(root: &str, patterns: &[String]) -> Result<Vec<Workspace>, String> {
    let mut keep: BTreeMap<String, bool> = BTreeMap::new();
    for raw in patterns {
        let mut p = raw.trim();
        if p.is_empty() {
            continue;
        }
        let neg = p.starts_with('!');
        if neg {
            p = &p[1..];
        }
        let dirs = match_workspace_dirs(root, p)
            .map_err(|e| format!("workspaces {}: {}", crate::cli::go_quote(raw), e))?;
        for d in dirs {
            keep.insert(d, !neg);
        }
    }
    let mut out = Vec::new();
    for (d, ok) in keep {
        if !ok {
            continue;
        }
        let m = read_manifest(&join(&[root, &from_slash(&d), "package.json"]))?;
        if m.name.is_empty() {
            return Err(format!("workspace {} has no name; node_modules cannot link it", d));
        }
        let v = if m.version.is_empty() { "0.0.0".to_string() } else { m.version.clone() };
        out.push(Workspace {
            name: m.name.clone(),
            version: v,
            dir: d,
            manifest: Arc::new(m),
        });
    }
    Ok(out)
}

fn from_slash(s: &str) -> String {
    s.replace('/', std::path::MAIN_SEPARATOR_STR)
}

/// path.Join for slash paths.
pub fn pjoin(parts: &[&str]) -> String {
    let nonempty: Vec<&str> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
    if nonempty.is_empty() {
        return String::new();
    }
    crate::cli::tar::clean_slash(&nonempty.join("/"))
}

fn match_workspace_dirs(root: &str, pattern: &str) -> Result<Vec<String>, String> {
    let mut pat = pattern.trim().replace('\\', if cfg!(windows) { "/" } else { "\\" });
    if let Some(p) = pat.strip_prefix("./") {
        pat = p.to_string();
    }
    if let Some(p) = pat.strip_suffix('/') {
        pat = p.to_string();
    }
    if pat.is_empty() || pat == "." {
        return Ok(Vec::new());
    }
    let segs: Vec<String> = pat.split('/').map(str::to_string).collect();
    let mut out = Vec::new();
    fn walk(root: &str, segs: &[String], rel: &str, i: usize, depth: usize, out: &mut Vec<String>) {
        if depth > 16 {
            return;
        }
        if i == segs.len() {
            if rel.is_empty() {
                return;
            }
            if std::fs::metadata(join(&[root, &from_slash(rel), "package.json"])).is_ok() {
                out.push(rel.to_string());
            }
            return;
        }
        if segs[i] == "**" {
            walk(root, segs, rel, i + 1, depth, out);
            for name in subdirs(root, rel) {
                walk(root, segs, &pjoin(&[rel, &name]), i, depth + 1, out);
            }
            return;
        }
        for name in subdirs(root, rel) {
            if go_match(&segs[i], &name).unwrap_or(false) {
                walk(root, segs, &pjoin(&[rel, &name]), i + 1, depth + 1, out);
            }
        }
    }
    walk(root, &segs, "", 0, 0, &mut out);
    out.sort();
    Ok(out)
}

fn subdirs(root: &str, rel: &str) -> Vec<String> {
    let d = if rel.is_empty() { root.to_string() } else { join(&[root, &from_slash(rel)]) };
    let Ok(rd) = std::fs::read_dir(d) else { return Vec::new() };
    let mut out: Vec<String> = rd
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n != "node_modules" && !n.starts_with('.'))
        .collect();
    out.sort();
    out
}

/// Go's path.Match: `*`, `?`, `[...]` classes, `\` escapes; `/` is never
/// matched by a wildcard.
pub fn go_match(pattern: &str, name: &str) -> Result<bool, ()> {
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    fn class(p: &[char], mut i: usize, c: char) -> Result<(bool, usize), ()> {
        // p[i] is just past '['
        let mut negated = false;
        if i < p.len() && p[i] == '^' {
            negated = true;
            i += 1;
        }
        let mut matched = false;
        let mut first = true;
        loop {
            if i >= p.len() {
                return Err(());
            }
            if p[i] == ']' && !first {
                i += 1;
                break;
            }
            first = false;
            let mut lo = p[i];
            if lo == '\\' {
                i += 1;
                lo = *p.get(i).ok_or(())?;
            }
            i += 1;
            let mut hi = lo;
            if i + 1 < p.len() && p[i] == '-' && p[i + 1] != ']' {
                i += 1;
                hi = p[i];
                if hi == '\\' {
                    i += 1;
                    hi = *p.get(i).ok_or(())?;
                }
                i += 1;
            }
            if lo <= c && c <= hi {
                matched = true;
            }
        }
        Ok((matched != negated, i))
    }
    fn m(p: &[char], n: &[char]) -> Result<bool, ()> {
        if p.is_empty() {
            return Ok(n.is_empty());
        }
        match p[0] {
            '*' => {
                let mut k = 0;
                loop {
                    if m(&p[1..], &n[k..])? {
                        return Ok(true);
                    }
                    if k >= n.len() || n[k] == '/' {
                        return Ok(false);
                    }
                    k += 1;
                }
            }
            '?' => {
                if n.is_empty() || n[0] == '/' {
                    return Ok(false);
                }
                m(&p[1..], &n[1..])
            }
            '[' => {
                if n.is_empty() || n[0] == '/' {
                    // still validate the class
                    class(p, 1, '\0')?;
                    return Ok(false);
                }
                let (ok, next) = class(p, 1, n[0])?;
                if !ok {
                    return Ok(false);
                }
                m(&p[next..], &n[1..])
            }
            '\\' => {
                let c = *p.get(1).ok_or(())?;
                if n.first() != Some(&c) {
                    return Ok(false);
                }
                m(&p[2..], &n[1..])
            }
            c => {
                if n.first() != Some(&c) {
                    return Ok(false);
                }
                m(&p[1..], &n[1..])
            }
        }
    }
    m(&p, &n)
}

pub fn local_spec_path(spec: &str) -> Option<String> {
    let s = spec.trim();
    if let Some(r) = s.strip_prefix("file:") {
        return Some(r.to_string());
    }
    if s == "." || s == ".."
        || s.starts_with("./")
        || s.starts_with("../")
        || s.starts_with(".\\")
        || s.starts_with("..\\")
        || s.starts_with('/')
        || is_abs(s)
    {
        return Some(s.to_string());
    }
    None
}

pub fn is_abs(s: &str) -> bool {
    if cfg!(windows) {
        let b = s.as_bytes();
        (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
            || s.starts_with("\\\\")
            || s.starts_with("//")
    } else {
        s.starts_with('/')
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matching() {
        assert_eq!(go_match("*", "abc"), Ok(true));
        assert_eq!(go_match("a?c", "abc"), Ok(true));
        assert_eq!(go_match("[a-c]x", "bx"), Ok(true));
        assert_eq!(go_match("[^a-c]x", "bx"), Ok(false));
        assert_eq!(go_match("pk*", "app"), Ok(false));
        assert_eq!(pjoin(&["", "node_modules", "@a/b"]), "node_modules/@a/b");
        assert_eq!(local_spec_path("file:../x").as_deref(), Some("../x"));
        assert!(local_spec_path("^1.0.0").is_none());
    }
}
