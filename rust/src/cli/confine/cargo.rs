//! `aetox-rt cargo --sandbox`: the person's cargo, with the build scripts, macros,
//! tests and programs it runs, in the sandbox.
//!
//! The crates of Cargo.lock are brought in beforehand, outside, by `cargo fetch`:
//! it runs none of them and checks each against the lock file. It is started away
//! from the project, whose `.cargo/config.toml` may name programs to start.

use super::super::failf;
use super::{real, Allow, Spec};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const EXE: &str = std::env::consts::EXE_SUFFIX;

pub fn cmd(cargo: &Path, allow: &Allow, args: &[String]) -> i32 {
    match prepare(cargo, allow, args) {
        Ok((argv, cwd, env, read, write)) => super::run("cargo", &Spec { argv: &argv, cwd: &cwd, env, read, write, net: allow.net, memory: 0, piped: false }),
        Err(e) => {
            failf(format!("cargo: nothing was run: {e}"));
            2
        }
    }
}

type Ready = (Vec<String>, PathBuf, Vec<(String, String)>, Vec<PathBuf>, Vec<PathBuf>);

fn prepare(cargo: &Path, allow: &Allow, args: &[String]) -> Result<Ready, String> {
    let cwd = real(Path::new("."))?;
    let (chosen, args) = match args.first().and_then(|a| a.strip_prefix('+')) {
        Some(t) => (Some(t), &args[1..]),
        None => (None, args),
    };
    let tools = toolchain(cargo, chosen)?;
    let bin = tools.join("bin");
    let tool = |n: &str| bin.join(format!("{n}{EXE}"));
    let path = |p: &Path| p.to_string_lossy().into_owned();
    let manifest = args
        .iter()
        .enumerate()
        .find_map(|(i, a)| a.strip_prefix("--manifest-path=").map(String::from).or_else(|| (a == "--manifest-path").then(|| args.get(i + 1).cloned()).flatten()))
        .map(|m| real(Path::new(&m)))
        .transpose()?
        .or_else(|| cwd.ancestors().map(|d| d.join("Cargo.toml")).find(|f| f.is_file()));
    let (project, manifests) = match &manifest {
        Some(m) => workspace(&tool("cargo"), m)?,
        None => (cwd.clone(), Vec::new()),
    };
    super::narrow(&project)?;
    let (mut read, mut write) = allow.folders()?;
    let keep = super::store("cargo", &project)?;
    let home = super::store("cargo-home", Path::new(""))?;
    if let Some(m) = &manifest {
        fetch(&tool, m, &manifests, &project, &home, &keep.join("crates"))?;
    }

    // Names of the build and no others: a token is in a name like these too.
    let passed = |k: &str| {
        matches!(k, "RUSTFLAGS" | "RUSTDOCFLAGS" | "RUST_BACKTRACE" | "RUST_LOG" | "RUST_TEST_THREADS" | "RUST_MIN_STACK" | "CARGO_INCREMENTAL")
            || ["CARGO_PROFILE_", "CARGO_TERM_"].iter().any(|p| k.starts_with(p))
            || matches!(k, "CARGO_BUILD_JOBS" | "CARGO_BUILD_TARGET")
    };
    let mut env: BTreeMap<String, String> = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .filter(|(k, _)| passed(k))
        .collect();
    env.insert("PATH".into(), super::system_path(Some(&bin)));
    #[cfg(windows)]
    if path(&tools).ends_with("-msvc") {
        let msvc = msvc()?;
        let linker = msvc.get("PATH").cloned().unwrap_or_default();
        env.extend(msvc);
        env.insert("PATH".into(), format!("{};{linker}", super::system_path(Some(&bin))));
    }
    env.extend(allow.vars());
    // A target folder that the person keeps elsewhere is not the sandbox's to write.
    if let Some(t) = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from) {
        let t = if t.is_absolute() { t } else { cwd.join(t) };
        let inside = write.iter().chain([&project]).any(|w| t.starts_with(w));
        env.insert("CARGO_TARGET_DIR".into(), path(&if inside { t } else { keep.join("target") }));
    }
    for (k, v) in [("CARGO_HOME", path(&home)), ("RUSTC", path(&tool("rustc"))), ("RUSTDOC", path(&tool("rustdoc")))] {
        env.insert(k.into(), v);
    }
    if !allow.net {
        env.insert("CARGO_NET_OFFLINE".into(), "true".into());
    }
    let mut argv = vec![path(&tool("cargo"))];
    argv.extend(args.iter().cloned());
    // Not the documentation beside them: 66,000 files that nothing here reads.
    if tools.join("lib").join("rustlib").is_dir() && !tools.starts_with("/usr") {
        read.extend([bin, tools.join("lib")]);
    }
    read.push(home);
    write.extend([project, keep]);
    Ok((argv, cwd, env.into_iter().collect(), read, write))
}

/// The folder of the Rust that is chosen here, of rustup or of the system.
fn toolchain(cargo: &Path, chosen: Option<&str>) -> Result<PathBuf, String> {
    let up = |p: PathBuf| p.parent().and_then(Path::parent).map(Path::to_path_buf).ok_or_else(|| format!("{}: no toolchain around it", p.display()));
    let Some(rustup) = crate::cli::replay::look_path("rustup") else {
        return up(real(cargo)?);
    };
    let mut c = Command::new(&rustup);
    c.arg("which");
    if let Some(t) = chosen {
        c.args(["--toolchain", t]);
    }
    let out = c.arg("cargo").stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let found = real(Path::new(String::from_utf8_lossy(&out.stdout).trim()))?;
    let all = Command::new(rustup).args(["show", "home"]).output().map_err(|e| e.to_string())?;
    let all = real(&PathBuf::from(String::from_utf8_lossy(&all.stdout).trim()).join("toolchains"))?;
    // A rust-toolchain.toml may name any folder, and some of this is run outside.
    if !found.starts_with(&all) {
        return Err(format!("the project chooses a Rust outside {}: {}", all.display(), found.display()));
    }
    up(found)
}

/// A cargo outside the sandbox, standing where no project's configuration is.
fn outside(cargo: &Path) -> Result<Command, String> {
    let home = super::home()?;
    std::fs::create_dir_all(&home).map_err(|e| crate::cli::io_err_op("mkdir", &home, &e))?;
    let mut c = Command::new(cargo);
    c.current_dir(home).stdin(Stdio::null()).env_remove("RUSTC_WRAPPER").env_remove("RUSTC_WORKSPACE_WRAPPER");
    c.env("RUSTC", cargo.with_file_name(format!("rustc{EXE}")));
    Ok(c)
}

/// The folder of the workspace, and the manifest of every package in it.
fn workspace(cargo: &Path, manifest: &Path) -> Result<(PathBuf, Vec<PathBuf>), String> {
    let out = outside(cargo)?
        .args(["metadata", "--no-deps", "--format-version=1", "--offline", "--manifest-path"])
        .arg(manifest)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let all: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| format!("cargo metadata: {e}"))?;
    let packages = all["packages"].as_array().into_iter().flatten();
    let root = real(Path::new(all["workspace_root"].as_str().ok_or("cargo metadata names no folder")?))?;
    Ok((root, packages.filter_map(|p| p["manifest_path"].as_str()).map(PathBuf::from).collect()))
}

/// Puts the crates of the project into `home`, unless nothing changed since `note`.
fn fetch(tool: &dyn Fn(&str) -> PathBuf, manifest: &Path, manifests: &[PathBuf], project: &Path, home: &Path, note: &Path) -> Result<(), String> {
    let lock = || std::fs::read_to_string(project.join("Cargo.lock")).unwrap_or_default();
    let mut toml = std::fs::read_to_string(project.join("Cargo.toml")).unwrap_or_default();
    manifests.iter().for_each(|m| toml += &std::fs::read_to_string(m).unwrap_or_default());
    if !toml.contains("dependencies") && !lock().contains("\nsource = ") {
        return Ok(());
    }
    let id = |lock: &str| {
        let d = ring::digest::digest(&ring::digest::SHA256, format!("{lock}\n{toml}").as_bytes());
        d.as_ref().iter().map(|b| format!("{:02x}", b)).collect::<String>()
    };
    if std::fs::read_to_string(note).is_ok_and(|n| n == id(&lock())) {
        return Ok(());
    }
    take_over(&lock(), home);
    let run = |offline: bool| {
        let mut c = outside(&tool("cargo"))?;
        c.arg("fetch").arg("--manifest-path").arg(manifest).env("CARGO_HOME", home);
        if offline {
            c.arg("--offline");
        }
        c.output().map_err(|e| e.to_string())
    };
    if !run(true)?.status.success() {
        let out = run(false)?;
        if !out.status.success() {
            return Err(format!("the crates of the project could not be brought in: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
    }
    let _ = std::fs::write(note, id(&lock()));
    Ok(())
}

/// Copies what the person's cargo already has of the locked crates, so that they are
/// not downloaded again. cargo checks each copy against the lock file.
fn take_over(lock: &str, home: &Path) {
    let theirs = std::env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?).join(".cargo")));
    let Some(theirs) = theirs.map(|t| t.join("registry")) else { return };
    let ours = home.join("registry");
    let copy = |rel: &Path| {
        let (from, to) = (theirs.join(rel), ours.join(rel));
        if from.is_file() && !to.is_file() {
            let _ = to.parent().map(std::fs::create_dir_all);
            let _ = std::fs::copy(from, to);
        }
    };
    let field = |l: &str, k: &str| l.strip_prefix(k)?.strip_prefix(" = \"")?.strip_suffix('"').map(String::from);
    let mut crates = Vec::new();
    for l in lock.lines() {
        if let Some(n) = field(l, "name") {
            crates.push((n, String::new()));
        } else if let (Some(v), Some(last)) = (field(l, "version"), crates.last_mut()) {
            last.1 = v;
        }
    }
    for e in std::fs::read_dir(theirs.join("index")).into_iter().flatten().flatten() {
        let source = e.file_name();
        let (index, cache) = (Path::new("index").join(&source), Path::new("cache").join(&source));
        copy(&index.join("config.json"));
        for (name, version) in &crates {
            let n = name.to_lowercase();
            let at = match n.len() {
                0 => continue,
                1 => format!("1/{n}"),
                2 => format!("2/{n}"),
                3 => format!("3/{}/{n}", &n[..1]),
                _ => format!("{}/{}/{n}", &n[..2], &n[2..4]),
            };
            copy(&index.join(".cache").join(at));
            copy(&cache.join(format!("{name}-{version}.crate")));
        }
    }
}

/// What Visual Studio's own script says its linker needs. rustc asks the computer
/// for it, and is not answered in a container. Kept until another is installed.
#[cfg(windows)]
fn msvc() -> Result<BTreeMap<String, String>, String> {
    let programs = std::env::var("ProgramFiles(x86)").unwrap_or_else(|_| r"C:\Program Files (x86)".into());
    let none = "no Visual Studio with the C++ tools is installed, and this Rust links with its linker";
    let out = Command::new(Path::new(&programs).join(r"Microsoft Visual Studio\Installer\vswhere.exe"))
        .args(["-latest", "-products", "*", "-requires", "Microsoft.VisualStudio.Component.VC.Tools.x86.x64", "-property", "installationPath"])
        .output()
        .map_err(|_| none)?;
    let root = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    let version = std::fs::read_to_string(root.join(r"VC\Auxiliary\Build\Microsoft.VCToolsVersion.default.txt")).map_err(|_| none)?;
    let kept = super::store("msvc", Path::new(&format!("{}|{}", root.display(), version.trim())))?.join("env.json");
    if let Some(m) = std::fs::read(&kept).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
        return Ok(m);
    }
    const NAMES: [&str; 11] = ["PATH", "LIB", "LIBPATH", "INCLUDE", "VCINSTALLDIR", "VCToolsInstallDir", "VSCMD_ARG_TGT_ARCH", "VisualStudioVersion", "WindowsSdkDir", "WindowsSDKVersion", "UCRTVersion"];
    let line = format!("@call \"{}\" >nul && set\r\n", root.join(r"VC\Auxiliary\Build\vcvars64.bat").display());
    let (script, mut f) = crate::cli::create_temp(&std::env::temp_dir(), "aetox-rt-vc-*.cmd")?;
    std::io::Write::write_all(&mut f, line.as_bytes()).map_err(|e| e.to_string())?;
    drop(f);
    let out = Command::new("cmd").args(["/d", "/c"]).arg(&script).env("PATH", super::system_path(None)).output();
    let _ = std::fs::remove_file(&script);
    let text = String::from_utf8_lossy(&out.map_err(|e| e.to_string())?.stdout).into_owned();
    let found: BTreeMap<String, String> = text
        .lines()
        .filter_map(|l| l.split_once('='))
        .filter_map(|(k, v)| Some((NAMES.iter().find(|n| n.eq_ignore_ascii_case(k))?.to_string(), v.trim_end().to_string())))
        .collect();
    if !found.contains_key("LIB") {
        return Err(none.into());
    }
    let _ = std::fs::write(&kept, serde_json::to_vec(&found).unwrap_or_default());
    Ok(found)
}
