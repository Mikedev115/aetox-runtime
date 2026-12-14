//! `fetch` and `install` (cmd/aetox-rt/main.go cmdFetch, cmdInstall).

use serde::Serialize;
use std::time::Instant;

use super::flag::FlagSet;
use super::pkg::{link, lock, registry, resolve, scripts, workspace};
use super::{failf, go_quote, json_line, join, npmfetch, println_line, report, PROTOCOL_V};

pub fn cmd_fetch(args: &[String]) -> i32 {
    let mut fs = FlagSet::new();
    fs.string("lock", "aetox.lock.json");
    fs.bool("refresh", false);
    if let Err(e) = fs.parse(args) {
        failf(format!("fetch: {}", e));
        return 2;
    }
    if !fs.args().is_empty() {
        failf(format!("fetch: unexpected argument {}", go_quote(&fs.args()[0])));
        return 2;
    }
    let cwd = super::getwd();
    let entries = match npmfetch::read_lock(&fs.get_str("lock")) {
        Ok(e) => e,
        Err(e) => {
            failf(format!("fetch: {}", e));
            return 2;
        }
    };
    let mut store = npmfetch::open_store(&cwd);
    store.refresh = fs.get_bool("refresh");
    let (lines, res) = store.fetch(&entries);
    let mut bad = 0;
    for l in &lines {
        println_line(&json_line(l));
        if !l.ok {
            bad += 1;
            failf(format!("fetch: {}@{}: {}", l.name, l.version, l.error));
        }
    }
    if res.is_err() || bad > 0 {
        return 1;
    }
    0
}

#[derive(Serialize, Default)]
struct InstallResult {
    v: i64,
    ev: &'static str,
    ok: bool,
    frozen: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    lock: String,
    packages: usize,
    skipped: usize,
    files: usize,
    dirs: usize,
    bins: usize,
    hardlinks: usize,
    copies: usize,
    linked: usize,
    workspaces: usize,
    scripts: usize,
    scripts_failed: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    script_runs: Vec<scripts::ScriptRun>,
    scripts_ran: Option<Vec<String>>,
    scripts_skipped: Option<Vec<String>>,
    bytes: u64,
    tarballs: i64,
    registry_requests: usize,
    revalidated: usize,
    packuments_cached: usize,
    ms: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    error: String,
    runtime: String,
}

fn print_install(r: &InstallResult) {
    println_line(&json_line(r));
}

pub fn cmd_install(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{}", super::USAGE);
        return 0;
    }
    let mut fs = FlagSet::new();
    fs.bool("frozen", false);
    fs.string("lock", "");
    fs.string("store", "");
    fs.bool("refresh", false);
    fs.bool("verbose", false);
    fs.string("allow-scripts", "");
    fs.bool("ignore-scripts", false);
    fs.string("script-timeout", "300s");
    if let Err(e) = fs.parse(args) {
        failf(format!("install: {}", e));
        return 2;
    }
    let allow_s = fs.get_str("allow-scripts");
    let (allow, allow_all) = match parse_allow_scripts(&allow_s) {
        Ok(r) => r,
        Err(e) => {
            failf(format!("install: --allow-scripts: {}", e));
            return 2;
        }
    };
    let ignore = fs.get_bool("ignore-scripts");
    if ignore && !allow_s.is_empty() {
        eprintln!("aetox-rt install: --ignore-scripts wins over --allow-scripts: no lifecycle script will run");
    }
    let deadline = match super::units::duration(&fs.get_str("script-timeout")) {
        Ok(d) => d,
        Err(e) => {
            failf(format!("install: --script-timeout: {}", e));
            return 2;
        }
    };
    if !fs.args().is_empty() {
        failf(format!("install: unexpected argument {}", go_quote(&fs.args()[0])));
        return 2;
    }
    let frozen = fs.get_bool("frozen");
    let refresh = fs.get_bool("refresh");
    let verbose = fs.get_bool("verbose");
    let cwd = super::getwd();
    let start = Instant::now();
    let manifest = match resolve::read_manifest(&join(&[&cwd, "package.json"])) {
        Ok(m) => m,
        Err(e) => {
            failf(format!("install: {}", e));
            return 2;
        }
    };
    let workspaces = match manifest
        .workspace_patterns()
        .and_then(|p| workspace::expand_workspaces(&cwd, &p))
    {
        Ok(w) => w,
        Err(e) => {
            failf(format!("install: {}", e));
            return 2;
        }
    };
    let store_flag = fs.get_str("store");
    let store_root = if store_flag.is_empty() { cwd.clone() } else { super::abs_string(&store_flag) };
    let mut st = npmfetch::open_store(&store_root);
    st.refresh = refresh;
    let client = registry::Client::new(&st.root, "", refresh);
    let fetcher = npmfetch::Fetcher::new(st);
    let ms = |s: &Instant| s.elapsed().as_millis() as i64;

    let (lock_path, lf) = match install_lock(&cwd, &fs.get_str("lock"), frozen, &manifest, &workspaces, &client) {
        Ok(r) => r,
        Err(e) => {
            failf(format!("install: {}", e));
            print_install(&InstallResult {
                v: PROTOCOL_V,
                ev: "install.result",
                frozen,
                error: e,
                ms: ms(&start),
                runtime: super::runtime_tag(),
                ..Default::default()
            });
            return 1;
        }
    };
    let logf = move |s: String| {
        if verbose {
            failf(format!("install: {}", s));
        }
    };
    let res = link::link(
        &lf,
        &fetcher,
        &link::LinkOptions {
            root: cwd.clone(),
            platform: link::current_platform(),
            workers: 0,
            log: Some(&logf),
            skip_report: true,
        },
    );
    let (tarballs, _) = fetcher.stats();
    let (requests, revalidated, hits) = client.counters();
    let stats = res.as_ref().map(|s| *s).unwrap_or_default();
    let mut line = InstallResult {
        v: PROTOCOL_V,
        ev: "install.result",
        ok: res.is_ok(),
        frozen,
        lock: super::to_slash(&lock_path),
        packages: stats.packages,
        skipped: stats.skipped,
        files: stats.files,
        dirs: stats.dirs,
        bins: stats.bins,
        hardlinks: stats.hardlinks,
        copies: stats.copies,
        linked: stats.links,
        workspaces: workspaces.len(),
        bytes: stats.bytes,
        tarballs,
        registry_requests: requests,
        revalidated,
        packuments_cached: hits,
        ms: ms(&start),
        runtime: super::runtime_tag(),
        ..Default::default()
    };
    if let Err(e) = res {
        line.error = e.clone();
        print_install(&line);
        failf(format!("install: {}", e));
        return 1;
    }
    let (rep, script_err) = scripts::run_scripts(
        &lf,
        &scripts::ScriptOptions {
            root: cwd.clone(),
            timeout: deadline,
            allow,
            allow_all,
            ignore,
            log: Some(&logf),
            stderr: true,
            verbose,
        },
    );
    line.scripts_failed = rep.ran.iter().filter(|r| !r.ok).count();
    line.scripts = rep.ran.len();
    line.script_runs = rep.ran.clone();
    line.scripts_ran = Some(rep.ran_ids());
    line.scripts_skipped = Some(rep.skipped_ids());
    report::set_scripts(rep.ran_ids(), rep.skipped_ids());
    if let Err(e) = script_err {
        line.ok = false;
        line.error = e.clone();
        line.ms = ms(&start);
        print_install(&line);
        report::write_if_enabled();
        failf(format!("install: {}", e));
        return 1;
    }
    line.ms = ms(&start);
    print_install(&line);
    let s = skipped_line(&rep, ignore);
    if !s.is_empty() {
        println_line(&s);
    }
    report::write_if_enabled();
    eprintln!(
        "aetox-rt install: {} packages, {} files linked from the store, {} linked directories, {} scripts{} in {}ms ({} tarballs, {} registry requests)",
        stats.packages,
        stats.files,
        stats.links,
        rep.ran.len(),
        skipped_note(rep.skipped.len()),
        line.ms,
        tarballs,
        requests
    );
    0
}

pub fn parse_allow_scripts(s: &str) -> Result<(Vec<String>, bool), String> {
    if s.trim().is_empty() {
        return Ok((Vec::new(), false));
    }
    let parts: Vec<&str> = s.split(',').collect();
    let mut names = Vec::new();
    for part in &parts {
        let name = part.trim();
        if name.is_empty() {
            return Err(format!("{} names no package", go_quote(s)));
        }
        if name == "*" {
            if parts.len() != 1 {
                return Err("* runs every package's scripts and cannot be combined with a name".into());
            }
            return Ok((Vec::new(), true));
        }
        names.push(name.to_string());
    }
    Ok((names, false))
}

fn skipped_line(rep: &scripts::ScriptReport, ignored: bool) -> String {
    if rep.skipped.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = rep
        .skipped
        .iter()
        .map(|s| format!("{} ({})", s.id(), s.scripts.join(", ")))
        .collect();
    let cause = if ignored {
        "--ignore-scripts was given, which is the default"
    } else {
        "not named by --allow-scripts; name a package, or *, to run them"
    };
    format!("aetox-rt install: no lifecycle scripts run for {} — {}", parts.join(", "), cause)
}

fn skipped_note(n: usize) -> String {
    match n {
        0 => String::new(),
        1 => " (1 package skipped)".into(),
        n => format!(" ({} packages skipped)", n),
    }
}

fn install_lock(
    cwd: &str,
    flag: &str,
    frozen: bool,
    m: &resolve::Manifest,
    ws: &[workspace::Workspace],
    client: &registry::Client,
) -> Result<(String, lock::Lockfile), String> {
    if !flag.is_empty() {
        let lf = lock::read_lockfile(flag)?;
        lf.check_sync(m, ws)?;
        return Ok((flag.to_string(), lf));
    }
    if frozen {
        let mut path = String::new();
        for name in [lock::LOCK_FILE_NAME, lock::NPM_LOCK_FILE_NAME] {
            let p = join(&[cwd, name]);
            if std::fs::metadata(&p).is_ok() {
                path = p;
                break;
            }
        }
        if path.is_empty() {
            return Err(format!(
                "--frozen wants a lockfile, and there is neither {} nor {}",
                lock::LOCK_FILE_NAME,
                lock::NPM_LOCK_FILE_NAME
            ));
        }
        let lf = lock::read_lockfile(&path)?;
        lf.check_sync(m, ws)?;
        return Ok((path, lf));
    }
    let own = join(&[cwd, lock::LOCK_FILE_NAME]);
    if std::fs::metadata(&own).is_ok() {
        if let Ok(lf) = lock::read_lockfile(&own) {
            if lf.check_sync(m, ws).is_ok() {
                return Ok((own, lf));
            }
        }
    }
    let ov = resolve::parse_overrides(m)?;
    let mut tree = resolve::Tree::new(
        std::sync::Arc::new(m.clone()),
        resolve::Resolver::new(client.clone(), ov),
        cwd,
    );
    tree.build()?;
    let lf = lock::from_tree(&tree);
    lock::write_lockfile(&own, &lf)?;
    Ok((own, lf))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn allow_scripts() {
        assert_eq!(parse_allow_scripts("").unwrap(), (vec![], false));
        assert_eq!(parse_allow_scripts("*").unwrap(), (vec![], true));
        assert_eq!(parse_allow_scripts("a, b").unwrap(), (vec!["a".to_string(), "b".to_string()], false));
        assert!(parse_allow_scripts("a,,b").is_err());
        assert!(parse_allow_scripts("*,a").is_err());
    }
}
