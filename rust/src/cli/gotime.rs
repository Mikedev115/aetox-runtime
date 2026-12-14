//! The two spellings of time the Go tools wrote to disk: RFC 3339 in UTC
//! (time.RFC3339) and time.Time's JSON form (RFC 3339 with nanoseconds).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Days since 1970-01-01 to (year, month, day), proleptic Gregorian.
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn split(t: SystemTime) -> (i64, u32) {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => (d.as_secs() as i64, d.subsec_nanos()),
        Err(e) => {
            let d = e.duration();
            let mut s = -(d.as_secs() as i64);
            let mut n = d.subsec_nanos();
            if n > 0 {
                s -= 1;
                n = 1_000_000_000 - n;
            }
            (s, n)
        }
    }
}

fn ymdhms(secs: i64) -> String {
    let (y, mo, d) = civil(secs.div_euclid(86_400));
    let r = secs.rem_euclid(86_400);
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", y, mo, d, r / 3600, r % 3600 / 60, r % 60)
}

/// time.Now().UTC().Format(time.RFC3339)
pub fn now_rfc3339() -> String {
    format!("{}Z", ymdhms(split(SystemTime::now()).0))
}

/// A time as time.Time's MarshalJSON writes it, in UTC.
pub fn rfc3339_nano(t: SystemTime) -> String {
    let (s, n) = split(t);
    let mut frac = String::new();
    if n > 0 {
        frac = format!(".{:09}", n);
        while frac.ends_with('0') {
            frac.pop();
        }
    }
    format!("{}{}Z", ymdhms(s), frac)
}

/// Parse RFC 3339 (with optional fraction and any offset).
pub fn parse_rfc3339(s: &str) -> Option<SystemTime> {
    let b = s.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || !(b[10] == b'T' || b[10] == b't') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |a: usize, z: usize| s.get(a..z)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (num(0, 4)?, num(5, 7)?, num(8, 10)?, num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let mut i = 19;
    let mut nanos: u32 = 0;
    if b.get(i) == Some(&b'.') {
        i += 1;
        let st = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        let digits = &s[st..i];
        let mut f = digits.chars().take(9).collect::<String>();
        while f.len() < 9 {
            f.push('0');
        }
        nanos = f.parse().ok()?;
    }
    let off: i64 = match b.get(i)? {
        b'Z' | b'z' => 0,
        c @ (b'+' | b'-') => {
            let oh = num(i + 1, i + 3)?;
            let om = num(i + 4, i + 6)?;
            let o = oh * 3600 + om * 60;
            if *c == b'-' {
                -o
            } else {
                o
            }
        }
        _ => return None,
    };
    let secs = days_from_civil(y, mo as u32, d as u32) * 86_400 + h * 3600 + mi * 60 + se - off;
    if secs >= 0 {
        Some(UNIX_EPOCH + Duration::new(secs as u64, nanos))
    } else {
        Some(UNIX_EPOCH - Duration::from_secs((-secs) as u64) + Duration::from_nanos(nanos as u64))
    }
}

/// The local zone's offset from UTC at `secs`, in seconds east.
pub fn local_offset(secs: i64) -> i64 {
    #[cfg(unix)]
    {
        #[repr(C)]
        struct Tm {
            sec: i32,
            min: i32,
            hour: i32,
            mday: i32,
            mon: i32,
            year: i32,
            wday: i32,
            yday: i32,
            isdst: i32,
            gmtoff: std::ffi::c_long,
            zone: *const std::ffi::c_char,
        }
        extern "C" {
            fn localtime_r(t: *const i64, out: *mut Tm) -> *mut Tm;
        }
        let mut tm: Tm = unsafe { std::mem::zeroed() };
        let t = secs;
        if unsafe { localtime_r(&t, &mut tm) }.is_null() {
            return 0;
        }
        tm.gmtoff as i64
    }
    #[cfg(windows)]
    {
        #[repr(C)]
        #[derive(Default, Clone, Copy)]
        struct St {
            y: u16,
            mo: u16,
            dow: u16,
            d: u16,
            h: u16,
            mi: u16,
            s: u16,
            ms: u16,
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn SystemTimeToTzSpecificLocalTime(tz: *const u8, utc: *const St, local: *mut St) -> i32;
        }
        let (y, mo, d) = civil(secs.div_euclid(86_400));
        let r = secs.rem_euclid(86_400);
        let utc = St { y: y as u16, mo: mo as u16, dow: 0, d: d as u16, h: (r / 3600) as u16, mi: (r % 3600 / 60) as u16, s: (r % 60) as u16, ms: 0 };
        let mut local = St::default();
        if unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) } == 0 {
            return 0;
        }
        let l = days_from_civil(local.y as i64, local.mo as u32, local.d as u32) * 86_400
            + local.h as i64 * 3600
            + local.mi as i64 * 60
            + local.s as i64;
        l - secs
    }
}

/// Go's `t.Format(time.RFC3339)` in the local zone: whole seconds, `Z` when
/// the zone is UTC.
pub fn rfc3339_local(t: SystemTime) -> String {
    let (s, _) = split(t);
    let off = local_offset(s);
    let zone = if off == 0 {
        "Z".to_string()
    } else {
        let a = off.abs();
        format!("{}{:02}:{:02}", if off < 0 { '-' } else { '+' }, a / 3600, a % 3600 / 60)
    };
    format!("{}{}", ymdhms(s + off), zone)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip() {
        let t = parse_rfc3339("2026-12-14T08:09:10.5+07:00").unwrap();
        assert_eq!(rfc3339_nano(t), "2026-12-14T01:09:10.5Z");
        assert_eq!(rfc3339_nano(UNIX_EPOCH), "1970-01-01T00:00:00Z");
        let t = parse_rfc3339("2000-02-29T23:59:59Z").unwrap();
        assert_eq!(rfc3339_nano(t), "2000-02-29T23:59:59Z");
    }
}
