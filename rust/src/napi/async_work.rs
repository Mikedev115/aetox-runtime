//! Async work (napi4) and threadsafe functions, and the rest of `node_api.h`:
//! the event loop a uv-era addon asks for, the instance data, the cleanup
//! hooks and the module file name.
//!
//! The shape is the one this runtime already uses for sockets
//! (`host.rs`: `NetState` + `SockCmd`, drained by `module::pump`). A worker
//! thread does the blocking part and never touches V8 — `napi_async_execute_callback`
//! is documented as not being allowed to — and the completion it posts is run
//! on the job thread, inside the job's handle scope, by the same loop that
//! fires timers. Two consequences worth naming:
//!
//! - A job whose script is done but whose work is not keeps the loop alive,
//!   the way an open handle does in Node. That is why `live()` exists.
//! - A job that ends with work still pending cancels it: `closing` is set
//!   before the isolate goes, the worker drops its completion instead of
//!   calling into freed V8, and `job_end` reports the count so the run says
//!   `native: async work still pending` rather than crashing.

use super::*;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::sync::mpsc;

pub type napi_async_execute_callback = unsafe extern "C" fn(napi_env, *mut c_void);
pub type napi_async_complete_callback =
    unsafe extern "C" fn(napi_env, napi_status, *mut c_void);
pub type napi_threadsafe_function_call_js =
    unsafe extern "C" fn(napi_env, napi_value, *mut c_void, *mut c_void);

#[derive(Debug)]
pub enum Event {
    /// A queued work finished executing (or was cancelled): run its complete.
    Complete(usize, napi_status),
    /// `napi_call_threadsafe_function`: run the call_js on the job thread.
    Tsfn(usize, *mut c_void),
    /// A TSFN's thread count reached zero: run its finalizer.
    TsfnFinalize(usize),
    /// `node_api_post_finalizer`: a finalizer deferred to the next tick.
    Finalize(napi_env, usize, usize, usize),
}

// An event is a pointer to a work item or a TSFN: the pointers are only ever
// dereferenced on the job thread, which is the one that queued them there.
unsafe impl Send for Event {}

/// The queue a job's async completions land on, and the counter that keeps the
/// loop alive while any of them is outstanding.
pub struct State {
    queue: Mutex<VecDeque<Event>>,
    cv: Condvar,
    live: AtomicU64,
    closing: AtomicBool,
}

impl State {
    pub fn new() -> Arc<State> {
        Arc::new(State {
            queue: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            live: AtomicU64::new(0),
            closing: AtomicBool::new(false),
        })
    }
    fn push(&self, ev: Event) {
        if let Ok(mut q) = self.queue.lock() {
            q.push_back(ev);
        }
        self.cv.notify_all();
    }
    fn pop(&self) -> Option<Event> {
        self.queue.lock().ok().and_then(|mut q| q.pop_front())
    }
    fn queued(&self) -> bool {
        self.queue.lock().map(|q| !q.is_empty()).unwrap_or(false)
    }
    pub fn live(&self) -> u64 {
        self.live.load(Ordering::SeqCst)
    }
    fn started(&self) {
        self.live.fetch_add(1, Ordering::SeqCst);
    }
    fn finished(&self) {
        self.live.fetch_sub(1, Ordering::SeqCst);
        self.cv.notify_all();
    }
    fn closing(&self) -> bool {
        self.closing.load(Ordering::SeqCst)
    }
    /// The waker, exactly like `NetState::wait`: the loop sleeps here and a
    /// worker's `push` returns early.
    pub fn wait(&self, ms: u64) {
        let Ok(q) = self.queue.lock() else {
            return;
        };
        // A completion already queued is not a reason to sleep; the same
        // window as `NetState::wait`.
        if !q.is_empty() {
            return;
        }
        let _ = self
            .cv
            .wait_timeout(q, std::time::Duration::from_millis(ms.max(1)));
    }
}

/// The state of the job running now. One job at a time per process (`main.rs`
/// serialises them), and the job installs this before any addon can queue work.
static CURRENT: Mutex<Option<Arc<State>>> = Mutex::new(None);

pub fn install(state: Arc<State>) {
    if let Ok(mut c) = CURRENT.lock() {
        *c = Some(state);
    }
}

pub fn state() -> Option<Arc<State>> {
    CURRENT.lock().ok().and_then(|c| c.clone())
}

fn push(ev: Event) -> bool {
    match state() {
        Some(s) if !s.closing() => {
            s.push(ev);
            true
        }
        _ => false,
    }
}

pub fn live() -> u64 {
    state().map(|s| s.live()).unwrap_or(0)
}

pub fn wait(ms: u64) {
    if let Some(s) = state() {
        s.wait(ms);
    }
}

// ---- the thread pool -----------------------------------------------------

type Job = Box<dyn FnOnce() + Send + 'static>;

/// Four workers, created on first use and never torn down: a `.node` addon's
/// execute callback is allowed to block on IO, and a thread per queue would
/// grow without bound in a test run that loads the same addon per file.
static POOL: OnceLock<mpsc::Sender<Job>> = OnceLock::new();

fn pool() -> &'static mpsc::Sender<Job> {
    POOL.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        for _ in 0..4 {
            let rx = rx.clone();
            std::thread::spawn(move || loop {
                let job = {
                    let g = match rx.lock() {
                        Ok(g) => g,
                        Err(_) => return,
                    };
                    g.recv()
                };
                match job {
                    Ok(j) => j(),
                    Err(_) => return,
                }
            });
        }
        tx
    })
}

// ---- async work ----------------------------------------------------------

pub struct AsyncWork {
    env: napi_env,
    execute: Option<napi_async_execute_callback>,
    complete: Option<napi_async_complete_callback>,
    data: *mut c_void,
    started: AtomicBool,
    cancelled: AtomicBool,
}

#[no_mangle]
pub unsafe extern "C" fn napi_create_async_work(
    _env: napi_env,
    _resource: napi_value,
    _resource_name: napi_value,
    execute: Option<napi_async_execute_callback>,
    complete: Option<napi_async_complete_callback>,
    data: *mut c_void,
    result: *mut *mut AsyncWork,
) -> napi_status {
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let work = Box::new(AsyncWork {
        env: current_env(),
        execute,
        complete,
        data,
        started: AtomicBool::new(false),
        cancelled: AtomicBool::new(false),
    });
    unsafe { *result = Box::into_raw(work) };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_queue_async_work(
    _env: napi_env,
    work: *mut AsyncWork,
) -> napi_status {
    if work.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(st) = state() else {
        return NAPI_CANNOT_RUN_JS;
    };
    if st.closing() {
        return NAPI_CLOSING;
    }
    let w = unsafe { &*work };
    if w.started.swap(true, Ordering::SeqCst) {
        return NAPI_GENERIC_FAILURE;
    }
    st.started();
    let id = work as usize;
    let env = w.env as usize;
    let data = w.data as usize;
    let execute = w.execute;
    let cancelled = work as usize;
    let _ = pool().send(Box::new(move || {
        // The execute callback is the one part of N-API that runs with no
        // isolate: it may block, and it must not touch V8.
        let skip = state().map(|s| s.closing()).unwrap_or(true)
            || unsafe { &*(cancelled as *const AsyncWork) }
                .cancelled
                .load(Ordering::SeqCst);
        if !skip {
            if let Some(f) = execute {
                unsafe { f(env as napi_env, data as *mut c_void) };
            }
        }
        let status = if skip { NAPI_CANCELLED } else { NAPI_OK };
        push(Event::Complete(id, status));
    }));
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_cancel_async_work(
    _env: napi_env,
    work: *mut AsyncWork,
) -> napi_status {
    if work.is_null() {
        return NAPI_INVALID_ARG;
    }
    let w = unsafe { &*work };
    if w.started.load(Ordering::SeqCst) {
        // Node: once the work is running it cannot be cancelled.
        return NAPI_GENERIC_FAILURE;
    }
    w.cancelled.store(true, Ordering::SeqCst);
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_delete_async_work(
    _env: napi_env,
    work: *mut AsyncWork,
) -> napi_status {
    if work.is_null() {
        return NAPI_INVALID_ARG;
    }
    drop(unsafe { Box::from_raw(work) });
    NAPI_OK
}

// ---- threadsafe functions ------------------------------------------------

pub struct Tsfn {
    call_js: Option<napi_threadsafe_function_call_js>,
    /// The JS callback, absent when the TSFN was created without one (the
    /// call_js callback is then the only thing invoked).
    func: Option<v8::Global<v8::Function>>,
    context: *mut c_void,
    thread_count: AtomicUsize,
    /// `napi_unref_threadsafe_function` does not keep the loop alive.
    refd: AtomicBool,
    /// `napi_threadsafe_function_release_mode::napi_tsfn_abort`: queued calls
    /// are dropped rather than delivered.
    aborted: AtomicBool,
    finalize: Option<napi_finalize>,
    finalize_data: *mut c_void,
    finalize_hint: *mut c_void,
    closing: AtomicBool,
}

#[no_mangle]
pub unsafe extern "C" fn napi_create_threadsafe_function(
    _env: napi_env,
    func: napi_value,
    _async_resource: napi_value,
    _async_resource_name: napi_value,
    _max_queue_size: usize,
    initial_thread_count: usize,
    thread_finalize_data: *mut c_void,
    thread_finalize_cb: Option<napi_finalize>,
    context: *mut c_void,
    call_js_cb: Option<napi_threadsafe_function_call_js>,
    result: *mut *mut Tsfn,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let f = if func.is_null() {
        None
    } else {
        match v8::Local::<v8::Function>::try_from(unsafe { as_value(func) }) {
            Ok(f) => Some(v8::Global::new(scope, f)),
            Err(_) => return NAPI_FUNCTION_EXPECTED,
        }
    };
    let t = Box::new(Tsfn {
        call_js: call_js_cb,
        func: f,
        context,
        thread_count: AtomicUsize::new(initial_thread_count.max(1)),
        refd: AtomicBool::new(true),
        aborted: AtomicBool::new(false),
        finalize: thread_finalize_cb,
        finalize_data: thread_finalize_data,
        finalize_hint: std::ptr::null_mut(),
        closing: AtomicBool::new(false),
    });
    if let Some(st) = state() {
        st.started();
    }
    unsafe { *result = Box::into_raw(t) };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_call_threadsafe_function(
    func: *mut Tsfn,
    data: *mut c_void,
    _is_blocking: i32,
) -> napi_status {
    if func.is_null() {
        return NAPI_INVALID_ARG;
    }
    let t = unsafe { &*func };
    if t.closing.load(Ordering::SeqCst) {
        return NAPI_CLOSING;
    }
    // Blocking callers would wait for the loop to dequeue; this host answers
    // the same event from the job thread and returns at once, which the
    // non-blocking mode is defined to do and is what every addon that passes
    // `napi_tsfn_blocking` from a worker gets away with anyway.
    if push(Event::Tsfn(func as usize, data)) {
        NAPI_OK
    } else {
        NAPI_CLOSING
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_acquire_threadsafe_function(func: *mut Tsfn) -> napi_status {
    if func.is_null() {
        return NAPI_INVALID_ARG;
    }
    let t = unsafe { &*func };
    if t.closing.load(Ordering::SeqCst) {
        return NAPI_CLOSING;
    }
    t.thread_count.fetch_add(1, Ordering::SeqCst);
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_release_threadsafe_function(
    func: *mut Tsfn,
    mode: i32,
) -> napi_status {
    if func.is_null() {
        return NAPI_INVALID_ARG;
    }
    let t = unsafe { &*func };
    if mode == 1 {
        // napi_tsfn_abort: no further calls are delivered, queued or not.
        t.aborted.store(true, Ordering::SeqCst);
        t.closing.store(true, Ordering::SeqCst);
    }
    let before = t.thread_count.fetch_sub(1, Ordering::SeqCst);
    if before <= 1 {
        t.closing.store(true, Ordering::SeqCst);
        if let Some(st) = state() {
            st.finished();
        }
        push(Event::TsfnFinalize(func as usize));
    }
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_threadsafe_function_context(
    func: *mut Tsfn,
    result: *mut *mut c_void,
) -> napi_status {
    if func.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = (*func).context };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_ref_threadsafe_function(
    _env: napi_env,
    func: *mut Tsfn,
) -> napi_status {
    if func.is_null() {
        return NAPI_INVALID_ARG;
    }
    let t = unsafe { &*func };
    if !t.refd.swap(true, Ordering::SeqCst) {
        if let Some(st) = state() {
            st.started();
        }
    }
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_unref_threadsafe_function(
    _env: napi_env,
    func: *mut Tsfn,
) -> napi_status {
    if func.is_null() {
        return NAPI_INVALID_ARG;
    }
    let t = unsafe { &*func };
    if t.refd.swap(false, Ordering::SeqCst) {
        if let Some(st) = state() {
            st.finished();
        }
    }
    NAPI_OK
}

// ---- draining, on the job thread ----------------------------------------

/// Run everything an addon queued, in the job's scope, and answer whether the
/// addon left an exception behind so the loop can report it as the job's error.
pub fn drain(scope: &mut v8::PinScope) -> Option<crate::host::Caught> {
    let st = state()?;
    let mut caught: Option<crate::host::Caught> = None;
    while st.queued() {
        let Some(ev) = st.pop() else { break };
        match ev {
            Event::Complete(work, status) => {
                st.finished();
                // Read what the completion needs before calling it: Node lets
                // the callback delete its own work, which frees this box.
                let (env, complete, data) = unsafe {
                    let w = &*(work as *const AsyncWork);
                    (w.env, w.complete, w.data)
                };
                if let Some(f) = complete {
                    install_scope(scope);
                    set_pending(false);
                    unsafe { f(env, status, data) };
                    clear_scope();
                    if is_pending() {
                        caught = Some(crate::host::Caught::plain(
                            "native addon left an exception pending in its async completion".into(),
                        ));
                    }
                }
            }
            Event::Tsfn(t, data) => {
                let t = unsafe { &*(t as *const Tsfn) };
                // A call queued before the last release is still delivered:
                // `napi_release_threadsafe_function` stops new calls, it does
                // not cancel the ones already in the queue. Only an abort does.
                if t.aborted.load(Ordering::SeqCst) {
                    continue;
                }
                let cb = t.func.as_ref().map(|g| v8::Local::new(scope, g));
                let js_cb = match cb {
                    Some(f) => unsafe { as_raw(f.into()) },
                    None => unsafe { as_raw(v8::undefined(scope).into()) },
                };
                if let Some(f) = t.call_js {
                    install_scope(scope);
                    set_pending(false);
                    unsafe {
                        f(current_env(), js_cb, t.context, data);
                    }
                    clear_scope();
                    if is_pending() {
                        caught = Some(crate::host::Caught::plain(
                            "native addon left an exception pending in a threadsafe call".into(),
                        ));
                    }
                }
            }
            Event::TsfnFinalize(t) => {
                let boxed = unsafe { Box::from_raw(t as *mut Tsfn) };
                if let Some(f) = boxed.finalize {
                    unsafe { f(current_env(), boxed.finalize_data, boxed.finalize_hint) };
                }
                // Dropping the box drops the JS callback's global, which is
                // safe here: this runs on the job thread, with the isolate up.
                drop(boxed);
            }
            Event::Finalize(env, f, data, hint) => {
                let f: napi_finalize = unsafe { std::mem::transmute(f) };
                unsafe { f(env, data as *mut c_void, hint as *mut c_void) };
            }
        }
    }
    caught
}

/// Job end. Marks the state closing so no worker calls into an isolate that is
/// about to go, and answers how much work was still outstanding — the caller
/// reports it by name instead of letting a thread write into freed V8.
pub fn cancel_all() -> usize {
    let Some(st) = state() else {
        return 0;
    };
    st.closing.store(true, Ordering::SeqCst);
    st.cv.notify_all();
    let left = st.live() as usize;
    if let Ok(mut c) = CURRENT.lock() {
        *c = None;
    }
    left
}

// ---- node_api extras -----------------------------------------------------

/// There is no libuv here: this runtime's event loop is `module::pump`, driven
/// by the job thread. An addon that asks for the loop and passes it to
/// `uv_*` is asking the wrong question, but Deno answers the `napi_env` itself
/// in `ext/napi/node_api.rs` and addons that only round-trip the pointer
/// (never dereference it) keep working. Same call, same reason.
#[no_mangle]
pub unsafe extern "C" fn napi_get_uv_event_loop(
    _env: napi_env,
    result: *mut *mut c_void,
) -> napi_status {
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = current_env() };
    NAPI_OK
}

#[repr(C)]
pub struct NodeVersion {
    major: u32,
    minor: u32,
    patch: u32,
    release: *const c_char,
}

// The version this host answers for. It is not a claim to be Node: it is the
// version whose N-API surface `rust/napi/symbols.json` and `NAPI_VERSION`
// track (Node 22.23.2, N-API 10), which is what an addon's feature gate reads.
static NODE_VERSION: NodeVersion = NodeVersion {
    major: 22,
    minor: 23,
    patch: 2,
    release: c"node".as_ptr(),
};

// The release string is a pointer to a `'static` literal: it never moves and
// nothing writes through it.
unsafe impl Sync for NodeVersion {}

#[no_mangle]
pub unsafe extern "C" fn napi_get_node_version(
    _env: napi_env,
    result: *mut *const NodeVersion,
) -> napi_status {
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = &NODE_VERSION };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn node_api_get_module_file_name(
    _env: napi_env,
    result: *mut *const c_char,
) -> napi_status {
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(env) = (unsafe { env() }) else {
        return NAPI_GENERIC_FAILURE;
    };
    unsafe { *result = env.file_name.as_ptr() };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_set_instance_data(
    _env: napi_env,
    data: *mut c_void,
    finalize_cb: Option<napi_finalize>,
    finalize_hint: *mut c_void,
) -> napi_status {
    let Some(env) = (unsafe { env() }) else {
        return NAPI_GENERIC_FAILURE;
    };
    env.instance_data.set(data);
    if let Some(f) = finalize_cb {
        values::register_external(f, data, finalize_hint);
    }
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_instance_data(
    _env: napi_env,
    data: *mut *mut c_void,
) -> napi_status {
    if data.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(env) = (unsafe { env() }) else {
        return NAPI_GENERIC_FAILURE;
    };
    unsafe { *data = env.instance_data.get() };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_add_env_cleanup_hook(
    _env: napi_env,
    hook: *const c_void,
    arg: *mut c_void,
) -> napi_status {
    let Some(env) = (unsafe { env() }) else {
        return NAPI_GENERIC_FAILURE;
    };
    if hook.is_null() {
        return NAPI_INVALID_ARG;
    }
    env.cleanups
        .borrow_mut()
        .push((hook as usize, arg as usize));
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_remove_env_cleanup_hook(
    _env: napi_env,
    hook: *const c_void,
    arg: *mut c_void,
) -> napi_status {
    let Some(env) = (unsafe { env() }) else {
        return NAPI_GENERIC_FAILURE;
    };
    let mut list = env.cleanups.borrow_mut();
    let before = list.len();
    list.retain(|&(h, a)| !(h == hook as usize && a == arg as usize));
    if list.len() == before {
        return NAPI_INVALID_ARG;
    }
    NAPI_OK
}

/// `napi_async_cleanup_hook`: the async form of the same hook. This host runs
/// it at job end with the sync ones — there is nothing to wait for, so there is
/// nothing to be asynchronous about.
#[no_mangle]
pub unsafe extern "C" fn napi_add_async_cleanup_hook(
    env: napi_env,
    hook: *const c_void,
    arg: *mut c_void,
    remove_handle: *mut *mut c_void,
) -> napi_status {
    if remove_handle.is_null() {
        return napi_add_env_cleanup_hook(env, hook, arg);
    }
    let status = unsafe { napi_add_env_cleanup_hook(env, hook, arg) };
    if status == NAPI_OK {
        // The remove handle is the (hook, arg) pair itself, so removing it
        // finds the same entry.
        let pair = Box::new((hook as usize, arg as usize));
        unsafe { *remove_handle = Box::into_raw(pair) as *mut c_void };
    }
    status
}

#[no_mangle]
pub unsafe extern "C" fn napi_remove_async_cleanup_hook(
    remove_handle: *mut c_void,
) -> napi_status {
    if remove_handle.is_null() {
        return NAPI_INVALID_ARG;
    }
    let pair = unsafe { Box::from_raw(remove_handle as *mut (usize, usize)) };
    let Some(env) = (unsafe { env() }) else {
        return NAPI_GENERIC_FAILURE;
    };
    let mut list = env.cleanups.borrow_mut();
    list.retain(|&(h, a)| !(h == pair.0 && a == pair.1));
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_async_init(
    _env: napi_env,
    _resource: napi_value,
    _resource_name: napi_value,
    result: *mut *mut c_void,
) -> napi_status {
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    // An async context in Node carries the async_hooks identity of a callback.
    // This runtime has no async_hooks, so the context is its own token.
    let token = Box::into_raw(Box::new(0u8)) as *mut c_void;
    unsafe { *result = token };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_async_destroy(
    _env: napi_env,
    ctx: *mut c_void,
) -> napi_status {
    if ctx.is_null() {
        return NAPI_INVALID_ARG;
    }
    drop(unsafe { Box::from_raw(ctx as *mut u8) });
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_make_callback(
    _env: napi_env,
    _ctx: *mut c_void,
    recv: napi_value,
    func: napi_value,
    argc: usize,
    argv: *const napi_value,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if func.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Ok(f) = v8::Local::<v8::Function>::try_from(unsafe { as_value(func) }) else {
        return NAPI_FUNCTION_EXPECTED;
    };
    let recv = if recv.is_null() {
        v8::undefined(scope).into()
    } else {
        unsafe { as_value(recv) }
    };
    let args: Vec<v8::Local<v8::Value>> = if argc == 0 || argv.is_null() {
        Vec::new()
    } else {
        let raw = unsafe { std::slice::from_raw_parts(argv, argc) };
        raw.iter().map(|v| unsafe { as_value(*v) }).collect()
    };
    let prev = SCOPE.with(|c| c.get());
    let out = {
        v8::tc_scope!(let tc, scope);
        install_scope(tc);
        let out = f.call(tc, recv, &args);
        if out.is_none() {
            if let Some(e) = tc.exception() {
                values::remember_exception(e);
            }
        }
        out
    };
    SCOPE.with(|c| c.set(prev));
    // A callback made on behalf of an addon drains microtasks before it
    // returns, the way Node's does: a promise resolved inside it is settled
    // before the addon's own code looks at the result.
    crate::host::job().iso().perform_microtask_checkpoint();
    match out {
        Some(v) => {
            if !result.is_null() {
                unsafe { *result = as_raw(v) };
            }
            NAPI_OK
        }
        None => NAPI_PENDING_EXCEPTION,
    }
}

#[no_mangle]
pub unsafe extern "C" fn node_api_post_finalizer(
    env: napi_env,
    finalize_cb: Option<napi_finalize>,
    finalize_data: *mut c_void,
    finalize_hint: *mut c_void,
) -> napi_status {
    let Some(f) = finalize_cb else {
        return NAPI_INVALID_ARG;
    };
    if push(Event::Finalize(
        env,
        f as usize,
        finalize_data as usize,
        finalize_hint as usize,
    )) {
        NAPI_OK
    } else {
        // No loop left to post to: run it now, which is the same guarantee one
        // tick early.
        unsafe { f(env, finalize_data, finalize_hint) };
        NAPI_OK
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_adjust_external_memory(
    _env: napi_env,
    change: i64,
    result: *mut i64,
) -> napi_status {
    // V8 tracks external memory only through its own allocators; this host
    // does not account for an addon's, so the answer is the change itself —
    // which is what Node reports when nothing else is outstanding.
    if !result.is_null() {
        unsafe { *result = change };
    }
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_fatal_error(
    location: *const u8,
    location_len: usize,
    message: *const u8,
    message_len: usize,
) -> ! {
    let loc = text(location, location_len).unwrap_or_default();
    let msg = text(message, message_len).unwrap_or_default();
    eprintln!("aetox-rtd: fatal error from native addon: {}: {}", loc, msg);
    std::process::abort();
}

#[no_mangle]
pub unsafe extern "C" fn napi_fatal_exception(_env: napi_env, err: napi_value) -> napi_status {
    let scope = match unsafe { scope() } {
        Some(s) => s,
        None => {
            eprintln!("aetox-rtd: uncaught exception from native addon");
            std::process::abort();
        }
    };
    let text = if err.is_null() {
        "uncaught exception from native addon".to_string()
    } else {
        let v = unsafe { as_value(err) };
        let detail = v
            .to_string(scope)
            .map(|s| s.to_rust_string_lossy(scope))
            .unwrap_or_default();
        format!("uncaught exception from native addon: {}", detail)
    };
    // Node's napi_fatal_exception hands the error to the uncaught-exception
    // path, which for a host with no such handler is fatal. This host has a
    // job outcome instead: it is reported as the job's error, and the job
    // stops.
    crate::host::throw_code(scope, "native:fatal-exception", &text);
    set_pending(true);
    NAPI_OK
}
