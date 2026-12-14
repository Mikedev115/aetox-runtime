//! `aetox-rt run <script>` and `aetox-rt x <bin>`: the two commands whose whole
//! job is somebody else's program. npm's order (pre<name>, <name>,
//! post<name>), npm's shell (`/bin/sh -c`, `cmd.exe /d /s /c`), npm's PATH (every
//! `node_modules/.bin` up to the root) and npm's lifecycle variables; `node` in a
//! script is real node unless `--aetox` puts this binary in front (Bun's `--bun`,
//! inverted). The project's own scripts run with every grant, said once on
//! stderr.

use super::flag::FlagSet;
use super::failf;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(serde::Deserialize, Default)]
struct PackageJson {
    #[serde(default)]
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    scripts: BTreeMap<String, String>,
}

fn read_package(dir: &str) -> Result<PackageJson, String> {
    let p = super::join(&[dir, "package.json"]);
    let b = super::read_file(&p)?;
    serde_json::from_slice(&b).map_err(|e| format!("{}: {}", p, e))
}

/// Every `node_modules/.bin` from dir up to the root, nearest first.
pub fn bin_dirs(dir: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = super::abs_string(dir);
    loop {
        out.push(super::join(&[&at, "node_modules", ".bin"]));
        let parent = super::dir(&at);
        if parent == at {
            return out;
        }
        at = parent;
    }
}

/// One command line the way npm runs a script. Ok(status) or Err(spawn error).
pub fn run_shell_line(line: &str, dir: &str, env: &[(String, String)]) -> Result<std::process::ExitStatus, String> {
    let mut c;
    let mut tmp: Option<PathBuf> = None;
    if cfg!(windows) {
        // A one-line .cmd file: a quoted program path does not survive being
        // handed to cmd.exe as one argv element.
        let (p, mut f) = super::create_temp(&std::env::temp_dir(), "aetox-rt-line-*.cmd")?;
        use std::io::Write;
        f.write_all(format!("@echo off\r\n{}\r\n", line).as_bytes())
            .map_err(|e| e.to_string())?;
        drop(f);
        let com = std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".into());
        c = std::process::Command::new(com);
        c.args(["/d", "/s", "/c"]).arg(&p);
        tmp = Some(p);
    } else {
        let shell = if Path::new("/bin/sh").exists() { "/bin/sh" } else { "sh" };
        c = std::process::Command::new(shell);
        c.arg("-c").arg(line);
    }
    c.current_dir(dir).env_clear().envs(env.iter().map(|(k, v)| (k, v)));
    let r = c.status().map_err(|e| e.to_string());
    if let Some(p) = tmp {
        let _ = std::fs::remove_file(p);
    }
    r
}

/// The directory `--aetox` puts in front of PATH: a `node` that is this binary
/// with all grants.
fn shim_dir() -> Result<String, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = super::mkdir_temp(None, "aetox-rt-shim-")?;
    let me = me.display().to_string();
    if cfg!(windows) {
        std::fs::write(dir.join("node.cmd"), format!("@\"{}\" -A %*\r\n", me)).map_err(|e| e.to_string())?;
    } else {
        let p = dir.join("node");
        std::fs::write(&p, format!("#!/bin/sh\nexec \"{}\" -A \"$@\"\n", me)).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755));
        }
    }
    Ok(super::path_string(&dir))
}

const LIST_SEP: &str = if cfg!(windows) { ";" } else { ":" };

fn script_env(dir: &str, pkg: Option<&PackageJson>, event: &str, line: &str, aetox: bool) -> Result<Vec<(String, String)>, String> {
    let mut env: BTreeMap<String, String> = BTreeMap::new();
    for (k, v) in std::env::vars_os() {
        if let (Some(k), Some(v)) = (k.to_str(), v.to_str()) {
            if !k.is_empty() {
                env.insert(k.to_string(), v.to_string());
            }
        }
    }
    env.insert("npm_lifecycle_event".into(), event.into());
    env.insert("npm_lifecycle_script".into(), line.into());
    env.insert(
        "npm_package_json".into(),
        super::abs_string(&super::join(&[dir, "package.json"])),
    );
    if let Some(p) = pkg {
        if !p.name.is_empty() {
            env.insert("npm_package_name".into(), p.name.clone());
        }
        if !p.version.is_empty() {
            env.insert("npm_package_version".into(), p.version.clone());
        }
    }
    let mut parts = bin_dirs(dir);
    if aetox {
        parts.insert(0, shim_dir()?);
    }
    if let Some(old) = env.get("PATH").filter(|s| !s.is_empty()) {
        parts.push(old.clone());
    }
    env.insert("PATH".into(), parts.join(LIST_SEP));
    if let Some(old) = env.get("Path").filter(|s| !s.is_empty()).cloned() {
        let mut p2 = bin_dirs(dir);
        if aetox {
            p2.insert(0, parts[0].clone());
        }
        p2.push(old);
        env.insert("Path".into(), p2.join(LIST_SEP));
    }
    Ok(env.into_iter().collect())
}

pub fn cmd_run_script(args: &[String]) -> i32 {
    let mut fs = FlagSet::new();
    fs.string("dir", "");
    fs.bool("aetox", false);
    let _ = fs.parse(args);
    let rest = fs.args().to_vec();
    if rest.is_empty() {
        failf("run-script: missing the script name");
        return 2;
    }
    let (name, script_args) = (rest[0].clone(), rest[1..].to_vec());
    let mut dir = fs.get_str("dir");
    if dir.is_empty() {
        dir = super::getwd();
    }
    let aetox = fs.get_bool("aetox");
    let pkg = match read_package(&dir) {
        Ok(p) => p,
        Err(e) => {
            failf(format!("run-script: {}", e));
            return 2;
        }
    };
    if !pkg.scripts.contains_key(&name) {
        let names: Vec<&str> = pkg.scripts.keys().map(String::as_str).collect();
        failf(format!(
            "run-script: {:?} is not a script of {} (scripts: {})",
            name,
            dir,
            names.join(", ")
        ));
        return 2;
    }
    let which = if aetox { "aetox-rt" } else { "real node" };
    eprintln!(
        "aetox-rt: {}: the project's own script, all grants (-A) to anything it starts; `node` is {}",
        name, which
    );
    for event in [format!("pre{}", name), name.clone(), format!("post{}", name)] {
        let Some(line) = pkg.scripts.get(&event) else { continue };
        let mut line = line.clone();
        if event == name && !script_args.is_empty() {
            line = format!("{} {}", line, script_args.join(" "));
        }
        let env = match script_env(&dir, Some(&pkg), &event, &line, aetox) {
            Ok(e) => e,
            Err(e) => {
                failf(format!("run-script: {}", e));
                return 2;
            }
        };
        match run_shell_line(&line, &dir, &env) {
            Ok(st) if st.success() => {}
            Ok(st) => {
                let mut code = super::exit_code(&st);
                if code <= 0 {
                    code = 1;
                }
                eprintln!("aetox-rt: {} failed (exit {})", event, code);
                return code;
            }
            Err(e) => {
                failf(format!("run-script: {}: {}", event, e));
                return 2;
            }
        }
    }
    0
}

fn bin_names(name: &str) -> Vec<String> {
    if cfg!(windows) {
        vec![
            format!("{}.cmd", name),
            format!("{}.exe", name),
            format!("{}.bat", name),
            format!("{}.ps1", name),
            name.to_string(),
        ]
    } else {
        vec![name.to_string()]
    }
}

fn find_bin(name: &str) -> Option<String> {
    for dir in bin_dirs(&super::getwd()) {
        for n in bin_names(name) {
            let p = super::join(&[&dir, &n]);
            if super::is_file(Path::new(&p)) {
                return Some(p);
            }
        }
    }
    None
}

fn cache_project(bin: &str) -> Result<String, String> {
    let base = user_cache_dir()?;
    Ok(super::join(&[&base, "aetox-rt", "x", bin]))
}

/// os.UserCacheDir.
pub fn user_cache_dir() -> Result<String, String> {
    if cfg!(windows) {
        return std::env::var("LocalAppData")
            .ok()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "%LocalAppData% is not defined".into());
    }
    if cfg!(target_os = "macos") {
        let h = std::env::var("HOME").map_err(|_| "$HOME is not defined".to_string())?;
        return Ok(format!("{}/Library/Caches", h));
    }
    if let Ok(x) = std::env::var("XDG_CACHE_HOME") {
        if !x.is_empty() {
            return Ok(x);
        }
    }
    let h = std::env::var("HOME").map_err(|_| "neither $XDG_CACHE_HOME nor $HOME are defined".to_string())?;
    Ok(format!("{}/.cache", h))
}

pub fn cmd_x(args: &[String]) -> i32 {
    let mut fs = FlagSet::new();
    fs.string("package", "");
    fs.bool("no-install", false);
    fs.bool("aetox", false);
    let dash = args.iter().position(|a| a == "--").map(|i| i + 1);
    let _ = fs.parse(args);
    let rest: Vec<String> = match dash {
        Some(d) if d <= args.len() => args[d..].to_vec(),
        _ => fs.args().to_vec(),
    };
    if rest.is_empty() {
        failf("x: missing the binary to run");
        return 2;
    }
    let (bin, bin_args) = (rest[0].clone(), rest[1..].to_vec());
    let mut path = find_bin(&bin);
    let mut installed = String::new();
    if path.is_none() {
        if fs.get_bool("no-install") {
            failf(format!("x: {:?} is not in node_modules/.bin, and --no-install was given", bin));
            return 2;
        }
        let want = match fs.get_str("package") {
            p if !p.is_empty() => p,
            _ => bin.clone(),
        };
        let dir = match cache_project(&bin) {
            Ok(d) => d,
            Err(e) => {
                failf(format!("x: {}", e));
                return 2;
            }
        };
        if let Err(e) = std::fs::create_dir_all(&dir) {
            failf(format!("x: {}", e));
            return 2;
        }
        let manifest = super::join(&[&dir, "package.json"]);
        if std::fs::metadata(&manifest).is_err() {
            let body = format!(
                "{{\n  \"name\": \"aetox-rt-x\",\n  \"private\": true,\n  \"dependencies\": {{\"{}\": \"latest\"}}\n}}\n",
                want
            );
            if let Err(e) = std::fs::write(&manifest, body) {
                failf(format!("x: {}", e));
                return 2;
            }
        }
        eprintln!(
            "aetox-rt: x: {:?} is not installed here; installing {} into {}",
            bin, want, dir
        );
        // The project's own installer, as its own process in that directory.
        let me = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("aetox-rt"));
        let code = match std::process::Command::new(me).arg("install").current_dir(&dir).status() {
            Ok(s) => super::exit_code(&s),
            Err(e) => {
                failf(format!("x: {}", e));
                2
            }
        };
        if code != 0 {
            failf(format!("x: installing {} failed", want));
            return code;
        }
        installed = dir.clone();
        path = find_bin(&bin);
        if path.is_none() {
            for n in [format!("{}.cmd", bin), format!("{}.exe", bin), format!("{}.ps1", bin), bin.clone()] {
                let p = super::join(&[&installed, "node_modules", ".bin", &n]);
                if super::is_file(Path::new(&p)) {
                    path = Some(p);
                    break;
                }
            }
        }
        if path.is_none() {
            failf(format!("x: {} was installed but has no {:?} in node_modules/.bin", want, bin));
            return 2;
        }
    }
    let path = path.unwrap();
    eprintln!(
        "aetox-rt: x {}: the package's own binary, all grants (-A) to anything it starts",
        bin
    );
    let pkg_dir = super::dir(&super::dir(&super::dir(&path)));
    let env = match script_env(&pkg_dir, None, &format!("x:{}", bin), &path, fs.get_bool("aetox")) {
        Ok(e) => e,
        Err(e) => {
            failf(format!("x: {}", e));
            return 2;
        }
    };
    let cwd = if installed.is_empty() { super::getwd() } else { installed };
    let quoted: Vec<String> = bin_args.iter().map(|a| quote(a)).collect();
    let line = format!("{} {}", quote(&path), quoted.join(" "));
    match run_shell_line(&line, &cwd, &env) {
        Ok(st) if st.success() => 0,
        Ok(st) if super::exit_code(&st) > 0 => super::exit_code(&st),
        Ok(st) => {
            failf(format!("x: {}", super::rtd::exit_string(&st)));
            2
        }
        Err(e) => {
            failf(format!("x: {}", e));
            2
        }
    }
}

fn quote(s: &str) -> String {
    if cfg!(windows) {
        format!("\"{}\"", s)
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}
