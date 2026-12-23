//! What the reading thread tells a call that is already running. A call blocks
//! the thread that serves it, so `notifications/cancelled` has to arrive beside
//! it rather than behind it in the queue.

use crate::cli::rtd::HostEv;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Default)]
struct Inner {
    /// `tools/call` ids read and not started, as their raw JSON.
    queued: HashSet<String>,
    /// The ones among them the client has since cancelled.
    dropped: HashSet<String>,
    running: Option<String>,
    /// The channel the running call waits on, when it waits on a host.
    wake: Option<Sender<HostEv>>,
}

#[derive(Default)]
pub struct Control {
    inner: Mutex<Inner>,
    cancelled: Arc<AtomicBool>,
}

impl Control {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The reader saw a call.
    pub fn queue(&self, id: &str) {
        self.lock().queued.insert(id.to_string());
    }

    /// The reader saw a cancellation. An id that names no call here — it already
    /// answered, or it never came — is ignored, as the protocol asks.
    pub fn cancel(&self, id: &str) {
        let mut g = self.lock();
        if g.running.as_deref() == Some(id) {
            self.cancelled.store(true, Ordering::SeqCst);
            if let Some(tx) = &g.wake {
                let _ = tx.send(HostEv::Cancel);
            }
        } else if g.queued.contains(id) {
            g.dropped.insert(id.to_string());
        }
    }

    /// The call starts; false when it was cancelled while it waited.
    pub fn begin(&self, id: &str) -> bool {
        let mut g = self.lock();
        g.queued.remove(id);
        if g.dropped.remove(id) {
            return false;
        }
        self.cancelled.store(false, Ordering::SeqCst);
        g.running = Some(id.to_string());
        true
    }

    /// The call is over; true when nobody is waiting for its answer any more.
    pub fn end(&self) -> bool {
        let mut g = self.lock();
        g.running = None;
        g.wake = None;
        self.cancelled.swap(false, Ordering::SeqCst)
    }

    pub fn wake_with(&self, tx: Sender<HostEv>) {
        self.lock().wake = Some(tx);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub fn flag(&self) -> Arc<AtomicBool> {
        self.cancelled.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cancel_reaches_the_running_call_or_the_queued_one_and_nothing_else() {
        let c = Control::default();
        c.queue("1");
        c.queue("2");
        assert!(c.begin("1"));
        c.cancel("2");
        c.cancel("9");
        assert!(!c.is_cancelled());
        assert!(!c.end());
        assert!(!c.begin("2"));
        c.queue("3");
        assert!(c.begin("3"));
        c.cancel("3");
        assert!(c.is_cancelled());
        assert!(c.end());
        // The next call does not inherit it.
        c.queue("4");
        assert!(c.begin("4"));
        assert!(!c.is_cancelled());
    }
}
