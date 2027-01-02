//! `replay <audit-file>:<job>`: one job again from the record an audited run
//! wrote — same entry, argv, grants, limits and clock/seed. A node-lane record
//! is re-run on the system node (docs/A1-TOOL-CONTRACT.md §5.4).

use super::audit;
use super::flag::FlagSet;
use super::protocol::{self, Deterministic};
use super::rtd::{Host, HostEv};
use super::{failf, json_line, println_line};
use std::io::{BufRead, Read};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub fn cmd_replay(args: &[String]) -> i32 {
    let mut fs = FlagSet::new();
    if let Err(e) = fs.parse(args) {
        failf(format!("replay: {}", e));
        return 2;
    }
    let rest = fs.args();
    if rest.len() != 1 {
        failf("replay: want <audit-file>:<job>");
        return 2;
    }
    let (file, job) = match split_audit_ref(&rest[0]) {
        Ok(x) => x,
        Err(e) => {
            failf(format!("replay: {}", e));
            return 2;
        }
    };
    let rec = match audit::find(&file, job) {
        Ok(r) => r,
        Err(e) => {
            failf(format!("replay: {}", e));
            return 2;
        }
    };
    if rec.lane == audit::LANE_BOXED {
        failf(format!("replay: job {} ran on Node in a sandbox, whose grants are not in the record; run {} yourself to see it again", job, rec.spec.entry));
        return 2;
    }
    if rec.lane == audit::LANE_NODE {
        return replay_node(&rec, job);
    }
    let mut spec = rec.spec.clone();
    if spec.entry.is_empty() {
        failf(format!("replay: the record for job {} has no entry", job));
        return 2;
    }
    if spec.deterministic.is_none() && (rec.clock_ms != 0 || rec.seed != 0) {
        spec.deterministic = Some(Deterministic {
            clock_ms: rec.clock_ms,
            seed: rec.seed,
        });
    }
    // The replay is not the run it replays.
    spec.audit.clear();

    let rtd = match super::rtd::discover() {
        Ok(p) => p,
        Err(e) => {
            failf(format!("replay: {}", e));
            return 2;
        }
    };
    let h = match Host::start(&rtd) {
        Ok(h) => h,
        Err(e) => {
            failf(format!("replay: {}", e));
            return 2;
        }
    };
    let code = drive(&h, job, &spec);
    h.close(Duration::from_secs(2));
    code
}

fn drive(h: &Host, id: i64, spec: &protocol::Job) -> i32 {
    if let Err(e) = h.send(&protocol::start_op(id, spec)) {
        failf(format!("replay: {}", e));
        return 2;
    }
    let mut timeout = Duration::from_millis(spec.limits.timeout_ms.max(0) as u64);
    if timeout.is_zero() {
        timeout = Duration::from_secs(30);
    }
    let mut deadline = Instant::now() + timeout + Duration::from_secs(5);
    let mut cancelled = false;
    loop {
        match h.rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(HostEv::Line(msg)) => {
                let ev = &msg.ev;
                if ev.id != 0 && ev.id != id {
                    continue;
                }
                println_line(&msg.raw);
                match ev.ev.as_str() {
                    "job.result" => return if ev.ok == Some(true) { 0 } else { 1 },
                    "job.error" | "job.killed" => return 1,
                    _ => {}
                }
            }
            Ok(HostEv::Eof(_)) => {
                failf("replay: aetox-rtd exited without a terminal event");
                return 2;
            }
            Ok(HostEv::Trip(_) | HostEv::Cancel) => {}
            Err(_) => {
                if !cancelled {
                    cancelled = true;
                    let _ = h.send(&protocol::cancel_op(id));
                    deadline = Instant::now() + Duration::from_secs(2);
                    continue;
                }
                failf(format!(
                    "replay: job {} did not end after {}",
                    id,
                    super::units::go_duration_string(timeout)
                ));
                return 2;
            }
        }
    }
}

const REPLAY_KILL_GRACE: Duration = Duration::from_secs(2);

/// One node-lane record on the system Node, as event lines.
fn replay_node(rec: &audit::Record, id: i64) -> i32 {
    if rec.spec.entry.is_empty() {
        failf(format!("replay: the record for job {} has no entry", id));
        return 2;
    }
    let Some(node) = look_path("node") else {
        failf("replay: node is not on PATH; a node-lane record is re-run on the system node");
        return 2;
    };
    let mut timeout = Duration::from_millis(rec.spec.limits.timeout_ms.max(0) as u64);
    if timeout.is_zero() {
        timeout = Duration::from_secs(30);
    }
    let mut cmd = std::process::Command::new(node);
    cmd.arg(&rec.spec.entry).args(&rec.spec.argv);
    if !rec.spec.cwd.is_empty() {
        cmd.current_dir(&rec.spec.cwd);
    }
    cmd.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let start = Instant::now();
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            failf(format!("replay: {}", e));
            return 2;
        }
    };
    let lock = Arc::new(Mutex::new(()));
    let pumps: Vec<_> = [
        ("out", Box::new(child.stdout.take().unwrap()) as Box<dyn Read + Send>),
        ("err", Box::new(child.stderr.take().unwrap()) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .map(|(ev, r)| {
        let lock = lock.clone();
        std::thread::spawn(move || {
            let br = std::io::BufReader::new(r);
            for line in br.split(b'\n').map_while(Result::ok) {
                let mut l = line;
                if l.last() == Some(&b'\r') {
                    l.pop();
                }
                emit(&lock, ev, id, &String::from_utf8_lossy(&l));
            }
        })
    })
    .collect();
    let mut status = None;
    let mut killed = false;
    let until = start + timeout;
    loop {
        if let Ok(Some(st)) = child.try_wait() {
            status = Some(st);
            break;
        }
        if Instant::now() >= until {
            killed = true;
            super::rtd::kill_pid(child.id());
            let _ = child.kill();
            let g = Instant::now() + REPLAY_KILL_GRACE;
            while Instant::now() < g {
                if let Ok(Some(st)) = child.try_wait() {
                    status = Some(st);
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let ms = start.elapsed().as_millis() as i64;
    if status.is_some() {
        for p in pumps {
            let _ = p.join();
        }
    }
    if killed {
        println_line(&protocol::killed_line(id, "timeout", ms));
        return 1;
    }
    let ok = status.map(|s| s.success()).unwrap_or(false);
    #[derive(serde::Serialize)]
    struct L {
        v: i64,
        ev: &'static str,
        id: i64,
        ok: bool,
        ms: i64,
    }
    println_line(&json_line(&L {
        v: protocol::V,
        ev: "job.result",
        id,
        ok,
        ms,
    }));
    if ok {
        0
    } else {
        1
    }
}

fn emit(lock: &Mutex<()>, ev: &'static str, id: i64, text: &str) {
    #[derive(serde::Serialize)]
    struct L<'a> {
        v: i64,
        ev: &'static str,
        id: i64,
        text: &'a str,
    }
    let line = json_line(&L {
        v: protocol::V,
        ev,
        id,
        text,
    });
    let _g = lock.lock().unwrap();
    println_line(&line);
}

/// "<file>:<job>", split at the last colon so a drive letter survives.
pub fn split_audit_ref(s: &str) -> Result<(String, i64), String> {
    let i = match s.rfind(':') {
        Some(i) if i > 0 && i != s.len() - 1 => i,
        _ => return Err("want <audit-file>:<job>".into()),
    };
    match s[i + 1..].parse::<i64>() {
        Ok(j) if j > 0 => Ok((s[..i].to_string(), j)),
        _ => Err(format!("job must be a positive number: {}", &s[i + 1..])),
    }
}

/// exec.LookPath: the first PATH entry holding an executable of that name.
pub fn look_path(name: &str) -> Option<std::path::PathBuf> {
    if name.contains('/') || (cfg!(windows) && name.contains('\\')) {
        let p = std::path::PathBuf::from(name);
        return p.is_file().then_some(p);
    }
    let path = std::env::var_os("PATH")?;
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
            .split(';')
            .filter(|e| !e.is_empty())
            .map(|e| e.to_ascii_lowercase())
            .collect()
    } else {
        vec![String::new()]
    };
    for dir in std::env::split_paths(&path) {
        for e in &exts {
            let cand = dir.join(format!("{}{}", name, e));
            if is_exec(&cand) {
                return Some(cand);
            }
        }
    }
    None
}

fn is_exec(p: &std::path::Path) -> bool {
    let Ok(m) = std::fs::metadata(p) else { return false };
    #[cfg(unix)]
    let may = std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0;
    #[cfg(not(unix))]
    let may = true;
    may && !m.is_dir()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn audit_ref() {
        assert_eq!(split_audit_ref("a.jsonl:3").unwrap(), ("a.jsonl".to_string(), 3));
        assert_eq!(split_audit_ref("C:\\x\\a.jsonl:12").unwrap().1, 12);
        assert!(split_audit_ref("a.jsonl").is_err());
        assert!(split_audit_ref("a:0").is_err());
    }
}
