//! The wall limit of every job in this process, kept by one thread.
//!
//! A thread per job was a spawn and a join on every call, which a session feels:
//! a small call is half a millisecond. One thread sleeps until the earliest
//! deadline instead, and arming a job wakes it only when that job's deadline is
//! earlier than the one it is sleeping for.

use crate::host::Cancel;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

struct Armed {
    token: u64,
    at: Instant,
    cancel: Arc<Cancel>,
    handle: v8::IsolateHandle,
}

#[derive(Default)]
struct State {
    armed: Vec<Armed>,
    next: u64,
    /// When the thread will look again by itself; `None` is "when told to".
    wakes: Option<Instant>,
}

struct Watch {
    state: Mutex<State>,
    bell: Condvar,
}

fn watch() -> &'static Watch {
    static W: OnceLock<&'static Watch> = OnceLock::new();
    W.get_or_init(|| {
        let w: &'static Watch = Box::leak(Box::new(Watch { state: Mutex::default(), bell: Condvar::new() }));
        std::thread::spawn(move || w.keep());
        w
    })
}

impl Watch {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn keep(&self) {
        let mut g = self.lock();
        loop {
            let now = Instant::now();
            // Fired under the lock `Guard::drop` takes: a job that has ended is
            // out of the list, so a limit never lands on the job after it in a
            // realm they share.
            g.armed.retain(|a| {
                if a.at > now {
                    return true;
                }
                a.cancel.timed_out.store(true, Ordering::SeqCst);
                // The stack has to be taken before the termination lands, and an
                // interrupt callback is the only code that runs on the isolate's
                // own thread while that thread is busy.
                let _ = a.handle.request_interrupt(crate::host::stack_then_stop, std::ptr::null_mut());
                false
            });
            g.wakes = g.armed.iter().map(|a| a.at).min();
            g = match g.wakes {
                None => self.bell.wait(g).unwrap_or_else(|e| e.into_inner()),
                Some(at) => {
                    let left = at.saturating_duration_since(now);
                    self.bell.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0
                }
            };
        }
    }
}

/// One job's limit. Dropping it takes the limit away.
pub struct Guard(Option<u64>);

pub fn arm(limit_ms: u64, cancel: &Arc<Cancel>, handle: &v8::IsolateHandle) -> Guard {
    if limit_ms == 0 {
        return Guard(None);
    }
    let w = watch();
    let mut g = w.lock();
    g.next += 1;
    let token = g.next;
    let at = Instant::now() + Duration::from_millis(limit_ms);
    g.armed.push(Armed { token, at, cancel: cancel.clone(), handle: handle.clone() });
    if g.wakes.is_none_or(|w| at < w) {
        g.wakes = Some(at);
        w.bell.notify_one();
    }
    Guard(Some(token))
}

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(t) = self.0 {
            watch().lock().armed.retain(|a| a.token != t);
        }
    }
}
