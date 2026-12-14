//! Version ranges, decided exactly the way the installer always decided them:
//! a line-for-line port of github.com/Masterminds/semver/v3 v3.3.0
//! (`NewVersion`, `NewConstraint`, `Check`, `Compare`). The lockfiles already
//! on disk were written by those rules, so a different range grammar would be a
//! different tree.

use regex::Regex;
use std::cmp::Ordering;
use std::sync::OnceLock;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: String,
    pub metadata: String,
    pub original: String,
}

const SEMVER_RE: &str = r"v?([0-9]+)(\.[0-9]+)?(\.[0-9]+)?(-([0-9A-Za-z\-]+(\.[0-9A-Za-z\-]+)*))?(\+([0-9A-Za-z\-]+(\.[0-9A-Za-z\-]+)*))?";
const CV_RE: &str = r"v?([0-9|x|X|\*]+)(\.[0-9|x|X|\*]+)?(\.[0-9|x|X|\*]+)?(-([0-9A-Za-z\-]+(\.[0-9A-Za-z\-]+)*))?(\+([0-9A-Za-z\-]+(\.[0-9A-Za-z\-]+)*))?";
const OPS: &str = r"=||!=|>|<|>=|=>|<=|=<|~|~>|\^";

struct Res {
    version: Regex,
    constraint: Regex,
    range: Regex,
    find: Regex,
    valid: Regex,
}

fn res() -> &'static Res {
    static R: OnceLock<Res> = OnceLock::new();
    R.get_or_init(|| Res {
        version: Regex::new(&format!("^{}$", SEMVER_RE)).unwrap(),
        constraint: Regex::new(&format!(r"^\s*({})\s*({})\s*$", OPS, CV_RE)).unwrap(),
        range: Regex::new(&format!(r"\s*({})\s+-\s+({})\s*", CV_RE, CV_RE)).unwrap(),
        find: Regex::new(&format!(r"({})\s*({})", OPS, CV_RE)).unwrap(),
        valid: Regex::new(&format!(
            r"^(\s*({})\s*({})\s*)((?:\s+|,\s*)({})\s*({})\s*)*$",
            OPS, CV_RE, OPS, CV_RE
        ))
        .unwrap(),
    })
}

const NUM: &str = "0123456789";
const ALLOWED: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ-0123456789";

fn contains_only(s: &str, comp: &str) -> bool {
    s.chars().all(|c| comp.contains(c))
}

fn validate_prerelease(p: &str) -> Result<(), String> {
    for part in p.split('.') {
        if contains_only(part, NUM) {
            if part.len() > 1 && part.starts_with('0') {
                return Err("Version segment starts with 0".into());
            }
        } else if !contains_only(part, ALLOWED) {
            return Err("Invalid Prerelease string".into());
        }
    }
    Ok(())
}

fn validate_metadata(m: &str) -> Result<(), String> {
    for part in m.split('.') {
        if !contains_only(part, ALLOWED) {
            return Err("Invalid Metadata string".into());
        }
    }
    Ok(())
}

impl Version {
    /// NewVersion: lenient — `v1`, `1.2`, `1.2.3-pre+meta`.
    pub fn parse(v: &str) -> Result<Version, String> {
        let m = res()
            .version
            .captures(v)
            .ok_or_else(|| "Invalid Semantic Version".to_string())?;
        let g = |i: usize| m.get(i).map(|x| x.as_str()).unwrap_or("");
        let seg = |s: &str| -> Result<u64, String> {
            s.trim_start_matches('.')
                .parse::<u64>()
                .map_err(|e| format!("Error parsing version segment: {}", e))
        };
        let major = seg(g(1))?;
        let minor = if g(2).is_empty() { 0 } else { seg(g(2))? };
        let patch = if g(3).is_empty() { 0 } else { seg(g(3))? };
        let pre = g(5).to_string();
        let metadata = g(8).to_string();
        if !pre.is_empty() {
            validate_prerelease(&pre)?;
        }
        if !metadata.is_empty() {
            validate_metadata(&metadata)?;
        }
        Ok(Version {
            major,
            minor,
            patch,
            pre,
            metadata,
            original: v.to_string(),
        })
    }

    pub fn compare(&self, o: &Version) -> i32 {
        for (a, b) in [(self.major, o.major), (self.minor, o.minor), (self.patch, o.patch)] {
            match a.cmp(&b) {
                Ordering::Less => return -1,
                Ordering::Greater => return 1,
                Ordering::Equal => {}
            }
        }
        let (ps, po) = (&self.pre, &o.pre);
        if ps.is_empty() && po.is_empty() {
            return 0;
        }
        if ps.is_empty() {
            return 1;
        }
        if po.is_empty() {
            return -1;
        }
        compare_prerelease(ps, po)
    }

    pub fn less_than(&self, o: &Version) -> bool {
        self.compare(o) < 0
    }
    pub fn equal(&self, o: &Version) -> bool {
        self.compare(o) == 0
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.pre.is_empty() {
            write!(f, "-{}", self.pre)?;
        }
        if !self.metadata.is_empty() {
            write!(f, "+{}", self.metadata)?;
        }
        Ok(())
    }
}

fn compare_prerelease(v: &str, o: &str) -> i32 {
    let s: Vec<&str> = v.split('.').collect();
    let p: Vec<&str> = o.split('.').collect();
    let l = s.len().max(p.len());
    for i in 0..l {
        let a = s.get(i).copied().unwrap_or("");
        let b = p.get(i).copied().unwrap_or("");
        let d = compare_pre_part(a, b);
        if d != 0 {
            return d;
        }
    }
    0
}

fn compare_pre_part(s: &str, o: &str) -> i32 {
    if s == o {
        return 0;
    }
    if s.is_empty() {
        return if !o.is_empty() { -1 } else { 1 };
    }
    if o.is_empty() {
        return if !s.is_empty() { 1 } else { -1 };
    }
    let oi = o.parse::<u64>();
    let si = s.parse::<u64>();
    match (oi, si) {
        (Err(_), Err(_)) => {
            if s > o {
                1
            } else {
                -1
            }
        }
        (Err(_), Ok(_)) => -1,
        (Ok(_), Err(_)) => 1,
        (Ok(oi), Ok(si)) => {
            if si > oi {
                1
            } else {
                -1
            }
        }
    }
}

#[derive(Clone, Debug)]
struct Constraint {
    con: Version,
    op: String,
    minor_dirty: bool,
    dirty: bool,
    patch_dirty: bool,
}

#[derive(Clone, Debug)]
pub struct Constraints {
    ors: Vec<Vec<Constraint>>,
}

fn is_x(s: &str) -> bool {
    matches!(s, "x" | "*" | "X")
}

fn rewrite_range(i: &str) -> String {
    let r = &res().range;
    let mut o = i.to_string();
    let caps: Vec<_> = r.captures_iter(i).collect();
    for c in caps {
        let whole = c.get(0).unwrap().as_str();
        let a = c.get(1).map(|x| x.as_str()).unwrap_or("");
        let b = c.get(11).map(|x| x.as_str()).unwrap_or("");
        let t = format!(">= {}, <= {} ", a, b);
        o = o.replacen(whole, &t, 1);
    }
    o
}

fn parse_constraint(c: &str) -> Result<Constraint, String> {
    if c.is_empty() {
        return Ok(Constraint {
            con: Version::parse("0.0.0").unwrap(),
            op: String::new(),
            minor_dirty: false,
            patch_dirty: false,
            dirty: true,
        });
    }
    let m = res()
        .constraint
        .captures(c)
        .ok_or_else(|| format!("improper constraint: {}", c))?;
    let g = |i: usize| m.get(i).map(|x| x.as_str()).unwrap_or("");
    let mut ver = g(2).to_string();
    let (mut minor_dirty, mut patch_dirty, mut dirty) = (false, false, false);
    if is_x(g(3)) || g(3).is_empty() {
        ver = format!("0.0.0{}", g(6));
        dirty = true;
    } else if is_x(g(4).trim_start_matches('.')) || g(4).is_empty() {
        minor_dirty = true;
        dirty = true;
        ver = format!("{}.0.0{}", g(3), g(6));
    } else if is_x(g(5).trim_start_matches('.')) || g(5).is_empty() {
        dirty = true;
        patch_dirty = true;
        ver = format!("{}{}.0{}", g(3), g(4), g(6));
    }
    let con = Version::parse(&ver).map_err(|_| "constraint Parser Error".to_string())?;
    Ok(Constraint {
        con,
        op: g(1).to_string(),
        minor_dirty,
        dirty,
        patch_dirty,
    })
}

impl Constraints {
    pub fn parse(c: &str) -> Result<Constraints, String> {
        let c = rewrite_range(c);
        let mut ors = Vec::new();
        for v in c.split("||") {
            if !res().valid.is_match(v) {
                return Err(format!("improper constraint: {}", v));
            }
            let found: Vec<&str> = res().find.find_iter(v).map(|m| m.as_str()).collect();
            let cs: Vec<&str> = if found.is_empty() { vec![v] } else { found };
            let mut group = Vec::with_capacity(cs.len());
            for s in cs {
                group.push(parse_constraint(s)?);
            }
            ors.push(group);
        }
        Ok(Constraints { ors })
    }

    pub fn check(&self, v: &Version) -> bool {
        self.ors.iter().any(|g| g.iter().all(|c| c.check(v)))
    }
}

impl Constraint {
    fn check(&self, v: &Version) -> bool {
        match self.op.as_str() {
            "" | "=" => tilde_or_equal(v, self),
            "!=" => not_equal(v, self),
            ">" => greater_than(v, self),
            "<" => less_than(v, self),
            ">=" | "=>" => greater_than_equal(v, self),
            "<=" | "=<" => less_than_equal(v, self),
            "~" | "~>" => tilde(v, self),
            "^" => caret(v, self),
            _ => false,
        }
    }
}

fn pre_blocked(v: &Version, c: &Constraint) -> bool {
    !v.pre.is_empty() && c.con.pre.is_empty()
}

fn not_equal(v: &Version, c: &Constraint) -> bool {
    if c.dirty {
        if pre_blocked(v, c) {
            return false;
        }
        if c.con.major != v.major {
            return true;
        }
        if c.con.minor != v.minor && !c.minor_dirty {
            return true;
        } else if c.minor_dirty {
            return false;
        } else if c.con.patch != v.patch && !c.patch_dirty {
            return true;
        } else if c.patch_dirty {
            if !v.pre.is_empty() || !c.con.pre.is_empty() {
                return compare_prerelease(&v.pre, &c.con.pre) != 0;
            }
            return false;
        }
    }
    !v.equal(&c.con)
}

fn greater_than(v: &Version, c: &Constraint) -> bool {
    if pre_blocked(v, c) {
        return false;
    }
    if !c.dirty {
        return v.compare(&c.con) == 1;
    }
    if v.major > c.con.major {
        return true;
    } else if v.major < c.con.major || c.minor_dirty {
        return false;
    } else if c.patch_dirty {
        return v.minor > c.con.minor;
    }
    v.compare(&c.con) == 1
}

fn less_than(v: &Version, c: &Constraint) -> bool {
    if pre_blocked(v, c) {
        return false;
    }
    v.compare(&c.con) < 0
}

fn greater_than_equal(v: &Version, c: &Constraint) -> bool {
    if pre_blocked(v, c) {
        return false;
    }
    v.compare(&c.con) >= 0
}

fn less_than_equal(v: &Version, c: &Constraint) -> bool {
    if pre_blocked(v, c) {
        return false;
    }
    if !c.dirty {
        return v.compare(&c.con) <= 0;
    }
    !(v.major > c.con.major || (v.major == c.con.major && v.minor > c.con.minor && !c.minor_dirty))
}

fn tilde(v: &Version, c: &Constraint) -> bool {
    if pre_blocked(v, c) {
        return false;
    }
    if v.less_than(&c.con) {
        return false;
    }
    if c.con.major == 0 && c.con.minor == 0 && c.con.patch == 0 && !c.minor_dirty && !c.patch_dirty {
        return true;
    }
    if v.major != c.con.major {
        return false;
    }
    if v.minor != c.con.minor && !c.minor_dirty {
        return false;
    }
    true
}

fn tilde_or_equal(v: &Version, c: &Constraint) -> bool {
    if pre_blocked(v, c) {
        return false;
    }
    if c.dirty {
        return tilde(v, c);
    }
    v.equal(&c.con)
}

fn caret(v: &Version, c: &Constraint) -> bool {
    if pre_blocked(v, c) {
        return false;
    }
    if v.less_than(&c.con) {
        return false;
    }
    if c.con.major > 0 || c.minor_dirty {
        return v.major == c.con.major;
    }
    if c.con.major == 0 && v.major > 0 {
        return false;
    }
    if c.con.minor > 0 || c.patch_dirty {
        return v.minor == c.con.minor;
    }
    if c.con.minor == 0 && v.minor > 0 {
        return false;
    }
    c.con.patch == v.patch
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ok(c: &str, v: &str) -> bool {
        Constraints::parse(c).unwrap().check(&Version::parse(v).unwrap())
    }
    #[test]
    fn ranges() {
        assert!(ok("^1.2.3", "1.9.0"));
        assert!(!ok("^1.2.3", "2.0.0"));
        assert!(!ok("^1.2.3", "1.3.0-beta.1"));
        assert!(ok("~1.2", "1.2.9"));
        assert!(!ok("~1.2", "1.3.0"));
        assert!(ok(">=1.0.0 <2", "1.5.0"));
        assert!(ok("1.2 - 1.4.5", "1.4.5"));
        assert!(!ok("1.2 - 1.4.5", "1.4.6"));
        assert!(ok("1.x || >=3", "3.1.0"));
        assert!(ok("*", "0.0.1"));
        assert!(ok("^0.2.3", "0.2.9"));
        assert!(!ok("^0.2.3", "0.3.0"));
        assert!(ok("^1.0.0-rc.1", "1.0.0-rc.2"));
        assert!(Constraints::parse("latest").is_err());
        assert!(Constraints::parse("next").is_err());
        assert!(Version::parse("1.0.0-01").is_err());
        assert!(Version::parse("1.2.3").unwrap().compare(&Version::parse("1.2.3-rc.1").unwrap()) > 0);
    }
}
