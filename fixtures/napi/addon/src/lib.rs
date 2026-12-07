//! A Node-API addon written in Rust, for the host's own test.
//!
//! It resolves every `napi_*` function out of the process that loaded it — no
//! import library, no `node.exe` — which is exactly how the rollup addon and
//! every napi-rs addon built with `dyn-symbols` do it
//! (`docs/reports/2026-12-07-napi-snapshot-spike.md`). If the host does not
//! export a name, this addon fails to load, so loading it at all is the test of
//! the export table.
//!
//! What it exports to JavaScript: `sum(a, b)`, `greet(name)`, `napiVersion`.

#![allow(non_snake_case)]

use std::ffi::c_void;
use std::sync::OnceLock;

type NapiEnv = *mut c_void;
type NapiValue = *mut c_void;
type NapiStatus = i32;
type NapiCallbackInfo = *mut c_void;

type GetCbInfo = unsafe extern "C" fn(
    NapiEnv,
    NapiCallbackInfo,
    *mut usize,
    *mut NapiValue,
    *mut NapiValue,
    *mut *mut c_void,
) -> NapiStatus;
type GetValueInt32 = unsafe extern "C" fn(NapiEnv, NapiValue, *mut i32) -> NapiStatus;
type CreateInt32 = unsafe extern "C" fn(NapiEnv, i32, *mut NapiValue) -> NapiStatus;
type CreateUint32 = unsafe extern "C" fn(NapiEnv, u32, *mut NapiValue) -> NapiStatus;
type CreateStringUtf8 =
    unsafe extern "C" fn(NapiEnv, *const u8, usize, *mut NapiValue) -> NapiStatus;
type GetValueStringUtf8 =
    unsafe extern "C" fn(NapiEnv, NapiValue, *mut u8, usize, *mut usize) -> NapiStatus;
type CreateFunction = unsafe extern "C" fn(
    NapiEnv,
    *const u8,
    usize,
    Option<unsafe extern "C" fn(NapiEnv, NapiCallbackInfo) -> NapiValue>,
    *mut c_void,
    *mut NapiValue,
) -> NapiStatus;
type SetNamedProperty = unsafe extern "C" fn(NapiEnv, NapiValue, *const u8, NapiValue) -> NapiStatus;
type GetVersion = unsafe extern "C" fn(NapiEnv, *mut u32) -> NapiStatus;
type CreateObject = unsafe extern "C" fn(NapiEnv, *mut NapiValue) -> NapiStatus;
type CreateDate = unsafe extern "C" fn(NapiEnv, f64, *mut NapiValue) -> NapiStatus;
type CreatePromise =
    unsafe extern "C" fn(NapiEnv, *mut *mut c_void, *mut NapiValue) -> NapiStatus;
type ResolveDeferred = unsafe extern "C" fn(NapiEnv, *mut c_void, NapiValue) -> NapiStatus;
type CreateAsyncWork = unsafe extern "C" fn(
    NapiEnv,
    NapiValue,
    NapiValue,
    Option<unsafe extern "C" fn(NapiEnv, *mut c_void)>,
    Option<unsafe extern "C" fn(NapiEnv, NapiStatus, *mut c_void)>,
    *mut c_void,
    *mut *mut c_void,
) -> NapiStatus;
type QueueAsyncWork = unsafe extern "C" fn(NapiEnv, *mut c_void) -> NapiStatus;
type CreateTsfn = unsafe extern "C" fn(
    NapiEnv,
    NapiValue,
    NapiValue,
    NapiValue,
    usize,
    usize,
    *mut c_void,
    Option<unsafe extern "C" fn(NapiEnv, *mut c_void, *mut c_void)>,
    *mut c_void,
    Option<unsafe extern "C" fn(NapiEnv, NapiValue, *mut c_void, *mut c_void)>,
    *mut *mut c_void,
) -> NapiStatus;
type CallTsfn = unsafe extern "C" fn(*mut c_void, *mut c_void, i32) -> NapiStatus;
type ReleaseTsfn = unsafe extern "C" fn(*mut c_void, i32) -> NapiStatus;

const NAPI_AUTO_LENGTH: usize = usize::MAX;

struct Api {
    get_cb_info: GetCbInfo,
    get_value_int32: GetValueInt32,
    create_int32: CreateInt32,
    create_uint32: CreateUint32,
    create_string_utf8: CreateStringUtf8,
    get_value_string_utf8: GetValueStringUtf8,
    create_function: CreateFunction,
    set_named_property: SetNamedProperty,
    get_version: GetVersion,
    create_object: CreateObject,
    create_date: CreateDate,
    create_promise: CreatePromise,
    resolve_deferred: ResolveDeferred,
    create_async_work: CreateAsyncWork,
    queue_async_work: QueueAsyncWork,
    create_tsfn: CreateTsfn,
    call_tsfn: CallTsfn,
    release_tsfn: ReleaseTsfn,
}

#[cfg(windows)]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
}

fn symbol(name: &str) -> *mut c_void {
    let mut c: Vec<u8> = name.as_bytes().to_vec();
    c.push(0);
    #[cfg(windows)]
    unsafe {
        GetProcAddress(GetModuleHandleW(std::ptr::null()), c.as_ptr())
    }
    #[cfg(not(windows))]
    {
        // dlopen(NULL) is the running program: the same question.
        let _ = c;
        std::ptr::null_mut()
    }
}

fn need<T>(name: &str) -> T {
    let p = symbol(name);
    assert!(!p.is_null(), "host does not export {}", name);
    unsafe { std::mem::transmute_copy::<*mut c_void, T>(&p) }
}

fn api() -> &'static Api {
    static API: OnceLock<Api> = OnceLock::new();
    API.get_or_init(|| Api {
        get_cb_info: need("napi_get_cb_info"),
        get_value_int32: need("napi_get_value_int32"),
        create_int32: need("napi_create_int32"),
        create_uint32: need("napi_create_uint32"),
        create_string_utf8: need("napi_create_string_utf8"),
        get_value_string_utf8: need("napi_get_value_string_utf8"),
        create_function: need("napi_create_function"),
        set_named_property: need("napi_set_named_property"),
        get_version: need("napi_get_version"),
        create_object: need("napi_create_object"),
        create_date: need("napi_create_date"),
        create_promise: need("napi_create_promise"),
        resolve_deferred: need("napi_resolve_deferred"),
        create_async_work: need("napi_create_async_work"),
        queue_async_work: need("napi_queue_async_work"),
        create_tsfn: need("napi_create_threadsafe_function"),
        call_tsfn: need("napi_call_threadsafe_function"),
        release_tsfn: need("napi_release_threadsafe_function"),
    })
}

fn string(value: &str) -> Vec<u8> {
    let mut v = value.as_bytes().to_vec();
    v.push(0);
    v
}

/// `sum(a, b)`: two int32 arguments in, their sum out.
unsafe extern "C" fn sum_cb(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    let a = api();
    let mut argc: usize = 2;
    let mut args: [NapiValue; 2] = [std::ptr::null_mut(); 2];
    let st = unsafe {
        (a.get_cb_info)(
            env,
            info,
            &mut argc,
            args.as_mut_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if st != 0 || argc < 2 {
        return std::ptr::null_mut();
    }
    let (mut x, mut y) = (0i32, 0i32);
    unsafe {
        if (a.get_value_int32)(env, args[0], &mut x) != 0 {
            return std::ptr::null_mut();
        }
        if (a.get_value_int32)(env, args[1], &mut y) != 0 {
            return std::ptr::null_mut();
        }
    }
    let mut out: NapiValue = std::ptr::null_mut();
    unsafe { (a.create_int32)(env, x + y, &mut out) };
    out
}

/// `greet(name)`: a string in, a string built here and out.
unsafe extern "C" fn greet_cb(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    let a = api();
    let mut argc: usize = 1;
    let mut arg: [NapiValue; 1] = [std::ptr::null_mut(); 1];
    unsafe {
        (a.get_cb_info)(
            env,
            info,
            &mut argc,
            arg.as_mut_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if argc < 1 {
        return std::ptr::null_mut();
    }
    let mut buf = vec![0u8; 256];
    let mut n = 0usize;
    unsafe {
        if (a.get_value_string_utf8)(env, arg[0], buf.as_mut_ptr(), buf.len(), &mut n) != 0 {
            return std::ptr::null_mut();
        }
    }
    let who = String::from_utf8_lossy(&buf[..n]).into_owned();
    let text = format!("hello, {}", who);
    let mut out: NapiValue = std::ptr::null_mut();
    let c = string(&text);
    unsafe { (a.create_string_utf8)(env, c.as_ptr(), NAPI_AUTO_LENGTH, &mut out) };
    out
}

/// `shape()`: an object built here, with a nested function on it — the way an
/// addon hands back structured data.
unsafe extern "C" fn shape_cb(env: NapiEnv, _info: NapiCallbackInfo) -> NapiValue {
    let a = api();
    let mut obj: NapiValue = std::ptr::null_mut();
    unsafe { (a.create_object)(env, &mut obj) };
    let mut v: NapiValue = std::ptr::null_mut();
    unsafe { (a.create_int32)(env, 7, &mut v) };
    let k = string("seven");
    unsafe { (a.set_named_property)(env, obj, k.as_ptr(), v) };
    add_function(env, obj, "sum", sum_cb);
    obj
}

/// `later()`: a promise resolved from a `setTimeout` on the JavaScript side of
/// the boundary — the addon resolves the deferred later, which is the shape
/// every async addon uses.
unsafe extern "C" fn later_cb(env: NapiEnv, _info: NapiCallbackInfo) -> NapiValue {
    let a = api();
    let mut deferred: *mut c_void = std::ptr::null_mut();
    let mut promise: NapiValue = std::ptr::null_mut();
    unsafe { (a.create_promise)(env, &mut deferred, &mut promise) };
    // Nothing in the addon resolves it: the host's own loop has to settle it,
    // which is what makes this a test of the promise bookkeeping rather than
    // of a timer.
    let mut v: NapiValue = std::ptr::null_mut();
    unsafe { (a.create_int32)(env, 99, &mut v) };
    unsafe { (a.resolve_deferred)(env, deferred, v) };
    promise
}

/// What an async work carries across the thread boundary: the deferred to
/// settle. The execute callback must not touch V8, so it takes nothing else.
struct WorkData {
    deferred: *mut c_void,
}

unsafe extern "C" fn work_execute(_env: NapiEnv, data: *mut c_void) {
    // No V8 here, by contract: just the blocking part.
    std::thread::sleep(std::time::Duration::from_millis(5));
    let _ = data;
}

unsafe extern "C" fn work_complete(env: NapiEnv, status: NapiStatus, data: *mut c_void) {
    let a = api();
    let d = unsafe { &*(data as *const WorkData) };
    if status != 0 {
        return;
    }
    let mut v: NapiValue = std::ptr::null_mut();
    unsafe { (a.create_int32)(env, 7, &mut v) };
    unsafe { (a.resolve_deferred)(env, d.deferred, v) };
}

/// `delayed()`: a promise settled from a worker thread through async work.
unsafe extern "C" fn delayed_cb(env: NapiEnv, _info: NapiCallbackInfo) -> NapiValue {
    let a = api();
    let mut deferred: *mut c_void = std::ptr::null_mut();
    let mut promise: NapiValue = std::ptr::null_mut();
    unsafe { (a.create_promise)(env, &mut deferred, &mut promise) };
    let data = Box::into_raw(Box::new(WorkData { deferred }));
    let mut name: NapiValue = std::ptr::null_mut();
    let n = string("delayed");
    unsafe { (a.create_string_utf8)(env, n.as_ptr(), NAPI_AUTO_LENGTH, &mut name) };
    let mut work: *mut c_void = std::ptr::null_mut();
    let st = unsafe {
        (a.create_async_work)(
            env,
            std::ptr::null_mut(),
            name,
            Some(work_execute),
            Some(work_complete),
            data as *mut c_void,
            &mut work,
        )
    };
    assert_eq!(st, 0, "napi_create_async_work -> {}", st);
    let st = unsafe { (a.queue_async_work)(env, work) };
    assert_eq!(st, 0, "napi_queue_async_work -> {}", st);
    promise
}

unsafe extern "C" fn tsfn_call_js(env: NapiEnv, _cb: NapiValue, _context: *mut c_void, data: *mut c_void) {
    let a = api();
    let mut v: NapiValue = std::ptr::null_mut();
    unsafe { (a.create_int32)(env, 5, &mut v) };
    unsafe { (a.resolve_deferred)(env, data, v) };
}

/// `threaded()`: a promise settled from a thread that is not the job's, through
/// a threadsafe function — the one path N-API has for that.
unsafe extern "C" fn threaded_cb(env: NapiEnv, _info: NapiCallbackInfo) -> NapiValue {
    let a = api();
    let mut deferred: *mut c_void = std::ptr::null_mut();
    let mut promise: NapiValue = std::ptr::null_mut();
    unsafe { (a.create_promise)(env, &mut deferred, &mut promise) };
    let n = string("threaded");
    let mut name: NapiValue = std::ptr::null_mut();
    unsafe { (a.create_string_utf8)(env, n.as_ptr(), NAPI_AUTO_LENGTH, &mut name) };
    let mut tsfn: *mut c_void = std::ptr::null_mut();
    let st = unsafe {
        (a.create_tsfn)(
            env,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            name,
            0,
            1,
            std::ptr::null_mut(),
            None,
            std::ptr::null_mut(),
            Some(tsfn_call_js),
            &mut tsfn,
        )
    };
    assert_eq!(st, 0, "napi_create_threadsafe_function -> {}", st);
    let d = deferred as usize;
    let t = tsfn as usize;
    std::thread::spawn(move || {
        let a = api();
        std::thread::sleep(std::time::Duration::from_millis(5));
        unsafe { (a.call_tsfn)(t as *mut c_void, d as *mut c_void, 0) };
        unsafe { (a.release_tsfn)(t as *mut c_void, 0) };
    });
    promise
}

/// `date()`: a Date made by the host. The fixture also runs once with this
/// symbol deliberately un-implemented, so it is the call that proves a missing
/// symbol throws by name instead of answering nothing.
unsafe extern "C" fn date_cb(env: NapiEnv, _info: NapiCallbackInfo) -> NapiValue {
    let a = api();
    let mut out: NapiValue = std::ptr::null_mut();
    let st = unsafe { (a.create_date)(env, 1_700_000_000_000.0, &mut out) };
    if st != 0 {
        // A napi call that failed left the reason pending: hand it to JS rather
        // than answering a value the addon does not have.
        return std::ptr::null_mut();
    }
    out
}

fn add_function(env: NapiEnv, exports: NapiValue, name: &str, cb: unsafe extern "C" fn(NapiEnv, NapiCallbackInfo) -> NapiValue) {
    let a = api();
    let mut f: NapiValue = std::ptr::null_mut();
    let n = string(name);
    let st = unsafe { (a.create_function)(env, n.as_ptr(), NAPI_AUTO_LENGTH, Some(cb), std::ptr::null_mut(), &mut f) };
    assert_eq!(st, 0, "napi_create_function({}) -> {}", name, st);
    let st = unsafe { (a.set_named_property)(env, exports, n.as_ptr(), f) };
    assert_eq!(st, 0, "napi_set_named_property({}) -> {}", name, st);
}

/// The one entry every modern addon exports.
#[no_mangle]
pub unsafe extern "C" fn napi_register_module_v1(env: NapiEnv, exports: NapiValue) -> NapiValue {
    let a = api();
    add_function(env, exports, "sum", sum_cb);
    add_function(env, exports, "greet", greet_cb);
    add_function(env, exports, "shape", shape_cb);
    add_function(env, exports, "later", later_cb);
    add_function(env, exports, "date", date_cb);
    add_function(env, exports, "delayed", delayed_cb);
    add_function(env, exports, "threaded", threaded_cb);

    // A plain number property, read back through the same value the host made.
    let mut v: u32 = 0;
    let st = unsafe { (a.get_version)(env, &mut v) };
    assert_eq!(st, 0, "napi_get_version -> {}", st);
    let mut n: NapiValue = std::ptr::null_mut();
    unsafe { (a.create_uint32)(env, v, &mut n) };
    let key = string("napiVersion");
    unsafe { (a.set_named_property)(env, exports, key.as_ptr(), n) };

    exports
}
