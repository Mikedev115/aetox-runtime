//! The flag grammar every verb has always parsed: Go's `flag` package, rule for
//! rule, because the gate, the MCP clients and people's scripts were written
//! against it. `-x` and `--x` are one flag; `-x=v` and `-x v` set a value; a
//! bool flag takes `-x` or `-x=false` and never eats the next argument; parsing
//! stops at the first argument that is not a flag, and `--` is consumed as the
//! terminator. Error text is the one Go printed.

use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug)]
enum Val {
    Bool(bool),
    Str(String),
    Int(i64),
    List(Vec<String>),
    /// `--coverage[=DIR]`: a bool-shaped flag whose value is a directory.
    Cov { set: bool, dir: String },
}

impl Val {
    fn is_bool(&self) -> bool {
        matches!(self, Val::Bool(_) | Val::Cov { .. })
    }
}

#[derive(Default)]
pub struct FlagSet {
    vals: HashMap<String, Val>,
    /// alias -> canonical name (`-A` is `--allow-all`).
    alias: HashMap<String, String>,
    visited: HashSet<String>,
    args: Vec<String>,
}

pub fn parse_bool(s: &str) -> Option<bool> {
    match s {
        "1" | "t" | "T" | "TRUE" | "true" | "True" => Some(true),
        "0" | "f" | "F" | "FALSE" | "false" | "False" => Some(false),
        _ => None,
    }
}

/// strconv.ParseInt(s, 0, 64): decimal, 0x hex, 0o / leading-0 octal, 0b binary,
/// with an optional sign and `_` separators after a base prefix.
pub fn parse_int(s: &str) -> Option<i64> {
    let (neg, body) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    if body.is_empty() {
        return None;
    }
    let lower = body.to_ascii_lowercase();
    let (radix, digits) = if let Some(r) = lower.strip_prefix("0x") {
        (16, r.replace('_', ""))
    } else if let Some(r) = lower.strip_prefix("0b") {
        (2, r.replace('_', ""))
    } else if let Some(r) = lower.strip_prefix("0o") {
        (8, r.replace('_', ""))
    } else if lower.len() > 1 && lower.starts_with('0') {
        (8, lower[1..].replace('_', ""))
    } else {
        if lower.contains('_') {
            return None;
        }
        (10, lower)
    };
    let v = i64::from_str_radix(&digits, radix).ok()?;
    Some(if neg { -v } else { v })
}

impl FlagSet {
    pub fn new() -> FlagSet {
        FlagSet::default()
    }
    pub fn bool(&mut self, name: &str, def: bool) {
        self.vals.insert(name.into(), Val::Bool(def));
    }
    pub fn string(&mut self, name: &str, def: &str) {
        self.vals.insert(name.into(), Val::Str(def.into()));
    }
    pub fn int(&mut self, name: &str, def: i64) {
        self.vals.insert(name.into(), Val::Int(def));
    }
    pub fn list(&mut self, name: &str) {
        self.vals.insert(name.into(), Val::List(Vec::new()));
    }
    pub fn coverage(&mut self, name: &str) {
        self.vals.insert(
            name.into(),
            Val::Cov {
                set: false,
                dir: String::new(),
            },
        );
    }
    pub fn alias(&mut self, alias: &str, to: &str) {
        self.alias.insert(alias.into(), to.into());
    }

    fn canon<'a>(&'a self, name: &'a str) -> &'a str {
        self.alias.get(name).map(String::as_str).unwrap_or(name)
    }

    fn set(&mut self, name: &str, value: &str) -> Result<(), String> {
        let canon = self.canon(name).to_string();
        let v = self.vals.get_mut(&canon).expect("flag exists");
        match v {
            Val::Bool(b) => match parse_bool(value) {
                Some(x) => *b = x,
                None => {
                    return Err(format!(
                        "invalid boolean value {:?} for -{}: parse error",
                        value, name
                    ))
                }
            },
            Val::Str(s) => *s = value.to_string(),
            Val::Int(i) => match parse_int(value) {
                Some(x) => *i = x,
                None => {
                    return Err(format!(
                        "invalid value {:?} for flag -{}: parse error",
                        value, name
                    ))
                }
            },
            Val::List(l) => l.push(value.to_string()),
            Val::Cov { set, dir } => {
                if value == "false" {
                    *set = false;
                    dir.clear();
                } else {
                    *set = true;
                    *dir = if value.is_empty() || value == "true" {
                        "coverage".into()
                    } else {
                        value.to_string()
                    };
                }
            }
        }
        self.visited.insert(canon);
        Ok(())
    }

    /// Go's FlagSet.Parse.
    pub fn parse(&mut self, args: &[String]) -> Result<(), String> {
        let mut i = 0;
        while i < args.len() {
            let s = args[i].as_str();
            if s.len() < 2 || !s.starts_with('-') {
                break;
            }
            let mut minuses = 1;
            if s.as_bytes()[1] == b'-' {
                minuses = 2;
                if s.len() == 2 {
                    i += 1;
                    break;
                }
            }
            let name_full = &s[minuses..];
            if name_full.is_empty() || name_full.starts_with('-') || name_full.starts_with('=') {
                return Err(format!("bad flag syntax: {}", s));
            }
            i += 1;
            let (name, value) = match name_full.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (name_full, None),
            };
            let canon = self.canon(name).to_string();
            let Some(v) = self.vals.get(&canon) else {
                if name == "help" || name == "h" {
                    return Err("flag: help requested".into());
                }
                return Err(format!("flag provided but not defined: -{}", name));
            };
            if v.is_bool() {
                match value {
                    Some(val) => self.set(name, val)?,
                    None => self.set(name, "true")?,
                }
            } else {
                let val = match value {
                    Some(v) => v.to_string(),
                    None => {
                        if i < args.len() {
                            i += 1;
                            args[i - 1].clone()
                        } else {
                            return Err(format!("flag needs an argument: -{}", name));
                        }
                    }
                };
                self.set(name, &val)?;
            }
        }
        self.args = args[i..].to_vec();
        Ok(())
    }

    pub fn get_bool(&self, name: &str) -> bool {
        matches!(self.vals.get(name), Some(Val::Bool(true)))
    }
    pub fn get_str(&self, name: &str) -> String {
        match self.vals.get(name) {
            Some(Val::Str(s)) => s.clone(),
            _ => String::new(),
        }
    }
    pub fn get_int(&self, name: &str) -> i64 {
        match self.vals.get(name) {
            Some(Val::Int(i)) => *i,
            _ => 0,
        }
    }
    pub fn get_list(&self, name: &str) -> Vec<String> {
        match self.vals.get(name) {
            Some(Val::List(l)) => l.clone(),
            _ => Vec::new(),
        }
    }
    /// The coverage flag: (set, dir).
    pub fn get_cov(&self, name: &str) -> Cov {
        match self.vals.get(name) {
            Some(Val::Cov { set, dir }) => Cov {
                set: *set,
                dir: dir.clone(),
            },
            _ => Cov::default(),
        }
    }
    pub fn visited(&self, name: &str) -> bool {
        self.visited.contains(name)
    }
    pub fn args(&self) -> &[String] {
        &self.args
    }
}

/// `--coverage` with an optional directory; see `cmd/aetox-rt/coverage.go`'s
/// history in docs: bare means ./coverage, and the flag never eats the next
/// argument.
#[derive(Clone, Default, Debug)]
pub struct Cov {
    pub set: bool,
    pub dir: String,
}

/// The variable a spawned host reads to collect V8 coverage
/// (rust/src/coverage.rs).
pub const COVERAGE_ENV: &str = "AETOX_COVERAGE_DIR";

impl Cov {
    /// Resolves the report directory, removes a stale lcov.info and hands the
    /// path to every host this verb spawns.
    pub fn prepare(&self) -> Result<(), String> {
        if !self.set {
            return Ok(());
        }
        let abs = super::abs(&self.dir);
        std::fs::create_dir_all(&abs).map_err(|e| super::io_err(&abs, e))?;
        let report = abs.join("lcov.info");
        if let Err(e) = std::fs::remove_file(&report) {
            if e.kind() != std::io::ErrorKind::NotFound {
                return Err(super::io_err(&report, e));
            }
        }
        std::env::set_var(COVERAGE_ENV, &abs);
        Ok(())
    }

    /// `--coverage` promises an lcov.info when the verb ends.
    pub fn verify(&self) -> Result<(), String> {
        if !self.set {
            return Ok(());
        }
        let report = super::abs(&self.dir).join("lcov.info");
        match std::fs::metadata(&report) {
            Err(_) => Err(format!(
                "--coverage: no {} was written (the host's stderr says why)",
                report.display()
            )),
            Ok(m) if m.is_dir() => Err(format!("--coverage: {} is a directory", report.display())),
            Ok(_) => {
                eprintln!("aetox-rt: coverage written to {}", report.display());
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn go_grammar() {
        let mut fs = FlagSet::new();
        fs.bool("deterministic", false);
        fs.string("timeout", "30s");
        fs.list("allow-fs");
        fs.coverage("coverage");
        fs.bool("allow-all", false);
        fs.alias("A", "allow-all");
        fs.parse(&v(&[
            "-deterministic",
            "--timeout",
            "5s",
            "--allow-fs=a",
            "-allow-fs",
            "b",
            "--coverage",
            "-A",
            "dir",
            "--x",
        ]))
        .unwrap();
        assert!(fs.get_bool("deterministic"));
        assert_eq!(fs.get_str("timeout"), "5s");
        assert_eq!(fs.get_list("allow-fs"), v(&["a", "b"]));
        assert!(fs.get_cov("coverage").set);
        assert_eq!(fs.get_cov("coverage").dir, "coverage");
        assert!(fs.get_bool("allow-all"));
        assert_eq!(fs.args(), &v(&["dir", "--x"])[..]);
        assert!(fs.visited("timeout"));
    }

    #[test]
    fn errors() {
        let mut fs = FlagSet::new();
        fs.string("out", "dist");
        assert_eq!(
            fs.parse(&v(&["--nope"])).unwrap_err(),
            "flag provided but not defined: -nope"
        );
        assert_eq!(
            fs.parse(&v(&["--out"])).unwrap_err(),
            "flag needs an argument: -out"
        );
        let mut fs = FlagSet::new();
        fs.parse(&v(&["--", "-x"])).unwrap();
        assert_eq!(fs.args(), &v(&["-x"])[..]);
    }
}
