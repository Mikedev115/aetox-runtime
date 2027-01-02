//! `aetox-rt go --sandbox`: the person's go, and the tests and programs it starts,
//! in the sandbox. What `go` keeps is kept apart from the person's own: a program in
//! a sandbox that could write to their build cache would be in their next build.
//!
//! The modules of the project are brought in beforehand, outside, by `go mod
//! download`: it runs nothing of them and checks each against go.sum.

use super::super::{failf, join};
use super::{real, Allow, Spec};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

type Facts = BTreeMap<String, String>;

pub fn cmd(go: &Path, allow: &Allow, args: &[String]) -> i32 {
    match prepare(go, allow, args) {
        Ok((argv, cwd, env, read, write)) => super::run("go", &Spec { argv: &argv, cwd: &cwd, env, read, write, net: allow.net, memory: 0, piped: false }),
        Err(e) => {
            failf(format!("go: nothing was run: {e}"));
            2
        }
    }
}

type Ready = (Vec<String>, PathBuf, Vec<(String, String)>, Vec<PathBuf>, Vec<PathBuf>);

fn prepare(go: &Path, allow: &Allow, args: &[String]) -> Result<Ready, String> {
    let cwd = real(Path::new("."))?;
    let out = Command::new(go).args(["env", "-json"]).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    let facts: Facts = serde_json::from_slice(&out.stdout).map_err(|_| format!("go env: {}", String::from_utf8_lossy(&out.stderr).trim()))?;
    let fact = |k: &str| facts.get(k).map(String::as_str).unwrap_or("");
    let (gomod, work) = (Path::new(fact("GOMOD")), Path::new(fact("GOWORK")));
    let project = [work, gomod].into_iter().find(|f| f.is_file()).and_then(Path::parent).map(real).transpose()?.unwrap_or_else(|| cwd.clone());
    super::narrow(&project)?;
    let (mut read, mut write) = allow.folders()?;
    let root = real(Path::new(fact("GOROOT")))?;
    let keep = super::store("go", &project)?;
    let modules = super::store("go-modules", Path::new(""))?;
    for d in ["cache", "path"] {
        std::fs::create_dir_all(keep.join(d)).map_err(|e| e.to_string())?;
    }
    download(go, &facts, &project, &modules, &keep.join("modules"))?;

    let mut env: BTreeMap<String, String> = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .filter(|(k, _)| k.starts_with("GO") || k.starts_with("CGO_"))
        .collect();
    // What `go env -w` set; the file it is in is not seen from inside.
    for k in ["GOFLAGS", "GOEXPERIMENT", "GOOS", "GOARCH", "GOAMD64", "GOARM64"] {
        if !fact(k).is_empty() {
            env.insert(k.into(), fact(k).into());
        }
    }
    env.extend(allow.vars());
    let path = |p: PathBuf| p.to_string_lossy().into_owned();
    env.entry("PATH".into()).or_insert_with(|| super::system_path(Some(&root.join("bin"))));
    for (k, v) in [
        ("GOROOT", path(root.clone())),
        ("GOCACHE", path(keep.join("cache"))),
        ("GOMODCACHE", path(modules.clone())),
        ("GOPATH", path(keep.join("path"))),
        ("GOENV", "off".into()),
        ("GOTELEMETRY", "off".into()),
        ("GOTOOLCHAIN", "local".into()),
    ] {
        env.insert(k.into(), v);
    }
    ["GOTMPDIR", "GOBIN"].iter().for_each(|k| {
        env.remove(*k);
    });
    if !allow.net {
        // Its own word for a module that is missing, and not a look-up that fails.
        env.insert("GOPROXY".into(), "off".into());
    }
    let mut argv = vec![path(root.join("bin").join(format!("go{}", std::env::consts::EXE_SUFFIX)))];
    argv.extend(args.iter().cloned());
    read.extend([root, modules]);
    write.extend([project, keep]);
    Ok((argv, cwd, env.into_iter().collect(), read, write))
}

/// Puts every module of the project into `to`, unless nothing changed since `note`.
fn download(go: &Path, facts: &Facts, project: &Path, to: &Path, note: &Path) -> Result<(), String> {
    let text = |f: &str| std::fs::read_to_string(project.join(f)).unwrap_or_default();
    let (gomod, work) = (text("go.mod"), text("go.work"));
    let vendored = project.join("vendor").join("modules.txt").is_file();
    if work.is_empty() && (vendored || !gomod.contains("require")) {
        return Ok(());
    }
    // The modules of a workspace each have files of their own.
    let mut seen = format!("{gomod}\n{work}\n{}\n{}", text("go.sum"), text("go.work.sum"));
    for w in work.split_whitespace().filter(|w| w.starts_with('.')) {
        seen += &text(&join(&[w, "go.mod"]));
        seen += &text(&join(&[w, "go.sum"]));
    }
    let d = ring::digest::digest(&ring::digest::SHA256, seen.as_bytes());
    let id: String = d.as_ref().iter().map(|b| format!("{:02x}", b)).collect();
    if std::fs::read_to_string(note).is_ok_and(|n| n == id) {
        return Ok(());
    }
    let run = |own: bool| {
        let mut c = Command::new(go);
        c.args(["mod", "download"]).current_dir(project).stdin(Stdio::null());
        c.env("GOMODCACHE", to).env("GOFLAGS", "");
        if own {
            // First what this computer has: no network, and no name of a private
            // module goes to anybody.
            let have = join(&[facts.get("GOMODCACHE").map(String::as_str).unwrap_or(""), "cache", "download"]);
            c.env("GOPROXY", crate::host::file_url(Path::new(&have)).replace('%', "%25").replace(' ', "%20"));
            c.env("GONOPROXY", "none").env("GOVCS", "*:off").env("GOSUMDB", "off").env_remove("GOPRIVATE");
        }
        c.output().map_err(|e| e.to_string())
    };
    if !run(true)?.status.success() {
        let out = run(false)?;
        if !out.status.success() {
            return Err(format!("the modules of the project could not be brought in: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
    }
    let _ = std::fs::write(note, id);
    Ok(())
}
