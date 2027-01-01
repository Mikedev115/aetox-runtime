//! Where there is no sandbox there is no run.

use super::Spec;
use std::fs::File;
use std::path::Path;

pub struct Running {
    pub stdout: Option<File>,
    pub stderr: Option<File>,
}

impl Running {
    pub fn wait(&mut self, _ms: u32) -> Option<i32> {
        Some(2)
    }
    pub fn kill(&self) {}
    pub fn memory(&self) -> u64 {
        0
    }
}

pub fn too_wide(_: &Path) -> bool {
    false
}

pub fn program(exe: &Path) -> Result<std::path::PathBuf, String> {
    Ok(exe.to_path_buf())
}

pub fn forget(_: &Path) -> Result<(), String> {
    Ok(())
}

pub fn start(_: &Spec) -> Result<Running, String> {
    Err(format!("there is none for {} here", std::env::consts::OS))
}
