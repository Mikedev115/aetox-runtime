use std::time::Instant;

#[repr(C)]
struct Win32FileAttributeData {
    dw_file_attributes: u32,
    ft_creation_time: [u32; 2],
    ft_last_access_time: [u32; 2],
    ft_last_write_time: [u32; 2],
    n_file_size_high: u32,
    n_file_size_low: u32,
}

extern "system" {
    fn GetFileAttributesExW(name: *const u16, level: i32, info: *mut Win32FileAttributeData) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn main() {
    let root = std::path::Path::new("D:/Aetox/Aetox/desktop/frontend/src");
    let mut files = Vec::new();
    fn walk(d: &std::path::Path, out: &mut Vec<String>) {
        if let Ok(rd) = std::fs::read_dir(d) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() { walk(&p, out); } else { out.push(p.to_string_lossy().to_string()); }
            }
        }
    }
    walk(root, &mut files);
    let many: Vec<String> = files.iter().chain(&files).chain(&files).cloned().collect();
    println!("paths {}", many.len());

    let w: Vec<Vec<u16>> = many.iter().map(|s| wide(s)).collect();

    for round in 0..2 {
        let t = Instant::now();
        let mut n = 0u64;
        for p in &many { if let Ok(m) = std::fs::metadata(p) { n += m.len(); } }
        println!("round {} std::fs::metadata {} ms (n={})", round, t.elapsed().as_millis(), n);

        let t = Instant::now();
        let mut n2 = 0u64;
        for p in &w {
            let mut info = std::mem::MaybeUninit::<Win32FileAttributeData>::uninit();
            let ok = unsafe { GetFileAttributesExW(p.as_ptr(), 0, info.as_mut_ptr()) };
            if ok != 0 {
                let i = unsafe { info.assume_init() };
                n2 += ((i.n_file_size_high as u64) << 32) | i.n_file_size_low as u64;
            }
        }
        println!("round {} GetFileAttributesExW {} ms (n={})", round, t.elapsed().as_millis(), n2);
        assert_eq!(n, n2);
    }
}
