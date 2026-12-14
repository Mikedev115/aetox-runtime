//! The duration and size spellings the CLI flags accept: Go's
//! `time.ParseDuration` grammar and `"64MB"`-style sizes, with the error text
//! the verbs have always printed.

use std::time::Duration;

/// Go's time.ParseDuration: `[-+]?([0-9]*(\.[0-9]*)?[a-z]+)+`, or `0`.
pub fn parse_go_duration(s: &str) -> Option<Duration> {
    let orig = s;
    let mut s = s;
    let mut neg = false;
    if let Some(r) = s.strip_prefix('-') {
        neg = true;
        s = r;
    } else if let Some(r) = s.strip_prefix('+') {
        s = r;
    }
    if s == "0" {
        return Some(Duration::ZERO);
    }
    if s.is_empty() {
        return None;
    }
    let mut total: f64 = 0.0;
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
            i += 1;
        }
        let num = &s[start..i];
        if num.is_empty() || num == "." {
            return None;
        }
        let n: f64 = num.parse().ok()?;
        let ustart = i;
        while i < b.len() && !(b[i].is_ascii_digit() || b[i] == b'.') {
            i += 1;
        }
        let unit = &s[ustart..i];
        let scale = match unit {
            "ns" => 1.0,
            "us" | "µs" | "μs" => 1e3,
            "ms" => 1e6,
            "s" => 1e9,
            "m" => 60e9,
            "h" => 3600e9,
            _ => return None,
        };
        total += n * scale;
    }
    let _ = orig;
    if neg && total > 0.0 {
        // Negative durations exist in Go; callers refuse them by name.
        return None;
    }
    Some(Duration::from_nanos(total.round() as u64))
}

/// units.Duration: "500ms", "1s", "30s".
pub fn duration(s: &str) -> Result<Duration, String> {
    let t = s.trim();
    if t.starts_with('-') && parse_go_duration(&t[1..]).is_some_and(|d| !d.is_zero()) {
        return Err(format!("bad duration {:?}: must not be negative", s));
    }
    parse_go_duration(t).ok_or_else(|| format!("bad duration {:?}, want 500ms, 1s or 30s", s))
}

/// units.SizeMB: "64MB", "256MB", "1GB" or "0". A bare number means MB.
pub fn size_mb(s: &str) -> Result<i64, String> {
    let t = s.trim().to_uppercase();
    let bad = || format!("bad size {:?}, want 64MB, 256MB or 0", s);
    if t.is_empty() {
        return Err(bad());
    }
    let (scale, num): (f64, &str) = if let Some(n) = t.strip_suffix("TIB").or(t.strip_suffix("TB")) {
        (1024.0 * 1024.0, n)
    } else if let Some(n) = t.strip_suffix("GIB").or(t.strip_suffix("GB")) {
        (1024.0, n)
    } else if let Some(n) = t.strip_suffix("MIB").or(t.strip_suffix("MB")) {
        (1.0, n)
    } else if let Some(n) = t.strip_suffix("KIB").or(t.strip_suffix("KB")) {
        (1.0 / 1024.0, n)
    } else {
        (1.0, t.as_str())
    };
    let v: f64 = go_parse_float(num.trim()).ok_or_else(bad)?;
    if v < 0.0 {
        return Err(format!("bad size {:?}: must not be negative", s));
    }
    Ok((v * scale) as i64)
}

/// strconv.ParseFloat's accepted spellings that matter here (Rust's parser
/// takes "inf"/"nan" too, which Go also does; that is the same answer).
fn go_parse_float(s: &str) -> Option<f64> {
    if s.is_empty() {
        return None;
    }
    s.parse::<f64>().ok()
}

/// Go's Duration.String(): "30s", "1m0s", "1.5s", "500ms", "0s".
pub fn go_duration_string(d: Duration) -> String {
    let ns = d.as_nanos() as u64;
    if ns == 0 {
        return "0s".into();
    }
    if ns < 1_000_000_000 {
        // Below a second Go picks the largest unit that keeps a whole part.
        let (unit, div) = if ns < 1_000 {
            ("ns", 1u64)
        } else if ns < 1_000_000 {
            ("µs", 1_000)
        } else {
            ("ms", 1_000_000)
        };
        return format!("{}{}", frac(ns, div), unit);
    }
    let mut out = String::new();
    let h = ns / 3_600_000_000_000;
    let rem = ns % 3_600_000_000_000;
    let m = rem / 60_000_000_000;
    let s_ns = rem % 60_000_000_000;
    if h > 0 {
        out.push_str(&format!("{}h", h));
    }
    if h > 0 || m > 0 {
        out.push_str(&format!("{}m", m));
    }
    out.push_str(&format!("{}s", frac(s_ns, 1_000_000_000)));
    out
}

fn frac(v: u64, div: u64) -> String {
    let whole = v / div;
    let mut f = v % div;
    if f == 0 {
        return whole.to_string();
    }
    let mut digits = div.to_string().len() - 1;
    while f.is_multiple_of(10) {
        f /= 10;
        digits -= 1;
    }
    format!("{}.{:0width$}", whole, f, width = digits)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn durations() {
        assert_eq!(duration("300s").unwrap(), Duration::from_secs(300));
        assert_eq!(duration("1m30s").unwrap(), Duration::from_secs(90));
        assert_eq!(duration("500ms").unwrap(), Duration::from_millis(500));
        assert!(duration("5").is_err());
        assert!(duration("-1s").is_err());
        assert_eq!(go_duration_string(Duration::from_secs(30)), "30s");
        assert_eq!(go_duration_string(Duration::from_secs(300)), "5m0s");
        assert_eq!(go_duration_string(Duration::from_millis(1500)), "1.5s");
        assert_eq!(go_duration_string(Duration::from_millis(500)), "500ms");
        assert_eq!(go_duration_string(Duration::from_secs(3600)), "1h0m0s");
    }
    #[test]
    fn sizes() {
        assert_eq!(size_mb("64MB").unwrap(), 64);
        assert_eq!(size_mb("1GB").unwrap(), 1024);
        assert_eq!(size_mb("0").unwrap(), 0);
        assert_eq!(size_mb("256").unwrap(), 256);
        assert!(size_mb("x").is_err());
    }
}
