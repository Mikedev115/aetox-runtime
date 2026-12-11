use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::time::Instant;

#[repr(C)]
struct ByHandle {
    attributes: u32,
    creation: [u32; 2],
    access: [u32; 2],
    write: [u32; 2],
    volume: u32,
    size_high: u32,
    size_low: u32,
    links: u32,
    index_high: u32,
    index_low: u32,
}

extern "system" {
    fn GetFinalPathNameByHandleW(h: *mut std::ffi::c_void, buf: *mut u16, len: u32, flags: u32) -> u32;
    fn GetFileInformationByHandle(h: *mut std::ffi::c_void, out: *mut ByHandle) -> i32;
}

const OPEN_REPARSE: u32 = 0x0020_0000;

fn main() {
    let f = "D:\\Aetox\\Aetox\\desktop\\frontend\\src\\main.ts";
    let n = 2000;
    let t = Instant::now();
    for _ in 0..n { let _ = std::fs::File::open(f).unwrap(); }
    println!("open only            {:>6} us/call", t.elapsed().as_micros() / n);

    let t = Instant::now();
    let mut tot = 0u32;
    for _ in 0..n {
        let fh = std::fs::File::open(f).unwrap();
        let mut buf = [0u16; 512];
        tot += unsafe { GetFinalPathNameByHandleW(fh.as_raw_handle(), buf.as_mut_ptr(), 512, 0) };
    }
    println!("open + final path    {:>6} us/call ({})", t.elapsed().as_micros() / n, tot);

    let t = Instant::now();
    for _ in 0..n {
        let fh = std::fs::File::open(f).unwrap();
        let mut info = std::mem::MaybeUninit::<ByHandle>::uninit();
        unsafe { GetFileInformationByHandle(fh.as_raw_handle(), info.as_mut_ptr()) };
    }
    println!("open + info handle   {:>6} us/call", t.elapsed().as_micros() / n);

    let t = Instant::now();
    let mut nlink = 0u32;
    for _ in 0..n {
        let fh = std::fs::OpenOptions::new().read(true).custom_flags(OPEN_REPARSE).open(f).unwrap();
        let mut info = std::mem::MaybeUninit::<ByHandle>::uninit();
        unsafe { GetFileInformationByHandle(fh.as_raw_handle(), info.as_mut_ptr()) };
        let i = unsafe { info.assume_init() };
        if i.attributes & 0x400 != 0 { nlink += 1; }
    }
    println!("reparse-open + info  {:>6} us/call (links {})", t.elapsed().as_micros() / n, nlink);

    let t = Instant::now();
    let mut bytes = 0usize;
    for _ in 0..n {
        let mut fh = std::fs::File::open(f).unwrap();
        let mut v = Vec::new();
        use std::io::Read;
        fh.read_to_end(&mut v).unwrap();
        bytes += v.len();
    }
    println!("open + read_to_end   {:>6} us/call ({} bytes)", t.elapsed().as_micros() / n, bytes / n as usize);
}
