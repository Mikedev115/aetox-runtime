//! The digest a tool answers with: a summary line, the program's output, the
//! first failure in full with source lines around it, one line per other.

use super::clip;
use crate::cli::protocol::Loc;
use regex::Regex;
use std::sync::OnceLock;

const WINDOW: i64 = 2;
const MAX_OUTPUT: usize = 200;
const MAX_FAILURES: usize = 40;

#[derive(Clone, Default)]
pub struct DFailure {
    pub name: String,
    pub message: String,
    pub loc: Option<Loc>,
}

#[derive(Default)]
pub struct Spec {
    pub summary: String,
    pub output: Vec<String>,
    pub failures: Vec<DFailure>,
    pub base: String,
}

pub fn build(spec: Spec) -> String {
    let mut b = spec.summary.clone();
    for line in cap_lines(&spec.output, MAX_OUTPUT) {
        b.push('\n');
        b.push_str(&line);
    }
    let mut fails = &spec.failures[..];
    let mut hidden = 0;
    if fails.len() > MAX_FAILURES {
        hidden = fails.len() - MAX_FAILURES;
        fails = &fails[..MAX_FAILURES];
    }
    for (i, f) in fails.iter().enumerate() {
        b.push('\n');
        b.push_str(&failure_line(f, i == 0));
        if i == 0 {
            let w = source_window(f.loc.as_ref(), &spec.base);
            if !w.is_empty() {
                b.push('\n');
                b.push_str(&w);
            }
        }
    }
    if hidden > 0 {
        b.push_str(&format!("\n({hidden} more failures not listed)"));
    }
    // The caps above count lines, and one line can be a megabyte.
    clip::clip(b, clip::DEFAULT_MAX)
}

fn failure_line(f: &DFailure, first: bool) -> String {
    let mut name = f.name.trim().to_string();
    let mut msg = one_line(&f.message);
    if name.is_empty() {
        name = "failure".into();
    } else if msg.is_empty() {
        msg = "failed".into();
    }
    let mut line = format!("{name}: {msg}");
    if first {
        let loc = loc_string(f.loc.as_ref());
        if !loc.is_empty() && !line.contains(&loc) {
            line.push_str(&format!(" ({loc})"));
        }
    }
    line
}

fn loc_string(loc: Option<&Loc>) -> String {
    let Some(l) = loc else { return String::new() };
    if l.file.is_empty() || l.line <= 0 {
        return String::new();
    }
    let mut s = format!("{}:{}", l.file, l.line);
    if l.col > 0 {
        s.push_str(&format!(":{}", l.col));
    }
    s
}

fn is_abs(p: &str) -> bool {
    crate::cli::bundle::is_abs(p)
}

fn source_window(loc: Option<&Loc>, base: &str) -> String {
    let Some(l) = loc else { return String::new() };
    if l.file.is_empty() || l.line <= 0 {
        return String::new();
    }
    let path = if is_abs(&l.file) { l.file.clone() } else { crate::cli::join(&[base, &l.file]) };
    let Ok(raw) = std::fs::read(&path) else { return String::new() };
    let lines = split_lines(&String::from_utf8_lossy(&raw));
    if lines.is_empty() {
        return String::new();
    }
    let from = (l.line - WINDOW).max(1);
    let to = (l.line + WINDOW).min(lines.len() as i64);
    if from > to {
        return String::new();
    }
    let mut display = l.file.clone();
    if is_abs(&display) && !base.is_empty() {
        display = rel_to(base, &crate::cli::clean(&display));
    }
    let mut b = String::new();
    for n in from..=to {
        if n > from {
            b.push('\n');
        }
        b.push_str(&format!("{display}:{n}: {}", lines[(n - 1) as usize]));
    }
    b
}

pub fn rel_to(base: &str, p: &str) -> String {
    match crate::cli::rel(base, p) {
        Ok(r) if !r.starts_with("..") => r,
        _ => p.to_string(),
    }
}

/// The first `file:line:col` in a message whose file exists.
pub fn loc_in(message: &str, base: &str) -> Option<Loc> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r":(\d+):(\d+)").unwrap());
    for c in re.captures_iter(message) {
        let m = c.get(0).unwrap();
        let (Ok(line), Ok(col)) = (c[1].parse::<i64>(), c[2].parse::<i64>()) else { continue };
        if line <= 0 {
            continue;
        }
        let file = path_before(&message[..m.start()]);
        if file.is_empty() {
            continue;
        }
        let is_file = |p: &str| std::fs::metadata(p).map(|m| !m.is_dir()).unwrap_or(false);
        if !is_file(&file) {
            if is_abs(&file) {
                continue;
            }
            if !is_file(&crate::cli::join(&[base, &file])) {
                continue;
            }
        }
        return Some(Loc { file, line, col });
    }
    None
}

fn path_before(s: &str) -> String {
    let s = s.trim_end_matches([' ', '\t', '"', '\'', '(', '[', '{', '<']);
    let b = s.as_bytes();
    let mut start = b.len();
    while start > 0 {
        if matches!(b[start - 1], b' ' | b'\t' | b'(' | b')' | b'[' | b']' | b'{' | b'}' | b'<' | b'>' | b'"' | b'\'' | b',' | b'=') {
            break;
        }
        start -= 1;
    }
    let mut file = &s[start..];
    file = file.strip_prefix("file://").unwrap_or(file);
    let fb = file.as_bytes();
    if fb.len() > 3 && fb[0] == b'/' && fb[2] == b':' {
        file = &file[1..];
    }
    if file.is_empty() || !file.contains('.') {
        return String::new();
    }
    file.to_string()
}

fn cap_lines(lines: &[String], max: usize) -> Vec<String> {
    if max == 0 || lines.len() <= max {
        return lines.to_vec();
    }
    let dropped = lines.len() - max;
    let mut out = vec![format!("({dropped} earlier lines omitted)")];
    out.extend_from_slice(&lines[dropped..]);
    out
}

pub fn split_lines(s: &str) -> Vec<String> {
    let s = s.strip_suffix('\n').unwrap_or(s);
    if s.is_empty() {
        return Vec::new();
    }
    s.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect()
}

fn one_line(s: &str) -> String {
    let s = s.replace("\r\n", "\n");
    if !s.contains('\n') {
        return s.trim().to_string();
    }
    s.split('\n').map(str::trim).filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" | ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_before_strips() {
        assert_eq!(path_before("at (file:///C:/x/a.ts"), "C:/x/a.ts");
        assert_eq!(path_before("Error in src/a.ts"), "src/a.ts");
        assert_eq!(path_before("nothing"), "");
    }

    #[test]
    fn digest_caps() {
        let d = build(Spec {
            summary: "1 passed, 1 failed".into(),
            failures: vec![DFailure { name: "a".into(), message: "x\n y\n".into(), loc: None }],
            ..Default::default()
        });
        assert_eq!(d, "1 passed, 1 failed\na: x | y");
    }
}
