//! node's `-e`/`--eval` and `-p`/`--print`: code typed on the command line, run
//! through the same in-process `run` a file gets. The code is a CommonJS file
//! written into the job's directory, so `require('./x')` resolves against the
//! directory the person stands in, and removed after the job.

use super::flag::FlagSet;
use super::run::Common;
use super::{failf, mkdir_temp};
use std::collections::HashMap;

/// Whether args ask for -e/-p before any positional argument.
pub fn has_eval_flag(args: &[String]) -> bool {
    for a in args {
        if !a.starts_with('-') || a == "--" {
            return false;
        }
        if matches!(a.as_str(), "-e" | "--eval" | "-p" | "--print")
            || ["-e=", "--eval=", "-p=", "--print="].iter().any(|p| a.starts_with(p))
        {
            return true;
        }
    }
    false
}

pub fn cmd_eval(args: &[String]) -> i32 {
    let mut fs = FlagSet::new();
    Common::bind(&mut fs);
    for n in ["e", "eval", "p", "print"] {
        fs.string(n, "");
    }
    fs.bool("watch", false);
    if let Err(e) = fs.parse(args) {
        failf(format!("eval: {}", e));
        return 2;
    }
    let c = match Common::finish(&fs) {
        Ok(c) => c,
        Err(e) => {
            failf(format!("eval: {}", e));
            return 2;
        }
    };
    let mut given = HashMap::new();
    let mut val = HashMap::new();
    for n in ["e", "eval", "p", "print"] {
        given.insert(n, fs.visited(n));
        val.insert(n, fs.get_str(n));
    }
    let (code, printing) = match eval_code(&given, &val) {
        Ok(x) => x,
        Err(e) => {
            failf(format!("eval: {}", e));
            return 2;
        }
    };
    if fs.get_bool("watch") {
        failf("eval: --watch needs a script: give it to run, not to -e/-p");
        return 2;
    }
    let cwd = super::getwd();
    let rtd = match super::rtd::discover() {
        Ok(p) => p,
        Err(e) => {
            failf(e);
            return 2;
        }
    };
    let path = match write_eval_file(&cwd, &eval_source_for_run(&code, printing)) {
        Ok(p) => p,
        Err(e) => {
            failf(format!("eval: {}", e));
            return 2;
        }
    };
    let mut argv: Vec<String> = vec!["run".into()];
    argv.extend(c.run_args());
    argv.push("--".into());
    argv.push(path.clone());
    argv.extend(fs.args().iter().cloned());
    let st = std::process::Command::new(&rtd).args(&argv).current_dir(&cwd).status();
    let _ = std::fs::remove_file(&path);
    match st {
        Ok(s) if s.success() => 0,
        Ok(s) => match s.code() {
            Some(c) if c > 0 => c,
            _ => 1,
        },
        Err(e) => {
            failf(format!("eval: {}", e));
            2
        }
    }
}

/// The file `-e`/`-p` run: the code as typed, and for -p the line that prints
/// the value the way node prints it.
pub fn eval_source_for_run(code: &str, printing: bool) -> String {
    if printing {
        let mut b = String::from(r#"const __aetoxUtil=require("node:util"),__aetoxValue=("#);
        b.push_str(code);
        b.push_str(");\n");
        b.push_str(r#"process.stdout.write((typeof __aetoxValue==="string"?__aetoxValue:__aetoxUtil.inspect(__aetoxValue,{colors:false,depth:2}))+"\n");"#);
        b.push('\n');
        return b;
    }
    format!("{}\n", code)
}

pub fn eval_code(given: &HashMap<&str, bool>, val: &HashMap<&str, String>) -> Result<(String, bool), String> {
    let g = |k: &str| given.get(k).copied().unwrap_or(false);
    let v = |k: &str| val.get(k).cloned().unwrap_or_default();
    if g("e") && g("eval") {
        return Err("-e and --eval are one flag, give it once".into());
    }
    if g("p") && g("print") {
        return Err("-p and --print are one flag, give it once".into());
    }
    let eval = g("e") || g("eval");
    let print = g("p") || g("print");
    if eval && print {
        return Err("-e/--eval cannot be used with -p/--print".into());
    }
    if print {
        let s = v("p") + &v("print");
        if s.is_empty() {
            return Ok(("void 0".into(), true));
        }
        return Ok((s, true));
    }
    if eval {
        return Ok((v("e") + &v("eval"), false));
    }
    Err("want code: -e <code> runs it, -p <expression> prints its value".into())
}

fn write_eval_file(cwd: &str, src: &str) -> Result<String, String> {
    use std::io::Write;
    let dir = super::abs(cwd);
    let (p, mut f) = super::create_temp(&dir, ".aetox-eval-*.cjs")
        .map_err(|e| format!("cannot write the eval file into {}: {}", dir.display(), e))?;
    let _ = mkdir_temp; // (shared helper; unused here)
    if let Err(e) = f.write_all(src.as_bytes()) {
        let _ = std::fs::remove_file(&p);
        return Err(e.to_string());
    }
    Ok(super::path_string(&p))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn s(a: &[&str]) -> Vec<String> {
        a.iter().map(|x| x.to_string()).collect()
    }
    #[test]
    fn eval_flag() {
        assert!(has_eval_flag(&s(&["-e", "1"])));
        assert!(has_eval_flag(&s(&["--allow-fs=.", "-p", "1"])));
        assert!(!has_eval_flag(&s(&["run", "-e"])));
        assert!(has_eval_flag(&s(&["--print=1"])));
    }
    #[test]
    fn code_pick() {
        let mut g = HashMap::new();
        let mut v = HashMap::new();
        g.insert("p", true);
        v.insert("p", String::new());
        assert_eq!(eval_code(&g, &v).unwrap(), ("void 0".to_string(), true));
        g.insert("e", true);
        assert!(eval_code(&g, &v).is_err());
    }
}
