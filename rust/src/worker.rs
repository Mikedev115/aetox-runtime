//! `node:worker_threads`: one OS thread with its own V8 isolate per worker.
//!
//! A worker is a second job in the same process. Everything a job already owns
//! — its isolate, its module graph, its event loop — is per-thread state, so a
//! worker thread runs the same `Job` machinery the CLI runs, on the prelude
//! snapshot the process already built (`snapshot.rs::isolate_bytes` says the
//! blob is meant for exactly this).
//!
//! What crosses between the two threads is bytes: a message is serialised with
//! V8's `ValueSerializer` on the sending isolate and deserialised on the
//! receiving one, which is what makes a `Uint8Array` arrive as a `Uint8Array`
//! and an object keep its shape. A `MessagePort` inside a message is a host
//! object in the serializer's sense — it writes the endpoint id — so a port
//! can be transferred, which is the whole point of `postMessage(v, [port])`.
//!
//! Nothing here touches another thread's isolate: a thread only ever calls
//! into V8 on its own scope, and the only cross-thread verbs are
//! `terminate_execution` (V8's own, thread-safe) and pushing onto a queue.

use crate::host::{job, Caught, Cancel, Ev, Job};
use crate::proto::JobSpec;
use v8::{ValueDeserializerHelper, ValueSerializerHelper};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock};

/// The property a `MessagePort` wrapper carries its endpoint id on. The
/// serializer's `is_host_object` looks for it, so the name is one contract
/// between this file and the node-compat prelude (`js/node/worker_threads.js`).
const PORT_TAG: &str = "__aetoxPortId";
const TAG_PORT: u32 = 1;

// ---- queues --------------------------------------------------------------

/// What a worker tells its parent. One queue per handle, so 'message' before
/// 'exit' is the order the parent sees, which is the order the worker made.
pub enum HEv {
    /// The thread is up and about to run its script: Node's 'online'.
    Online,
    Message(Vec<u8>),
    Error(String),
    Exit(i32),
}

pub struct Handle {
    pub id: u64,
    pub thread_id: u64,
    /// worker -> parent
    out: Mutex<VecDeque<HEv>>,
    /// parent -> worker (`parentPort`)
    inbox: Mutex<VecDeque<Vec<u8>>>,
    cv: Condvar,
    iso: Mutex<Option<v8::IsolateHandle>>,
    pub terminated: AtomicBool,
    pub exited: AtomicBool,
    /// Whether this worker keeps its parent's loop alive (`unref()` opts out).
    pub refd: AtomicBool,
    /// Whether the worker's own `parentPort` has a 'message' listener, which
    /// is what keeps a worker's loop alive in Node.
    pub parent_refd: AtomicBool,
}

impl Handle {
    fn new(id: u64, thread_id: u64) -> Arc<Handle> {
        Arc::new(Handle {
            id,
            thread_id,
            out: Mutex::new(VecDeque::new()),
            inbox: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            iso: Mutex::new(None),
            terminated: AtomicBool::new(false),
            exited: AtomicBool::new(false),
            refd: AtomicBool::new(true),
            parent_refd: AtomicBool::new(false),
        })
    }
    fn push(&self, ev: HEv) {
        if let Ok(mut q) = self.out.lock() {
            q.push_back(ev);
        }
        self.cv.notify_all();
        wake();
    }
    fn pop_out(&self) -> Option<HEv> {
        self.out.lock().ok().and_then(|mut q| q.pop_front())
    }
    fn has_out(&self) -> bool {
        self.out.lock().map(|q| !q.is_empty()).unwrap_or(false)
    }
    fn push_in(&self, data: Vec<u8>) {
        if let Ok(mut q) = self.inbox.lock() {
            q.push_back(data);
        }
        self.cv.notify_all();
        wake();
    }
    fn pop_in(&self) -> Option<Vec<u8>> {
        self.inbox.lock().ok().and_then(|mut q| q.pop_front())
    }
    fn set_iso(&self, h: v8::IsolateHandle) {
        if let Ok(mut g) = self.iso.lock() {
            *g = Some(h);
        }
    }
    fn terminate(&self) {
        self.terminated.store(true, Ordering::SeqCst);
        if let Ok(g) = self.iso.lock() {
            if let Some(h) = g.as_ref() {
                h.terminate_execution();
            }
        }
        // A worker spinning in JS is stopped by the interrupt above; one
        // asleep in its own loop is not, so it is woken to look.
        wake();
    }
}

/// One end of a `MessageChannel`. Both ends live in a process-wide registry so
/// a transferred port is a number on the wire and a lookup here — the isolate
/// that receives it never needs the sender's `Arc`.
pub struct Endpoint {
    pub id: u64,
    inbox: Mutex<VecDeque<Vec<u8>>>,
    pub open: AtomicBool,
    /// The other end: what is posted here arrives there.
    peer: AtomicU64,
    /// Somebody listens on it, which keeps the loop as an open handle does.
    refd: AtomicBool,
}

impl Endpoint {
    fn post(&self, data: Vec<u8>) {
        if !self.open.load(Ordering::SeqCst) {
            return;
        }
        if let Ok(mut q) = self.inbox.lock() {
            q.push_back(data);
        }
        wake();
    }
    fn pop(&self) -> Option<Vec<u8>> {
        self.inbox.lock().ok().and_then(|mut q| q.pop_front())
    }
    fn close(&self) {
        self.open.store(false, Ordering::SeqCst);
        if let Ok(mut q) = self.inbox.lock() {
            q.clear();
        }
    }
}

fn registry() -> &'static Mutex<HashMap<u64, Arc<Endpoint>>> {
    static R: OnceLock<Mutex<HashMap<u64, Arc<Endpoint>>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(HashMap::new()))
}

fn next_id() -> u64 {
    static N: AtomicU64 = AtomicU64::new(1);
    N.fetch_add(1, Ordering::SeqCst)
}

fn new_endpoint() -> Arc<Endpoint> {
    let id = next_id();
    let ep = Arc::new(Endpoint {
        id,
        inbox: Mutex::new(VecDeque::new()),
        open: AtomicBool::new(true),
        peer: AtomicU64::new(0),
        refd: AtomicBool::new(false),
    });
    if let Ok(mut m) = registry().lock() {
        m.insert(id, ep.clone());
    }
    ep
}

fn endpoint(id: u64) -> Option<Arc<Endpoint>> {
    registry().lock().ok().and_then(|m| m.get(&id).cloned())
}

/// The loop waker. A worker thread posts from outside the parent's loop, so
/// the loop has to be able to sleep instead of spin; one process-wide condvar
/// is enough because a job re-checks its own queues after every wake.
fn waker() -> &'static (Mutex<u64>, Condvar) {
    static W: OnceLock<(Mutex<u64>, Condvar)> = OnceLock::new();
    W.get_or_init(|| (Mutex::new(0), Condvar::new()))
}

fn wake() {
    let (m, cv) = waker();
    if let Ok(mut g) = m.lock() {
        *g = g.wrapping_add(1);
    }
    cv.notify_all();
}

/// Block the loop for at most `ms`, returning early when any thread posted.
pub fn wait(ms: u64) {
    let (m, cv) = waker();
    if let Ok(g) = m.lock() {
        let _ = cv.wait_timeout(g, std::time::Duration::from_millis(ms.max(1)));
    }
}

// ---- structured clone ----------------------------------------------------

type Shared = HashMap<u32, v8::SharedRef<v8::BackingStore>>;

/// Shared memory on its way to another thread, which takes it out by its number:
/// a message is read once.
fn shared() -> &'static Mutex<(u32, Shared)> {
    static S: OnceLock<Mutex<(u32, Shared)>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// The ports met on the way, whose numbers go ahead of the value.
struct SerImpl {
    ports: std::rc::Rc<std::cell::RefCell<Vec<u64>>>,
}

impl v8::ValueSerializerImpl for SerImpl {
    fn throw_data_clone_error<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        message: v8::Local<'s, v8::String>,
    ) {
        let text = message.to_rust_string_lossy(scope);
        let msg = format!("DataCloneError: {}", text);
        if let Some(s) = v8::String::new(scope, &msg) {
            let e = v8::Exception::error(scope, s);
            scope.throw_exception(e);
        }
    }
    fn get_shared_array_buffer_id<'s>(
        &self,
        _scope: &mut v8::PinScope<'s, '_>,
        buffer: v8::Local<'s, v8::SharedArrayBuffer>,
    ) -> Option<u32> {
        let mut s = shared().lock().ok()?;
        s.0 = s.0.wrapping_add(1);
        let id = s.0;
        s.1.insert(id, buffer.get_backing_store());
        Some(id)
    }
    fn has_custom_host_object(&self, _isolate: &v8::Isolate) -> bool {
        true
    }
    fn is_host_object<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        object: v8::Local<'s, v8::Object>,
    ) -> Option<bool> {
        // `Some(false)` is the answer that matters: V8 reads `Nothing` here as
        // "the delegate failed" and aborts the whole serialisation, which is
        // what made every plain object unclonable the first time.
        match crate::host::get_prop(scope, object, PORT_TAG) {
            Some(v) if v.is_number() => Some(true),
            _ => Some(false),
        }
    }
    fn write_host_object<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        object: v8::Local<'s, v8::Object>,
        helper: &dyn v8::ValueSerializerHelper,
    ) -> Option<bool> {
        let v = crate::host::get_prop(scope, object, PORT_TAG)?;
        let id = v.number_value(scope)? as u64;
        self.ports.borrow_mut().push(id);
        helper.write_uint32(TAG_PORT);
        helper.write_uint32((id & 0xffff_ffff) as u32);
        helper.write_uint32((id >> 32) as u32);
        Some(true)
    }
}

/// The value's ports, made before it is read: V8 runs no JavaScript while it reads.
struct DeImpl {
    ports: HashMap<u64, v8::Global<v8::Object>>,
}

impl v8::ValueDeserializerImpl for DeImpl {
    fn get_shared_array_buffer_from_id<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        id: u32,
    ) -> Option<v8::Local<'s, v8::SharedArrayBuffer>> {
        let store = shared().lock().ok()?.1.remove(&id)?;
        Some(v8::SharedArrayBuffer::with_backing_store(scope, &store))
    }
    fn read_host_object<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        de: &dyn v8::ValueDeserializerHelper,
    ) -> Option<v8::Local<'s, v8::Object>> {
        let mut tag = 0u32;
        let mut lo = 0u32;
        let mut hi = 0u32;
        if !de.read_uint32(&mut tag) || !de.read_uint32(&mut lo) || !de.read_uint32(&mut hi) {
            return None;
        }
        if tag != TAG_PORT {
            return None;
        }
        let id = ((hi as u64) << 32) | lo as u64;
        self.ports.get(&id).map(|p| v8::Local::new(&*scope, p))
    }
}

/// The view over a typed array's or `ArrayBuffer`'s bytes, if `v` is one.
fn as_array_buffer<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    v: v8::Local<'s, v8::Value>,
) -> Option<v8::Local<'s, v8::ArrayBuffer>> {
    // A typed array, a DataView or an ArrayBuffer itself: the transfer list
    // names whichever the caller has.
    if let Ok(ab) = v8::Local::<v8::ArrayBuffer>::try_from(v) {
        return Some(ab);
    }
    if v.is_typed_array() || v.is_data_view() || v.is_shared_array_buffer() {
        let buf = crate::host::get_prop(scope, v.to_object(scope)?, "buffer")?;
        return v8::Local::<v8::ArrayBuffer>::try_from(buf).ok();
    }
    None
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn get_u32(data: &[u8], at: &mut usize) -> Option<u32> {
    let end = at.checked_add(4)?;
    let b = data.get(*at..end)?;
    *at = end;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn envelope(ports: &[u64], side: &[(u32, Vec<u8>)], body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 16);
    put_u32(&mut out, ports.len() as u32);
    for id in ports {
        put_u32(&mut out, *id as u32);
        put_u32(&mut out, (*id >> 32) as u32);
    }
    put_u32(&mut out, side.len() as u32);
    for (id, bytes) in side {
        put_u32(&mut out, *id);
        put_u32(&mut out, bytes.len() as u32);
        out.extend_from_slice(bytes);
    }
    put_u32(&mut out, body.len() as u32);
    out.extend_from_slice(body);
    out
}

type Envelope<'a> = (Vec<u64>, Vec<(u32, Vec<u8>)>, &'a [u8]);

fn unwrap_envelope(data: &[u8]) -> Option<Envelope<'_>> {
    let mut at = 0usize;
    let mut ports = Vec::new();
    for _ in 0..get_u32(data, &mut at)? {
        let lo = get_u32(data, &mut at)? as u64;
        ports.push(((get_u32(data, &mut at)? as u64) << 32) | lo);
    }
    let n = get_u32(data, &mut at)? as usize;
    let mut side = Vec::with_capacity(n);
    for _ in 0..n {
        let id = get_u32(data, &mut at)?;
        let len = get_u32(data, &mut at)? as usize;
        let end = at.checked_add(len)?;
        let bytes = data.get(at..end)?.to_vec();
        at = end;
        side.push((id, bytes));
    }
    let len = get_u32(data, &mut at)? as usize;
    let end = at.checked_add(len)?;
    let body = data.get(at..end)?;
    Some((ports, side, body))
}

/// Serialise `value`, moving the ArrayBuffers named in `transfers` (their
/// bytes travel once, and the sender's buffer is left detached, which is what
/// a transfer means to the code that asked for it).
/// Re-tie a value from a callback's argument scope to the scope it is used
/// in. `FunctionCallbackArguments::get` and `PinScope` carry independent
/// lifetimes, and the serializer needs one for both.
fn rebind<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    v: v8::Local<'_, v8::Value>,
) -> v8::Local<'s, v8::Value> {
    let g = v8::Global::new(scope, v);
    v8::Local::new(scope, &g)
}

fn serialize<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    value: v8::Local<'s, v8::Value>,
    transfers: &[v8::Local<'s, v8::Value>],
) -> Result<Vec<u8>, String> {
    let context = scope.get_current_context();
    let ports = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let ser = v8::ValueSerializer::new(scope, Box::new(SerImpl { ports: ports.clone() }));
    let mut side: Vec<(u32, Vec<u8>)> = Vec::new();
    let mut tid = 0u32;
    for t in transfers {
        let Some(ab) = as_array_buffer(scope, *t) else {
            continue;
        };
        let len = ab.byte_length();
        let bytes = if len == 0 {
            Vec::new()
        } else {
            let store = ab.get_backing_store();
            match store.data() {
                Some(p) => unsafe { std::slice::from_raw_parts(p.as_ptr() as *const u8, len) }.to_vec(),
                None => Vec::new(),
            }
        };
        ser.transfer_array_buffer(tid, ab);
        side.push((tid, bytes));
        let _ = ab.detach(None);
        tid += 1;
    }
    if ser.write_value(context, value) != Some(true) {
        return Err("the value could not be cloned".into());
    }
    let body = ser.release();
    let ports = ports.borrow();
    Ok(envelope(&ports, &side, &body))
}

fn deserialize<'s>(scope: &mut v8::PinScope<'s, '_>, data: &[u8]) -> Option<v8::Local<'s, v8::Value>> {
    let (ids, side, body) = unwrap_envelope(data)?;
    let context = scope.get_current_context();
    let mut ports = HashMap::new();
    if !ids.is_empty() {
        let global = context.global(scope);
        let f = crate::host::get_prop(scope, global, "__aetoxPortNew")?;
        let f = v8::Local::<v8::Function>::try_from(f).ok()?;
        for id in ids {
            let arg = v8::Number::new(scope, id as f64);
            let p = v8::Local::<v8::Object>::try_from(f.call(scope, global.into(), &[arg.into()])?).ok()?;
            ports.insert(id, v8::Global::new(scope, p));
        }
    }
    let de = v8::ValueDeserializer::new(scope, Box::new(DeImpl { ports }), body);
    for (id, bytes) in side {
        let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
        let ab = v8::ArrayBuffer::with_backing_store(scope, &store);
        de.transfer_array_buffer(id, ab);
    }
    de.read_value(context)
}

// ---- the worker thread ---------------------------------------------------

pub struct Start {
    pub handle: Arc<Handle>,
    pub spec: JobSpec,
    pub parent_id: u64,
    pub tx: mpsc::Sender<Ev>,
    pub data: Vec<u8>,
}

pub fn spawn(start: Start) {
    let h = start.handle.clone();
    let name = format!("aetox-worker-{}", h.thread_id);
    let r = std::thread::Builder::new()
        .name(name)
        .spawn(move || run_worker(start));
    if let Err(e) = r {
        h.push(HEv::Error(format!("could not start the worker thread: {}", e)));
        h.exited.store(true, Ordering::SeqCst);
        h.push(HEv::Exit(1));
    }
}

fn run_worker(st: Start) {
    let code = worker_main(&st);
    st.handle.exited.store(true, Ordering::SeqCst);
    st.handle.push(HEv::Exit(code));
}

/// Node's own text for a thrown error is `Name: message`; the error event
/// carries an Error whose `.message` is the part after the name.
fn error_text(msg: &str) -> String {
    let m = msg.trim_end();
    for pre in [
        "Error: ",
        "TypeError: ",
        "RangeError: ",
        "SyntaxError: ",
        "ReferenceError: ",
        "EvalError: ",
        "URIError: ",
        "AggregateError: ",
    ] {
        if let Some(rest) = m.strip_prefix(pre) {
            return rest.to_string();
        }
    }
    m.to_string()
}

fn worker_main(st: &Start) -> i32 {
    crate::loader::clear_probes();
    crate::vm::clear();
    let cancel = Cancel::new();
    let boxed = Job::new(&st.spec, st.parent_id, cancel.clone(), st.tx.clone());
    let jp = Box::into_raw(boxed);
    crate::host::install_job(jp);
    let j = unsafe { &*jp };
    j.self_worker.borrow_mut().replace(st.handle.clone());
    if st.handle.terminated.load(Ordering::SeqCst) {
        crate::host::clear_job();
        unsafe { drop(Box::from_raw(jp)) };
        return 1;
    }

    // A worker's heap is its own and starts small. What this does not do is
    // bound the process's footprint: measured from inside, a worker running
    // the eight-worker fixture's hash chain holds about 5 MB of heap, and the
    // floor an idle isolate costs is what nine isolates weigh — the report
    // `docs/reports/2026-12-08-lane-worker.md` has the numbers.
    let heap_max = 128 * 1024 * 1024usize;
    let heap_init = 2 * 1024 * 1024usize;
    let blob = crate::host::snapshot_bytes();
    let from_snapshot = blob.is_some();
    let mut owned = match blob {
        Some(bytes) => crate::snapshot::isolate_bytes(
            bytes,
            crate::native::external_references(),
            heap_init,
            heap_max,
        ),
        None => {
            let params = v8::CreateParams::default().heap_limits(heap_init, heap_max);
            v8::Isolate::new(params)
        }
    };
    {
        let isolate = &mut owned;
        j.isolate.set(&mut **isolate);
        let ih = crate::host::guard_isolate(isolate, cancel, heap_max);
        st.handle.set_iso(ih);
        isolate.set_host_initialize_import_meta_object_callback(crate::module::import_meta_cb);
        isolate.set_host_import_module_dynamically_callback(crate::module::dyn_import_cb);
    }

    let outcome;
    {
        let scope = std::pin::pin!(v8::HandleScope::new(&mut owned));
        let scope = &mut scope.init();
        let context = v8::Context::new(scope, Default::default());
        let scope = &mut v8::ContextScope::new(scope, context);
        install_worker_globals(scope, st);
        st.handle.push(HEv::Online);
        outcome = crate::module::execute(scope, &st.spec, st.parent_id, from_snapshot);
    }

    let mut code = j.exit_code.get().unwrap_or(0);
    if st.handle.terminated.load(Ordering::SeqCst) {
        code = 1;
    } else if let Some(ev) = &outcome {
        // Anything but a clean finish is an error the parent has to see: a
        // worker that dies silently leaves the job waiting on a message that
        // will never come, which is the one failure mode with no symptom.
        match ev.get("ev").and_then(|v| v.as_str()) {
            Some("job.error") => {
                let msg = ev
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("worker error");
                st.handle.push(HEv::Error(error_text(msg)));
                code = 1;
            }
            Some("job.killed") => {
                let why = ev.get("reason").and_then(|v| v.as_str()).unwrap_or("killed");
                st.handle
                    .push(HEv::Error(format!("the worker was stopped: {}", why)));
                code = 1;
            }
            _ => {}
        }
    }
    j.net.close_all();
    j.self_worker.borrow_mut().take();
    crate::host::clear_job();
    unsafe { drop(Box::from_raw(jp)) };
    drop(owned);
    code
}

/// `workerData`, `threadId` and the worker's identity, installed on the fresh
/// context before the worker's script runs. `js/node/worker_threads.js` reads them when
/// `worker_threads` is first required, which is after this point.
fn install_worker_globals(scope: &mut v8::PinScope, st: &Start) {
    let global = scope.get_current_context().global(scope);
    let data = match deserialize(scope, &st.data) {
        Some(v) => v,
        None => v8::undefined(scope).into(),
    };
    if let Some(k) = v8::String::new(scope, "__aetoxWorkerData") {
        let _ = global.set(scope, k.into(), data);
    }
    let info = v8::Object::new(scope);
    let fields: [(&str, v8::Local<v8::Value>); 3] = [
        ("threadId", v8::Number::new(scope, st.handle.thread_id as f64).into()),
        ("workerId", v8::Number::new(scope, st.handle.id as f64).into()),
        ("mainThread", v8::Boolean::new(scope, false).into()),
    ];
    for (k, v) in fields {
        if let Some(key) = v8::String::new(scope, k) {
            let _ = info.set(scope, key.into(), v);
        }
    }
    if let Some(k) = v8::String::new(scope, "__aetoxWorkerInfo") {
        let _ = global.set(scope, k.into(), info.into());
    }
}

// ---- the event loop's side ----------------------------------------------

/// What draining the worker queues produced, in the shape `module::pump`
/// already speaks for sockets.
pub enum WDrain {
    Idle,
    Stop(Option<serde_json::Value>),
}

fn call_js(
    scope: &mut v8::PinScope,
    name: &str,
    args: &[v8::Local<v8::Value>],
) -> Result<(), Caught> {
    let global = scope.get_current_context().global(scope);
    let Some(f) = crate::host::get_prop(scope, global, name) else {
        return Ok(());
    };
    let Ok(f) = v8::Local::<v8::Function>::try_from(f) else {
        return Ok(());
    };
    let res = {
        v8::tc_scope!(let tc, scope);
        match f.call(tc, global.into(), args) {
            Some(_) => Ok(()),
            None => Err(crate::module::caught(tc)),
        }
    };
    res
}

fn num<'s>(scope: &mut v8::PinScope<'s, '_>, n: f64) -> v8::Local<'s, v8::Value> {
    v8::Number::new(scope, n).into()
}

fn text<'s>(scope: &mut v8::PinScope<'s, '_>, s: &str) -> v8::Local<'s, v8::Value> {
    match v8::String::new(scope, s) {
        Some(v) => v.into(),
        None => v8::undefined(scope).into(),
    }
}

/// Hand every queued message and worker event to JS, on the isolate's own
/// thread, inside the loop — the one place a callback into V8 is allowed.
pub fn drain(scope: &mut v8::PinScope, j: &Job) -> WDrain {
    let me = j.self_worker.borrow().clone();
    if let Some(h) = me {
        while let Some(data) = h.pop_in() {
            let Some(v) = deserialize(scope, &data) else {
                continue;
            };
            let slot = num(scope, 0.0);
            if let Err(c) = call_js(scope, "__aetoxPortMessage", &[slot, v]) {
                return stop(scope, j, c);
            }
        }
    }
    let handles: Vec<Arc<Handle>> = j.workers.borrow().values().cloned().collect();
    for h in handles {
        while let Some(ev) = h.pop_out() {
            let (kind, payload) = match ev {
                HEv::Online => ("online", v8::undefined(scope).into()),
                HEv::Message(data) => {
                    let Some(v) = deserialize(scope, &data) else {
                        continue;
                    };
                    ("message", v)
                }
                HEv::Error(msg) => ("error", text(scope, &msg)),
                HEv::Exit(code) => ("exit", num(scope, code as f64)),
            };
            let id = num(scope, h.id as f64);
            let k = text(scope, kind);
            if let Err(c) = call_js(scope, "__aetoxWorkerEvent", &[id, k, payload]) {
                return stop(scope, j, c);
            }
        }
    }
    let ports: Vec<Arc<Endpoint>> = j.ports.borrow().values().cloned().collect();
    for p in ports {
        while let Some(data) = p.pop() {
            let id = num(scope, p.id as f64);
            if data.is_empty() {
                p.close();
                j.ports.borrow_mut().remove(&p.id);
                let nothing = v8::undefined(scope).into();
                let ended = v8::Boolean::new(scope, true).into();
                if let Err(c) = call_js(scope, "__aetoxPortMessage", &[id, nothing, ended]) {
                    return stop(scope, j, c);
                }
                break;
            }
            let Some(v) = deserialize(scope, &data) else {
                continue;
            };
            if let Err(c) = call_js(scope, "__aetoxPortMessage", &[id, v]) {
                return stop(scope, j, c);
            }
        }
    }
    WDrain::Idle
}

fn stop(scope: &mut v8::PinScope, j: &Job, c: Caught) -> WDrain {
    if j.exit_code.get().is_some() {
        return WDrain::Stop(None);
    }
    if let Some(k) = crate::module::killed_check(j) {
        return WDrain::Stop(Some(k));
    }
    // A throw inside an event handler must not vanish: describe it the way the
    // entry point's own exceptions are described.
    let _ = scope;
    WDrain::Stop(Some(j.error_event(c)))
}

/// Whether this job is a worker its parent has asked to stop. A terminated
/// worker is usually inside JS, where the interrupt lands; when it is asleep
/// in the loop instead, this is what ends it.
pub fn stop_requested(j: &Job) -> bool {
    match j.self_worker.borrow().as_ref() {
        Some(h) => h.terminated.load(Ordering::SeqCst),
        None => false,
    }
}

/// How many open handles keep this job's loop alive.
pub fn live(j: &Job) -> u64 {
    let mut n = 0u64;
    for h in j.workers.borrow().values() {
        if !h.exited.load(Ordering::SeqCst) && h.refd.load(Ordering::SeqCst) {
            n += 1;
            continue;
        }
        // A worker that has just ended still owes the loop its last events
        // ('message', 'exit'). Counting it as gone here would end the job
        // between the thread setting `exited` and the loop draining them.
        if h.has_out() {
            n += 1;
        }
    }
    if let Some(h) = j.self_worker.borrow().as_ref() {
        if h.parent_refd.load(Ordering::SeqCst) {
            n += 1;
        }
    }
    n + j.ports.borrow().values().filter(|p| p.refd.load(Ordering::SeqCst)).count() as u64
}

/// Job end: no worker of this job may outlive it, or a `test` run of many
/// files in one process leaves a thread (and its isolate) behind per file.
pub fn kill_all(j: &Job) {
    let handles: Vec<Arc<Handle>> = j.workers.borrow().values().cloned().collect();
    for h in handles {
        h.terminate();
    }
    for _ in 0..500 {
        if j.workers
            .borrow()
            .values()
            .all(|h| h.exited.load(Ordering::SeqCst))
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    j.workers.borrow_mut().clear();
}

// ---- natives -------------------------------------------------------------

fn arg(scope: &v8::PinScope, a: &v8::FunctionCallbackArguments, i: i32) -> String {
    crate::host::js_str(scope, a.get(i))
}

fn transfer_list<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    v: v8::Local<'s, v8::Value>,
) -> Vec<v8::Local<'s, v8::Value>> {
    let mut out = Vec::new();
    let Ok(arr) = v8::Local::<v8::Array>::try_from(v) else {
        return out;
    };
    for i in 0..arr.length() {
        if let Some(e) = arr.get_index(scope, i) {
            out.push(e);
        }
    }
    out
}

/// `workerNew(path, workerData, optionsJson)` — starts the thread and answers
/// `{id, threadId}` as JSON.
fn cb_worker_new(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let parent = job();
    let path = arg(scope, &a, 0);
    let value = rebind(scope, a.get(1));
    let list = rebind(scope, a.get(3));
    let transfers = transfer_list(scope, list);
    let data = match serialize(scope, value, &transfers) {
        Ok(b) => b,
        Err(e) => {
            throw(scope, &format!("DataCloneError: {}", e));
            return;
        }
    };
    // A port in `workerData` travels as its endpoint id (a host object to the
    // serializer), so the worker resolves it in the registry; the sender's
    // wrapper is let go by the JS side.
    let id = next_id();
    let thread_id = next_id();
    let handle = Handle::new(id, thread_id);
    let spec = JobSpec {
        entry: path,
        cwd: Some(parent.cwd.to_string_lossy().into_owned()),
        argv: Vec::new(),
        env: parent.env.clone(),
        allow: parent.allow.clone(),
        limits: Some(crate::proto::Limits {
            heap_mb: 64,
            timeout_ms: 0,
        }),
        deterministic: None,
        // A worker's decisions land in the same log — the file is the process's,
        // opened once, so there is no path to carry.
        audit: None,
        // A worker's output goes to its parent, not to fd 1: no raw mode.
        raw: false,
        // A worker is one job on its own isolate and ends with it; the parent's
        // realm, if it has one, is not the worker's to keep.
        stateful: Some(false),
    };
    parent.workers.borrow_mut().insert(id, handle.clone());
    spawn(Start {
        handle,
        spec,
        parent_id: parent.id,
        tx: parent.tx.clone(),
        data,
    });
    let out = format!("{{\"id\":{},\"threadId\":{}}}", id, thread_id);
    rv.set(text(scope, &out));
}

/// `workerPost(id, value, transferList)` — structured clone into the worker's
/// `parentPort`.
fn cb_worker_post(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = arg(scope, &a, 0).parse::<u64>().unwrap_or(0);
    let Some(h) = job().workers.borrow().get(&id).cloned() else {
        throw(scope, "the worker is gone");
        return;
    };
    let value = rebind(scope, a.get(1));
    let list = rebind(scope, a.get(2));
    let transfers = transfer_list(scope, list);
    match serialize(scope, value, &transfers) {
        Ok(b) => h.push_in(b),
        Err(e) => throw(scope, &format!("DataCloneError: {}", e)),
    }
}

fn cb_worker_terminate(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = arg(scope, &a, 0).parse::<u64>().unwrap_or(0);
    if let Some(h) = job().workers.borrow().get(&id).cloned() {
        h.terminate();
    }
    wake();
}

fn cb_worker_ref(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = arg(scope, &a, 0).parse::<u64>().unwrap_or(0);
    let on = a.get(1).boolean_value(scope);
    if let Some(h) = job().workers.borrow().get(&id).cloned() {
        h.refd.store(on, Ordering::SeqCst);
    }
}

/// `portNew(other)`: a port, joined to `other` when that is given.
fn cb_port_new(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let ep = new_endpoint();
    if let Some(other) = arg(scope, &a, 0).parse::<u64>().ok().and_then(endpoint) {
        other.peer.store(ep.id, Ordering::SeqCst);
        ep.peer.store(other.id, Ordering::SeqCst);
    }
    job().ports.borrow_mut().insert(ep.id, ep.clone());
    rv.set(v8::Number::new(scope, ep.id as f64).into());
}

/// `portPost(id, value, transferList)`.
fn cb_port_post(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = arg(scope, &a, 0).parse::<u64>().unwrap_or(0);
    let Some(ep) = endpoint(id) else {
        throw(scope, "the message port is closed");
        return;
    };
    let value = rebind(scope, a.get(1));
    let list = rebind(scope, a.get(2));
    let transfers = transfer_list(scope, list);
    match serialize(scope, value, &transfers) {
        // To a port whose other end has closed: node drops it, and so does this.
        Ok(b) => {
            if let Some(other) = endpoint(ep.peer.load(Ordering::SeqCst)) {
                other.post(b);
            }
        }
        Err(e) => throw(scope, &format!("DataCloneError: {}", e)),
    }
}

/// `portReceive(id)` — Node's `receiveMessageOnPort`, synchronously.
fn cb_port_receive(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = arg(scope, &a, 0).parse::<u64>().unwrap_or(0);
    let Some(ep) = endpoint(id) else {
        return;
    };
    let Some(data) = ep.pop() else {
        return;
    };
    if data.is_empty() {
        // The end is for the loop to tell.
        ep.post(data);
        return;
    }
    let Some(v) = deserialize(scope, &data) else {
        return;
    };
    let out = v8::Object::new(scope);
    if let Some(k) = v8::String::new(scope, "message") {
        let _ = out.set(scope, k.into(), v);
    }
    rv.set(out.into());
}

/// `portAdopt(id)` — this job now drains an endpoint another thread handed
/// over (a port that arrived inside a message).
fn cb_port_adopt(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = arg(scope, &a, 0).parse::<u64>().unwrap_or(0);
    if let Some(ep) = endpoint(id) {
        job().ports.borrow_mut().insert(id, ep);
    }
    wake();
}

/// `portRelease(id)` — this job stops draining the endpoint because the port
/// was transferred to another thread. The endpoint itself stays open: the
/// other end is still listening.
fn cb_port_release(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = arg(scope, &a, 0).parse::<u64>().unwrap_or(0);
    job().ports.borrow_mut().remove(&id);
}

/// `portRef(id, on)`: whether the port keeps the loop.
fn cb_port_ref(scope: &mut v8::PinScope, a: v8::FunctionCallbackArguments, _rv: v8::ReturnValue<v8::Value>) {
    if let Some(ep) = arg(scope, &a, 0).parse::<u64>().ok().and_then(endpoint) {
        ep.refd.store(a.get(1).is_true(), Ordering::SeqCst);
    }
}

fn cb_port_close(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = arg(scope, &a, 0).parse::<u64>().unwrap_or(0);
    job().ports.borrow_mut().remove(&id);
    if let Some(ep) = endpoint(id) {
        ep.close();
        // An empty word is the end: it comes after all that was posted before it.
        if let Some(other) = endpoint(ep.peer.load(Ordering::SeqCst)) {
            other.post(Vec::new());
        }
    }
    if let Ok(mut m) = registry().lock() {
        m.remove(&id);
    }
    wake();
}

/// `parentPortPost(value, transferList)` — the worker's end of its handle.
fn cb_parent_port_post(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let Some(h) = job().self_worker.borrow().clone() else {
        throw(scope, "parentPort is only available in a worker");
        return;
    };
    let value = rebind(scope, a.get(0));
    let list = rebind(scope, a.get(1));
    let transfers = transfer_list(scope, list);
    match serialize(scope, value, &transfers) {
        Ok(b) => h.push(HEv::Message(b)),
        Err(e) => throw(scope, &format!("DataCloneError: {}", e)),
    }
}

/// `parentPortRef(on)` — a 'message' listener on `parentPort` is what keeps a
/// worker's own loop alive, as in Node.
fn cb_parent_port_ref(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let on = a.get(0).boolean_value(scope);
    if let Some(h) = job().self_worker.borrow().clone() {
        h.parent_refd.store(on, Ordering::SeqCst);
    }
}

/// `netSharePorts(on)` — set by `cluster` in a worker, where every worker
/// binds the same port and the process owns one listening socket for it.
fn cb_net_share_ports(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let on = a.get(0).boolean_value(scope);
    job().shared_ports.set(on);
}

fn throw(scope: &mut v8::PinScope, msg: &str) {
    if let Some(s) = v8::String::new(scope, msg) {
        let e = v8::Exception::error(scope, s);
        scope.throw_exception(e);
    }
}

/// The callbacks above, in the order `install_bridge` puts them, for the
/// snapshot's external reference table.
pub fn external_references() -> Vec<v8::ExternalReference> {
    use v8::MapFnTo;
    vec![
        v8::ExternalReference { function: cb_worker_new.map_fn_to() },
        v8::ExternalReference { function: cb_worker_post.map_fn_to() },
        v8::ExternalReference { function: cb_worker_terminate.map_fn_to() },
        v8::ExternalReference { function: cb_worker_ref.map_fn_to() },
        v8::ExternalReference { function: cb_port_new.map_fn_to() },
        v8::ExternalReference { function: cb_port_post.map_fn_to() },
        v8::ExternalReference { function: cb_port_receive.map_fn_to() },
        v8::ExternalReference { function: cb_port_adopt.map_fn_to() },
        v8::ExternalReference { function: cb_port_release.map_fn_to() },
        v8::ExternalReference { function: cb_port_ref.map_fn_to() },
        v8::ExternalReference { function: cb_port_close.map_fn_to() },
        v8::ExternalReference { function: cb_parent_port_post.map_fn_to() },
        v8::ExternalReference { function: cb_parent_port_ref.map_fn_to() },
        v8::ExternalReference { function: cb_net_share_ports.map_fn_to() },
    ]
}

fn put(
    scope: &mut v8::PinScope,
    obj: v8::Local<v8::Object>,
    name: &str,
    f: impl v8::MapFnTo<v8::FunctionCallback>,
) {
    if let Some(func) = v8::Function::new(scope, f) {
        if let Some(k) = v8::String::new(scope, name) {
            let _ = obj.set(scope, k.into(), func.into());
        }
    }
}

pub fn install(scope: &mut v8::PinScope, obj: v8::Local<v8::Object>) {
    put(scope, obj, "workerNew", cb_worker_new);
    put(scope, obj, "workerPost", cb_worker_post);
    put(scope, obj, "workerTerminate", cb_worker_terminate);
    put(scope, obj, "workerRef", cb_worker_ref);
    put(scope, obj, "portNew", cb_port_new);
    put(scope, obj, "portPost", cb_port_post);
    put(scope, obj, "portReceive", cb_port_receive);
    put(scope, obj, "portAdopt", cb_port_adopt);
    put(scope, obj, "portRelease", cb_port_release);
    put(scope, obj, "portRef", cb_port_ref);
    put(scope, obj, "portClose", cb_port_close);
    put(scope, obj, "parentPortPost", cb_parent_port_post);
    put(scope, obj, "parentPortRef", cb_parent_port_ref);
    put(scope, obj, "netSharePorts", cb_net_share_ports);
}
