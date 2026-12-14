//! What the tools share: Go-style `-flag value` / `-flag=value` parsing, and
//! the resident set of a process tree.

use std::collections::HashMap;

/// Flags as `-name value`, `-name=value`, `--name value` or a bare `-name` for
/// a boolean; everything else is positional.
pub struct Flags {
    vals: HashMap<String, String>,
    bools: Vec<&'static str>,
    pub rest: Vec<String>,
}

impl Flags {
    /// `bools` names the flags that take no value.
    pub fn parse(args: impl IntoIterator<Item = String>, bools: &[&'static str], known: &[&'static str]) -> Result<Flags, String> {
        let mut f = Flags { vals: HashMap::new(), bools: bools.to_vec(), rest: Vec::new() };
        let mut it = args.into_iter();
        while let Some(a) = it.next() {
            if a == "--" {
                f.rest.extend(it.by_ref());
                break;
            }
            let Some(body) = a.strip_prefix("--").or_else(|| a.strip_prefix('-')).filter(|b| !b.is_empty()) else {
                f.rest.push(a);
                continue;
            };
            let (name, val) = match body.split_once('=') {
                Some((n, v)) => (n.to_string(), Some(v.to_string())),
                None => (body.to_string(), None),
            };
            if !known.contains(&name.as_str()) && !bools.contains(&name.as_str()) {
                return Err(format!("flag provided but not defined: -{name}"));
            }
            let val = match val {
                Some(v) => v,
                None if f.bools.contains(&name.as_str()) => "true".into(),
                None => it.next().ok_or_else(|| format!("flag needs an argument: -{name}"))?,
            };
            f.vals.insert(name, val);
        }
        Ok(f)
    }

    pub fn str(&self, name: &str, def: &str) -> String {
        self.vals.get(name).cloned().unwrap_or_else(|| def.to_string())
    }

    pub fn int(&self, name: &str, def: i64) -> Result<i64, String> {
        match self.vals.get(name) {
            None => Ok(def),
            Some(v) => v.parse().map_err(|_| format!("invalid value {v:?} for flag -{name}")),
        }
    }

    pub fn bool(&self, name: &str) -> bool {
        matches!(self.vals.get(name).map(String::as_str), Some("true" | "1" | "t" | "T" | "TRUE" | "True"))
    }
}

/// Bytes resident in `root` and every process under it.
pub fn tree_rss(root: u32) -> i64 {
    #[cfg(target_os = "linux")]
    {
        linux::tree_rss(root)
    }
    #[cfg(windows)]
    {
        win::tree_rss(root)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = root;
        0
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::{HashSet, VecDeque};

    fn proc_rss(pid: u32) -> i64 {
        let Ok(s) = std::fs::read_to_string(format!("/proc/{pid}/status")) else { return 0 };
        for line in s.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:") {
                return rest.split_whitespace().next().and_then(|v| v.parse::<i64>().ok()).unwrap_or(0) * 1024;
            }
        }
        0
    }

    fn children(pid: u32) -> Vec<u32> {
        std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children"))
            .map(|s| s.split_whitespace().filter_map(|f| f.parse().ok()).collect())
            .unwrap_or_default()
    }

    pub fn tree_rss(root: u32) -> i64 {
        let mut total = 0;
        let mut seen = HashSet::new();
        let mut queue = VecDeque::from([root]);
        while let Some(p) = queue.pop_front() {
            if !seen.insert(p) {
                continue;
            }
            total += proc_rss(p);
            queue.extend(children(p));
        }
        total
    }
}

#[cfg(windows)]
mod win {
    use std::collections::{HashMap, HashSet, VecDeque};

    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }

    #[repr(C)]
    struct ProcessEntry32W {
        size: u32,
        usage: u32,
        process_id: u32,
        default_heap_id: usize,
        module_id: u32,
        threads: u32,
        parent_process_id: u32,
        pri_class_base: i32,
        flags: u32,
        exe_file: [u16; 260],
    }

    const TH32CS_SNAPPROCESS: u32 = 0x2;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const INVALID_HANDLE_VALUE: isize = -1;

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn CloseHandle(h: isize) -> i32;
        fn K32GetProcessMemoryInfo(h: isize, c: *mut Counters, cb: u32) -> i32;
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
        fn Process32FirstW(snap: isize, pe: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snap: isize, pe: *mut ProcessEntry32W) -> i32;
    }

    fn proc_rss(pid: u32) -> i64 {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h == 0 {
                return 0;
            }
            let mut c = Counters { cb: std::mem::size_of::<Counters>() as u32, ..Default::default() };
            let ok = K32GetProcessMemoryInfo(h, &mut c, c.cb);
            CloseHandle(h);
            if ok == 0 {
                0
            } else {
                c.working_set_size as i64
            }
        }
    }

    /// One Toolhelp snapshot a sample builds the parent map — it walks process
    /// entries and opens no handles — and a handle is opened only for the
    /// processes in the tree. Opening one for every process on every tick made
    /// the sampler itself the load.
    pub fn tree_rss(root: u32) -> i64 {
        let mut children: HashMap<u32, Vec<u32>> = HashMap::with_capacity(256);
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE || snap == 0 {
                return 0;
            }
            let mut pe: ProcessEntry32W = std::mem::zeroed();
            pe.size = std::mem::size_of::<ProcessEntry32W>() as u32;
            if Process32FirstW(snap, &mut pe) == 0 {
                CloseHandle(snap);
                return 0;
            }
            loop {
                children.entry(pe.parent_process_id).or_default().push(pe.process_id);
                if Process32NextW(snap, &mut pe) == 0 {
                    break;
                }
            }
            CloseHandle(snap);
        }
        let mut total = 0;
        let mut seen = HashSet::new();
        let mut queue = VecDeque::from([root]);
        while let Some(p) = queue.pop_front() {
            if !seen.insert(p) {
                continue;
            }
            total += proc_rss(p);
            if let Some(c) = children.get(&p) {
                queue.extend(c.iter().copied());
            }
        }
        total
    }
}
