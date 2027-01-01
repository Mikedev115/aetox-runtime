//! `aetox-rt py`: the Python lane (ADR 0006).
//!
//!     aetox-rt py [flags] FILE.py [ARGS]     one program, its output as it comes
//!     aetox-rt py [flags] -c CODE [ARGS]
//!     aetox-rt py [flags] --session          jobs on stdin, answers on stdout, one JSON line each
//!
//! Every job gets a fresh CPython process in a sandbox of its own: an
//! AppContainer on Windows, bubblewrap on Linux. A session starts the next one,
//! with its imports done, before the job for it has come.

#[cfg(python_lane)]
mod home;
#[cfg(python_lane)]
pub mod lane;
#[cfg(all(python_lane, target_os = "linux"))]
#[path = "linux.rs"]
mod os;
#[cfg(windows)]
#[path = "windows.rs"]
mod os;

#[cfg(python_lane)]
pub use os::{too_wide, PYTHON};
#[cfg(all(python_lane, target_os = "linux"))]
pub use os::{contain, Contained, Limits};

pub fn cmd_py(args: &[String]) -> i32 {
    #[cfg(python_lane)]
    return lane::cmd(args);
    #[cfg(not(python_lane))]
    {
        let _ = args;
        super::failf("unimplemented: py: the Python lane exists on Windows and Linux only; it refuses to run code without a boundary");
        2
    }
}
