//! `aetox-rt py`: the Python lane (ADR 0006).
//!
//!     aetox-rt py [flags] FILE.py [ARGS]     one program, its output as it comes
//!     aetox-rt py [flags] -c CODE [ARGS]
//!     aetox-rt py [flags] --session          jobs on stdin, answers on stdout, one JSON line each
//!
//! Every job gets a fresh CPython process in an AppContainer. A session starts
//! the next one, with its imports done, before the job for it has come.

#[cfg(windows)]
mod home;
#[cfg(windows)]
pub mod lane;

pub fn cmd_py(args: &[String]) -> i32 {
    #[cfg(windows)]
    return lane::cmd(args);
    #[cfg(not(windows))]
    {
        let _ = args;
        super::failf("unimplemented: py: the Python lane exists on Windows only; it refuses to run code without a boundary");
        2
    }
}
