//! This process's stdout and stderr, written so that a write into a pipe ends.
//!
//! On Windows a shell may hand over a pipe opened for overlapped I/O, as Git Bash
//! does, and a write that has to wait then waits on the pipe itself. A program in Go
//! that gets the same pipe ties it to a completion port of its own, and from then on
//! nothing wakes that wait: `aetox-rt test 2>&1 | tail` never ended when one line was
//! longer than the pipe holds, for esbuild had the pipe as its stderr. An event of our
//! own is signalled whatever others did with the pipe. Elsewhere this is std's.

use std::io::{self, Write};

pub enum Out {
    Stdout,
    Stderr,
}

pub fn stdout() -> Out {
    Out::Stdout
}

pub fn stderr() -> Out {
    Out::Stderr
}

impl Out {
    fn with<R>(&self, f: impl FnOnce(&mut dyn Write) -> R) -> R {
        match self {
            Out::Stdout => f(&mut io::stdout().lock()),
            Out::Stderr => f(&mut io::stderr().lock()),
        }
    }
}

impl Write for Out {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.with(|std| {
            #[cfg(windows)]
            if let Some(h) = win::pipe(self) {
                std.flush()?;
                return win::write(h, buf);
            }
            std.write(buf)
        })
    }

    /// In one piece: no other thread's bytes come between.
    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        self.with(|std| {
            #[cfg(windows)]
            if let Some(h) = win::pipe(self) {
                std.flush()?;
                let mut rest = buf;
                while !rest.is_empty() {
                    match win::write(h, rest)? {
                        0 => return Err(io::ErrorKind::WriteZero.into()),
                        n => rest = &rest[n..],
                    }
                }
                return Ok(());
            }
            std.write_all(buf)
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        self.with(|std| std.flush())
    }
}

#[cfg(windows)]
mod win {
    use super::Out;
    use std::ffi::c_void;
    use std::io;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u64,
        event: usize,
    }

    extern "system" {
        fn CreateEventW(security: *const c_void, manual: i32, set: i32, name: *const u16) -> *mut c_void;
        fn GetFileType(h: *mut c_void) -> u32;
        fn WriteFile(h: *mut c_void, buf: *const u8, len: u32, written: *mut u32, o: *mut Overlapped) -> i32;
        fn GetOverlappedResult(h: *mut c_void, o: *mut Overlapped, n: *mut u32, wait: i32) -> i32;
    }
    const FILE_TYPE_PIPE: u32 = 3;
    const ERROR_IO_PENDING: i32 = 997;

    /// The stream's handle, where it is a pipe. A file wants std's write: this one
    /// would begin at the start of the file each time.
    pub fn pipe(o: &Out) -> Option<*mut c_void> {
        let h = match o {
            Out::Stdout => io::stdout().as_raw_handle(),
            Out::Stderr => io::stderr().as_raw_handle(),
        };
        (!h.is_null() && unsafe { GetFileType(h) } == FILE_TYPE_PIPE).then_some(h)
    }

    pub fn write(h: *mut c_void, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        let event = unsafe { OwnedHandle::from_raw_handle(event) };
        // The low bit: the end of this write is not told to anybody's completion port.
        let mut o = Overlapped { internal: 0, internal_high: 0, offset: 0, event: event.as_raw_handle() as usize | 1 };
        let len = buf.len().min(1 << 30) as u32;
        let mut n = 0u32;
        unsafe {
            if WriteFile(h, buf.as_ptr(), len, std::ptr::null_mut(), &mut o) == 0 {
                let e = io::Error::last_os_error();
                if e.raw_os_error() != Some(ERROR_IO_PENDING) {
                    return Err(e);
                }
            }
            // `o` and `buf` are the system's until this returns.
            if GetOverlappedResult(h, &mut o, &mut n, 1) == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(n as usize)
    }
}
