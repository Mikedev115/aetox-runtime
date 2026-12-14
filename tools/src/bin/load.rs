//! load: keep-alive HTTP/1.1 GET loop, C connections for D seconds, prints req/s.
//!
//!     load http://127.0.0.1:8080/ 50 8s

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn parse_duration(s: &str) -> Option<Duration> {
    let (num, unit) = s.find(|c: char| c.is_ascii_alphabetic()).map(|i| s.split_at(i)).unwrap_or((s, "s"));
    let n: f64 = num.parse().ok()?;
    let secs = match unit {
        "ms" => n / 1000.0,
        "s" => n,
        "m" => n * 60.0,
        _ => return None,
    };
    Some(Duration::from_secs_f64(secs))
}

/// host:port and path of an http:// URL.
fn split_url(url: &str) -> Option<(String, String, String)> {
    let rest = url.strip_prefix("http://")?;
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let addr = if hostport.contains(':') { hostport.to_string() } else { format!("{hostport}:80") };
    Some((addr, hostport.to_string(), path.to_string()))
}

/// One GET on a kept-alive connection; the body is read and dropped.
fn get(conn: &mut BufReader<TcpStream>, host: &str, path: &str) -> std::io::Result<()> {
    let req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: load\r\nAccept-Encoding: identity\r\n\r\n");
    conn.get_mut().write_all(req.as_bytes())?;
    let mut line = String::new();
    if conn.read_line(&mut line)? == 0 {
        return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    let mut len: Option<usize> = None;
    let mut chunked = false;
    let mut close = false;
    loop {
        line.clear();
        if conn.read_line(&mut line)? == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        let t = line.trim_end();
        if t.is_empty() {
            break;
        }
        if let Some((k, v)) = t.split_once(':') {
            let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
            match k.as_str() {
                "content-length" => len = v.parse().ok(),
                "transfer-encoding" => chunked = v.eq_ignore_ascii_case("chunked"),
                "connection" => close = v.eq_ignore_ascii_case("close"),
                _ => {}
            }
        }
    }
    if chunked {
        loop {
            line.clear();
            conn.read_line(&mut line)?;
            let n = usize::from_str_radix(line.trim().split(';').next().unwrap_or("0"), 16).unwrap_or(0);
            std::io::copy(&mut conn.by_ref().take(n as u64 + 2), &mut std::io::sink())?;
            if n == 0 {
                break;
            }
        }
    } else if let Some(n) = len {
        std::io::copy(&mut conn.by_ref().take(n as u64), &mut std::io::sink())?;
    } else {
        std::io::copy(conn, &mut std::io::sink())?;
        close = true;
    }
    if close {
        return Err(std::io::ErrorKind::ConnectionAborted.into());
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 3 {
        eprintln!("usage: load <url> <connections> <duration>");
        std::process::exit(2);
    }
    let Some((addr, host, path)) = split_url(&args[0]) else {
        eprintln!("load: only http:// URLs: {}", args[0]);
        std::process::exit(2);
    };
    let c: usize = args[1].parse().unwrap_or(0);
    let d = parse_duration(&args[2]).unwrap_or_default();
    let n = Arc::new(AtomicI64::new(0));
    let errs = Arc::new(AtomicI64::new(0));
    let stop = Instant::now() + d;
    let workers: Vec<_> = (0..c)
        .map(|_| {
            let (n, errs, addr, host, path) = (n.clone(), errs.clone(), addr.clone(), host.clone(), path.clone());
            std::thread::spawn(move || {
                let mut conn: Option<BufReader<TcpStream>> = None;
                while Instant::now() < stop {
                    if conn.is_none() {
                        match TcpStream::connect(&addr) {
                            Ok(s) => {
                                let _ = s.set_nodelay(true);
                                conn = Some(BufReader::new(s));
                            }
                            Err(_) => {
                                errs.fetch_add(1, Ordering::Relaxed);
                                continue;
                            }
                        }
                    }
                    match get(conn.as_mut().unwrap(), &host, &path) {
                        Ok(()) => {
                            n.fetch_add(1, Ordering::Relaxed);
                        }
                        Err(e) => {
                            // A server closing a kept connection is the end of that
                            // connection, not of the request that was answered.
                            if e.kind() != std::io::ErrorKind::ConnectionAborted {
                                errs.fetch_add(1, Ordering::Relaxed);
                            } else {
                                n.fetch_add(1, Ordering::Relaxed);
                            }
                            conn = None;
                        }
                    }
                }
            })
        })
        .collect();
    for w in workers {
        let _ = w.join();
    }
    println!("{:.0} req/s errors={}", n.load(Ordering::Relaxed) as f64 / d.as_secs_f64(), errs.load(Ordering::Relaxed));
}
