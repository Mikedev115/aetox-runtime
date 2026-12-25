//! The Node-API host: the C ABI addons are compiled against, over this
//! runtime's V8.
//!
//! Nothing here is a stub for a real capability: an addon gets a real `env`,
//! real values, and the grants the job was given. `build.rs` exports every
//! symbol `rust/napi/symbols.json` lists — the ones implemented under this
//! directory for real, and one named thrower for the rest, so an addon that
//! reaches a missing call fails with the name of the call instead of failing
//! to load.
//!
//! Two invariants decide the shape of everything below:
//!
//! - A `napi_value` is a V8 handle, so it is only valid inside the job's
//!   handle scope. N-API's own contract says a value lives until the end of the
//!   callback or its handle scope, which is a subset of the job — so a value
//!   needs no bookkeeping, and `napi_open_handle_scope` widens nothing. Deno
//!   made the same call (`ext/napi/node_api.rs`: "we intentionally do NOT
//!   create a V8 HandleScope — doing so would invalidate any napi_value
//!   handles created between open and close").
//! - Every `napi_*` call arrives from JavaScript, from an addon's own
//!   callback, or from this host inside a running job, which means a job scope
//!   is always alive; `SCOPE` carries its address for the duration of that
//!   call and nothing outlives it. The one place that is not true is a
//!   `napi_async_execute_callback`, which by contract must not touch V8 at all;
//!   there `scope()` is null and the V8-side calls answer
//!   `napi_generic_failure` instead of dereferencing nothing.
//!
//! The surface itself is split by what it is about: `values.rs` (strings,
//! numbers, bigints, dates, symbols, errors), `objects.rs` (properties,
//! classes, wraps, refs), `buffers.rs` (buffers and array views) and
//! `async_work.rs` (async work, threadsafe functions, env lifecycle).

#![allow(non_camel_case_types)]
// The names in here are the ABI's, not Rust's: `napi_env` and
// `NAPI_PENDING_EXCEPTION` are what the C header says, and renaming them would
// make the export table a translation. `dead_code` is allowed for the same
// reason plus two more: the status constants document the whole enum even when
// this host never returns one of them, and `WrapEntry::obj` / `Env::ctx` exist
// to keep a handle alive, not to be read.
#![allow(dead_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CString};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub type napi_env = *mut c_void;
pub type napi_value = *mut c_void;
pub type napi_status = i32;
pub type napi_callback_info = *mut c_void;
pub type napi_ref = *mut c_void;
pub type napi_deferred = *mut c_void;
pub type napi_callback =
    unsafe extern "C" fn(env: napi_env, info: napi_callback_info) -> napi_value;
pub type napi_finalize = unsafe extern "C" fn(napi_env, *mut c_void, *mut c_void);

// napi_status, in the order rust/napi/include/js_native_api_types.h declares it.
pub const NAPI_OK: napi_status = 0;
pub const NAPI_INVALID_ARG: napi_status = 1;
pub const NAPI_OBJECT_EXPECTED: napi_status = 2;
pub const NAPI_STRING_EXPECTED: napi_status = 3;
pub const NAPI_NAME_EXPECTED: napi_status = 4;
pub const NAPI_FUNCTION_EXPECTED: napi_status = 5;
pub const NAPI_NUMBER_EXPECTED: napi_status = 6;
pub const NAPI_BOOLEAN_EXPECTED: napi_status = 7;
pub const NAPI_ARRAY_EXPECTED: napi_status = 8;
pub const NAPI_GENERIC_FAILURE: napi_status = 9;
pub const NAPI_PENDING_EXCEPTION: napi_status = 10;
pub const NAPI_CANCELLED: napi_status = 11;
pub const NAPI_ESCAPE_CALLED_TWICE: napi_status = 12;
pub const NAPI_HANDLE_SCOPE_MISMATCH: napi_status = 13;
pub const NAPI_CALLBACK_SCOPE_MISMATCH: napi_status = 14;
pub const NAPI_QUEUE_FULL: napi_status = 15;
pub const NAPI_CLOSING: napi_status = 16;
pub const NAPI_BIGINT_EXPECTED: napi_status = 17;
pub const NAPI_DATE_EXPECTED: napi_status = 18;
pub const NAPI_ARRAYBUFFER_EXPECTED: napi_status = 19;
pub const NAPI_DETACHABLE_ARRAYBUFFER_EXPECTED: napi_status = 20;
pub const NAPI_WOULD_DEADLOCK: napi_status = 21;
pub const NAPI_NO_EXTERNAL_BUFFERS_ALLOWED: napi_status = 22;
pub const NAPI_CANNOT_RUN_JS: napi_status = 23;

/// `NAPI_AUTO_LENGTH`, the length an addon passes when it wants the C string's.
pub const NAPI_AUTO_LENGTH: usize = usize::MAX;

/// The version this host answers: Node 22 carries N-API 10, and the addons in
/// the toolchain are built against 4 through 8.
pub const NAPI_VERSION: u32 = 10;

/// One entry per function, accessor or constructor this host handed an addon.
/// The V8 function's data holds the index, so the trampoline can find the
/// addon's callback, its `data`, and the env it belongs to — the env matters
/// because a function outlives the `open()` call that created it.
pub struct FuncEntry {
    pub env: napi_env,
    pub cb: napi_callback,
    pub data: *mut c_void,
}

/// A wrapped native pointer, kept for the finalizer: `napi_wrap` may be called
/// on any object, including one whose prototype came from the addon, so there
/// is no internal field to trust.
pub struct WrapEntry {
    pub obj: v8::Global<v8::Object>,
    pub ptr: *mut c_void,
    pub fin: Option<napi_finalize>,
    pub hint: *mut c_void,
}

pub struct Env {
    pub ctx: v8::Global<v8::Context>,
    /// `node_api_get_module_file_name` hands out this pointer, so it has to
    /// stay put and stay NUL-terminated for the env's whole life.
    pub file_name: CString,
    pub instance_data: Cell<*mut c_void>,
    /// `napi_get_last_error_info`: the message and status of the last call that
    /// failed on this env, exactly as Node keeps it.
    pub last_error: Cell<(*const c_char, napi_status)>,
    /// `napi_add_env_cleanup_hook`, in registration order.
    pub cleanups: RefCell<Vec<(usize, usize)>>,
    /// Live wraps by V8 object identity hash; the finalizers run at env close.
    pub wraps: RefCell<HashMap<i32, WrapEntry>>,
    /// `napi_type_tag_object` per object, same key.
    pub tags: RefCell<HashMap<i32, (u64, u64)>>,
}

thread_local! {
    static ENV: Cell<*mut Env> = const { Cell::new(std::ptr::null_mut()) };
    static SCOPE: Cell<*mut c_void> = const { Cell::new(std::ptr::null_mut()) };
    /// `napi_module_register` runs from a static constructor during
    /// LoadLibrary, before `open` can hand it anything; the pointer waits here.
    static LEGACY: Cell<*mut c_void> = const { Cell::new(std::ptr::null_mut()) };
    static FUNCS: RefCell<Vec<FuncEntry>> = const { RefCell::new(Vec::new()) };
    /// Every env this job created, so `job_end` can free them while the isolate
    /// is still alive and run their finalizers.
    static ENVS: RefCell<Vec<*mut Env>> = const { RefCell::new(Vec::new()) };
    /// Addons this job already registered, by real path: `require` of the same
    /// `.node` twice is one registration, as Node's module cache makes it.
    static CACHED: RefCell<HashMap<PathBuf, v8::Global<v8::Value>>> =
        RefCell::new(HashMap::new());
    /// Set when a napi call leaves a JS exception pending, cleared by
    /// `napi_get_and_clear_last_exception`. V8 keeps its own pending exception
    /// but does not expose "is one pending" to embedders, so this mirrors it
    /// for the one call that has to ask (`napi_is_exception_pending`).
    static PENDING: Cell<bool> = const { Cell::new(false) };
}

/// The job scope of the call in flight. The reference is only used inside the
/// call that installed the pointer; N-API cannot hold a value past that.
unsafe fn scope<'a>() -> Option<&'a mut v8::PinScope<'static, 'static>> {
    let p = SCOPE.with(|c| c.get());
    if p.is_null() {
        None
    } else {
        Some(unsafe { &mut *(p as *mut v8::PinScope<'static, 'static>) })
    }
}

/// The job scope, or `napi_generic_failure` — the answer every V8-side call
/// gives when it is reached from a thread that has no job on it.
macro_rules! sc {
    () => {
        match unsafe { scope() } {
            Some(s) => s,
            None => return NAPI_GENERIC_FAILURE,
        }
    };
}

pub fn install_scope(scope: &mut v8::PinScope) {
    let p = scope as *mut v8::PinScope as *mut c_void;
    SCOPE.with(|c| c.set(p));
}

pub fn clear_scope() {
    SCOPE.with(|c| c.set(std::ptr::null_mut()));
}

pub fn is_pending() -> bool {
    PENDING.with(|c| c.get())
}

pub fn set_pending(v: bool) {
    PENDING.with(|c| c.set(v));
}

unsafe fn env<'a>() -> Option<&'a mut Env> {
    let p = ENV.with(|c| c.get());
    if p.is_null() {
        None
    } else {
        Some(unsafe { &mut *p })
    }
}

/// The env the addon in flight belongs to: the one whose registration or
/// callback is running, whatever the caller passed as its first argument.
pub fn current_env() -> napi_env {
    ENV.with(|c| c.get()) as napi_env
}

/// A `napi_value` is a `v8::Local` and nothing else: same pointer, one handle
/// slot in the job's scope.
#[inline]
pub unsafe fn as_value<'s>(v: napi_value) -> v8::Local<'s, v8::Value> {
    unsafe { std::mem::transmute::<*mut c_void, v8::Local<'s, v8::Value>>(v) }
}

#[inline]
pub unsafe fn as_raw(v: v8::Local<'_, v8::Value>) -> napi_value {
    unsafe { std::mem::transmute::<v8::Local<'_, v8::Value>, *mut c_void>(v) }
}

#[inline]
pub unsafe fn as_obj<'s>(v: napi_value) -> Option<v8::Local<'s, v8::Object>> {
    v8::Local::<v8::Object>::try_from(unsafe { as_value(v) }).ok()
}

pub fn bytes<'a>(ptr: *const u8, len: usize) -> Option<&'a [u8]> {
    if ptr.is_null() {
        return None;
    }
    let n = if len == NAPI_AUTO_LENGTH {
        unsafe { std::ffi::CStr::from_ptr(ptr as *const c_char) }
            .to_bytes()
            .len()
    } else {
        len
    };
    Some(unsafe { std::slice::from_raw_parts(ptr, n) })
}

pub fn text(ptr: *const u8, len: usize) -> Option<String> {
    Some(String::from_utf8_lossy(bytes(ptr, len)?).into_owned())
}

/// A NUL-terminated key, either spelling the addon may pass for a property
/// name: `utf8name` when it is given, otherwise the `name` value.
pub fn prop_key<'s>(
    scope: &v8::PinScope<'s, '_>,
    utf8name: *const u8,
    name: napi_value,
) -> Option<v8::Local<'s, v8::Name>> {
    if !utf8name.is_null() {
        let s = text(utf8name, NAPI_AUTO_LENGTH)?;
        return v8::String::new(scope, &s).map(|s| s.into());
    }
    if name.is_null() {
        return None;
    }
    v8::Local::<v8::Name>::try_from(unsafe { as_value(name) }).ok()
}

// ---- the function registry ------------------------------------------------

pub fn func_new(env: napi_env, cb: napi_callback, data: *mut c_void) -> i32 {
    FUNCS.with(|f| {
        let mut f = f.borrow_mut();
        f.push(FuncEntry { env, cb, data });
        (f.len() - 1) as i32
    })
}

pub fn func_get(id: i32) -> Option<(napi_env, napi_callback, *mut c_void)> {
    if id < 0 {
        return None;
    }
    FUNCS.with(|f| {
        let f = f.borrow();
        f.get(id as usize)
            .map(|e| (e.env, e.cb, e.data))
    })
}

// ---- loading -------------------------------------------------------------

struct Loaded {
    path: PathBuf,
    register: Option<RegisterFn>,
    /// A legacy addon's `napi_module`, captured from `napi_module_register`.
    module: Option<*mut c_void>,
    /// The library is never unloaded: Node cannot unload an addon either, and a
    /// second job that requires the same file must find the same symbols.
    _lib: &'static libloading::Library,
}

static LOADED: Mutex<Vec<Loaded>> = Mutex::new(Vec::new());

// A loaded addon is a function pointer and a raw `napi_module` pointer, and
// the table is only ever touched under the mutex above.
unsafe impl Send for Loaded {}

/// Load the library if this process has not already, and answer its entry
/// points. `register` is called once per env, not once per load: an addon's
/// registration builds its exports object in the job's context, and a later job
/// has a different one.
type RegisterFn = unsafe extern "C" fn(napi_env, napi_value) -> napi_value;
/// What a loaded addon offers: the modern entry point, or a legacy module.
type EntryPoints = (Option<RegisterFn>, Option<*mut c_void>);

/// As node loads one: the DLLs an addon needs are looked for beside the addon
/// too, not only beside this program. sharp keeps its libvips there.
#[cfg(windows)]
unsafe fn load(path: &Path) -> Result<libloading::Library, libloading::Error> {
    use libloading::os::windows::{Library, LOAD_WITH_ALTERED_SEARCH_PATH};
    // The search takes no `\\?\` path.
    let s = path.to_string_lossy();
    let plain = s.strip_prefix(r"\\?\").filter(|p| !p.starts_with("UNC")).unwrap_or(&s);
    unsafe { Library::load_with_flags(plain, LOAD_WITH_ALTERED_SEARCH_PATH) }.map(Into::into)
}

#[cfg(not(windows))]
unsafe fn load(path: &Path) -> Result<libloading::Library, libloading::Error> {
    unsafe { libloading::Library::new(path) }
}

fn entry_points(path: &Path) -> Result<EntryPoints, String> {
    {
        let libs = LOADED
            .lock()
            .map_err(|_| "napi: library table poisoned".to_string())?;
        if let Some(l) = libs.iter().find(|l| l.path == path) {
            return Ok((l.register, l.module));
        }
    }
    LEGACY.with(|c| c.set(std::ptr::null_mut()));
    let lib: &'static libloading::Library = Box::leak(Box::new(unsafe {
        load(path).map_err(|e| format!("{}: {}", path.display(), e))?
    }));
    let legacy = LEGACY.with(|c| c.get());
    let register = unsafe {
        lib.get::<unsafe extern "C" fn(napi_env, napi_value) -> napi_value>(
            b"napi_register_module_v1\0",
        )
    }
    .ok()
    .map(|f| *f);
    if register.is_none() && legacy.is_null() {
        return Err(format!(
            "{}: neither napi_register_module_v1 nor napi_module_register is present",
            path.display()
        ));
    }
    let mut libs = LOADED
        .lock()
        .map_err(|_| "napi: library table poisoned".to_string())?;
    libs.push(Loaded {
        path: path.to_path_buf(),
        register,
        module: if legacy.is_null() { None } else { Some(legacy) },
        _lib: lib,
    });
    Ok((register, if legacy.is_null() { None } else { Some(legacy) }))
}

/// The exports object the addon's registration produced. The caller is inside
/// a job scope; every value the addon creates lives in that scope.
pub fn open<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    path: &Path,
) -> Result<v8::Local<'s, v8::Value>, String> {
    let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if let Some(cached) = CACHED.with(|c| c.borrow().get(&abs).cloned()) {
        return Ok(v8::Local::new(scope, cached));
    }
    let (register, module) = entry_points(&abs)?;

    let exports = v8::Object::new(scope);
    let raw_exports = unsafe { as_raw(exports.into()) };
    let file_name = CString::new(abs.display().to_string())
        .map_err(|_| "napi: addon path contains a NUL".to_string())?;
    let env_ptr = Box::into_raw(Box::new(Env {
        ctx: v8::Global::new(scope, scope.get_current_context()),
        file_name,
        instance_data: Cell::new(std::ptr::null_mut()),
        last_error: Cell::new((std::ptr::null(), NAPI_OK)),
        cleanups: RefCell::new(Vec::new()),
        wraps: RefCell::new(HashMap::new()),
        tags: RefCell::new(HashMap::new()),
    }));
    ENVS.with(|e| e.borrow_mut().push(env_ptr));

    let prev_env = ENV.with(|c| c.replace(env_ptr));
    install_scope(scope);
    set_pending(false);
    let out = unsafe {
        match register {
            Some(f) => f(env_ptr as napi_env, raw_exports),
            None => match module {
                // A legacy module is `{ int version; unsigned flags; const
                // char* filename; napi_addon_register_func fn; ... }`; the
                // register function is the fourth member.
                Some(m) => {
                    let func: *const c_void = *(m as *const *const c_void).add(3);
                    if func.is_null() {
                        raw_exports
                    } else {
                        let f: unsafe extern "C" fn(napi_env, napi_value) -> napi_value =
                            std::mem::transmute(func);
                        f(env_ptr as napi_env, raw_exports)
                    }
                }
                None => raw_exports,
            },
        }
    };
    clear_scope();
    ENV.with(|c| c.set(prev_env));

    let value: v8::Local<v8::Value> = if out.is_null() {
        exports.into()
    } else {
        unsafe { as_value(out) }
    };
    CACHED.with(|c| {
        c.borrow_mut()
            .insert(abs, v8::Global::new(scope, value));
    });
    Ok(value)
}

// ---- the surface ---------------------------------------------------------

/// What an unimplemented symbol does: throw a JS error that names the call, so
/// the addon's own catch block reports `napi: napi_define_class is not
/// implemented by aetox-rt yet` instead of a silent `null`.
pub fn unimplemented(name: &str) -> napi_status {
    match unsafe { scope() } {
        Some(scope) => {
            let msg = format!("napi: {} is not implemented by aetox-rt yet", name);
            crate::host::throw_code(scope, "native:not-implemented", &msg);
            set_pending(true);
            NAPI_PENDING_EXCEPTION
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

/// The one trampoline every addon function comes through. V8 calls it with the
/// job scope; the addon's callback gets the arguments N-API promises it.
fn trampoline(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = a.data().int32_value(scope).unwrap_or(-1);
    let Some((env_ptr, cb, data)) = func_get(id) else {
        return;
    };
    let argc = a.length() as usize;
    let mut args = Vec::with_capacity(argc);
    for i in 0..argc {
        args.push(unsafe { as_raw(a.get(i as i32)) });
    }
    let new_target = a.new_target();
    let mut info = CallbackInfo {
        args,
        this: unsafe { as_raw(a.this().into()) },
        data,
        new_target: if new_target.is_undefined() {
            std::ptr::null_mut()
        } else {
            unsafe { as_raw(new_target) }
        },
    };
    let prev_env = ENV.with(|c| c.replace(env_ptr as *mut Env));
    let prev_scope = SCOPE.with(|c| c.get());
    install_scope(scope);
    set_pending(false);
    let out = unsafe { cb(env_ptr, &mut info as *mut CallbackInfo as napi_callback_info) };
    // V8 owns whatever the addon threw from the moment this returns, and the
    // JavaScript caller's try/catch decides what becomes of it. Leaving the flag
    // set made an error the caller had caught fail the whole job at the next
    // async drain — the failure fixtures/napi/rollup-native-probe.mjs ended on.
    // A throw nobody catches is not lost: V8 propagates it out of this call and
    // the host reports it from `evaluate`.
    set_pending(false);
    SCOPE.with(|c| c.set(prev_scope));
    ENV.with(|c| c.set(prev_env));
    if !out.is_null() {
        rv.set(unsafe { as_value(out) });
    }
}

pub struct CallbackInfo {
    pub args: Vec<napi_value>,
    pub this: napi_value,
    pub data: *mut c_void,
    /// The constructor a `new` call went through, or null: method calls have no
    /// new target and `napi_get_new_target` answers null for them.
    pub new_target: napi_value,
}

/// The constructor of a class `napi_define_class` built: V8 has already made
/// the instance and put the addon's prototype on it, so the addon's
/// constructor is called with that object as `this`, and an object it returns
/// replaces the instance — the same rule as a JS constructor.
fn class_trampoline(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = a.data().int32_value(scope).unwrap_or(-1);
    let Some((env_ptr, cb, data)) = func_get(id) else {
        return;
    };
    let argc = a.length() as usize;
    let mut args = Vec::with_capacity(argc);
    for i in 0..argc {
        args.push(unsafe { as_raw(a.get(i as i32)) });
    }
    let new_target = a.new_target();
    let this = a.this();
    let mut info = CallbackInfo {
        args,
        this: unsafe { as_raw(this.into()) },
        data,
        new_target: if new_target.is_undefined() {
            std::ptr::null_mut()
        } else {
            unsafe { as_raw(new_target) }
        },
    };
    let prev_env = ENV.with(|c| c.replace(env_ptr as *mut Env));
    let prev_scope = SCOPE.with(|c| c.get());
    install_scope(scope);
    set_pending(false);
    let out = unsafe { cb(env_ptr, &mut info as *mut CallbackInfo as napi_callback_info) };
    // V8 owns whatever the addon threw from the moment this returns, and the
    // JavaScript caller's try/catch decides what becomes of it. Leaving the flag
    // set made an error the caller had caught fail the whole job at the next
    // async drain — the failure fixtures/napi/rollup-native-probe.mjs ended on.
    // A throw nobody catches is not lost: V8 propagates it out of this call and
    // the host reports it from `evaluate`.
    set_pending(false);
    SCOPE.with(|c| c.set(prev_scope));
    ENV.with(|c| c.set(prev_env));
    if !out.is_null() {
        let v = unsafe { as_value(out) };
        if v.is_object() {
            rv.set(v);
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_version(_env: napi_env, result: *mut u32) -> napi_status {
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = NAPI_VERSION };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_cb_info(
    _env: napi_env,
    info: napi_callback_info,
    argc: *mut usize,
    argv: *mut napi_value,
    this_arg: *mut napi_value,
    data: *mut *mut c_void,
) -> napi_status {
    if info.is_null() {
        return NAPI_INVALID_ARG;
    }
    let info = unsafe { &*(info as *const CallbackInfo) };
    if !argc.is_null() {
        // In/out: the caller says how many slots `argv` has, and N-API answers
        // how many arguments there really were. The slots the caller asked for
        // and did not get are filled with `undefined`, exactly as Node's
        // `CallbackInfo::Args` does — an addon that reads a fixed-size array
        // then sees `undefined`, never a null handle it cannot convert.
        let want = unsafe { *argc };
        let have = info.args.len();
        if !argv.is_null() {
            let scope = match unsafe { scope() } {
                Some(s) => s,
                None => return NAPI_GENERIC_FAILURE,
            };
            let undef = unsafe { as_raw(v8::undefined(scope).into()) };
            for i in 0..want {
                let v = info.args.get(i).copied().unwrap_or(undef);
                unsafe { *argv.add(i) = v };
            }
        }
        unsafe { *argc = have };
    }
    if !this_arg.is_null() {
        unsafe { *this_arg = info.this };
    }
    if !data.is_null() {
        unsafe { *data = info.data };
    }
    NAPI_OK
}

/// The deprecated registration path: the module waits in `LEGACY` while
/// `open` looks for `napi_register_module_v1`. It runs from a static
/// constructor during `LoadLibrary`, so there is nothing else it can do.
#[no_mangle]
pub unsafe extern "C" fn napi_module_register(module: *mut c_void) {
    LEGACY.with(|c| c.set(module));
}

// ---- handle scopes -------------------------------------------------------
//
// N-API's contract for a handle scope is that the values inside it die when it
// closes — and never before. This host's job scope outlives every callback and
// every addon, so it is strictly wider: a value made inside an addon's handle
// scope lives to the end of the job, which no correct addon can tell apart from
// the promise it was given. Widening is free; narrowing would not be. Deno made
// the same call in `ext/napi/node_api.rs` ("we intentionally do NOT create a
// V8 HandleScope"), for the same reason.

#[no_mangle]
pub unsafe extern "C" fn napi_open_handle_scope(
    env: napi_env,
    result: *mut *mut c_void,
) -> napi_status {
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    // A no-op scope: the token is the env, which the addon only hands back.
    unsafe { *result = env };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_close_handle_scope(
    _env: napi_env,
    _scope: *mut c_void,
) -> napi_status {
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_open_escapable_handle_scope(
    env: napi_env,
    result: *mut *mut c_void,
) -> napi_status {
    unsafe { napi_open_handle_scope(env, result) }
}

#[no_mangle]
pub unsafe extern "C" fn napi_escape_handle(
    _env: napi_env,
    _scope: *mut c_void,
    escapee: napi_value,
    result: *mut napi_value,
) -> napi_status {
    if result.is_null() || escapee.is_null() {
        return NAPI_INVALID_ARG;
    }
    // The value is already in the job scope, so escaping is the identity —
    // there is no inner scope for it to be lifted out of.
    unsafe { *result = escapee };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_close_escapable_handle_scope(
    _env: napi_env,
    _scope: *mut c_void,
) -> napi_status {
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_open_callback_scope(
    env: napi_env,
    _resource: napi_value,
    _ctx: *mut c_void,
    result: *mut *mut c_void,
) -> napi_status {
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = env };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_close_callback_scope(
    _env: napi_env,
    _scope: *mut c_void,
) -> napi_status {
    NAPI_OK
}

/// Job end: nothing an addon owns may outlive the isolate it was built in.
/// Pending async work is cancelled by name, the envs are freed while V8 is
/// still alive (so their finalizers can run and their globals can drop), and
/// the per-job caches go with them.
pub fn job_end() -> usize {
    let cancelled = async_work::cancel_all();
    CACHED.with(|c| c.borrow_mut().clear());
    FUNCS.with(|f| f.borrow_mut().clear());
    let envs: Vec<*mut Env> = ENVS.with(|e| std::mem::take(&mut *e.borrow_mut()));
    for p in envs {
        let env = unsafe { Box::from_raw(p) };
        let prev = ENV.with(|c| c.replace(p));
        // Cleanup hooks, most recent first — Node runs them in reverse
        // registration order, and a hook may look at env state.
        let hooks: Vec<(usize, usize)> = std::mem::take(&mut *env.cleanups.borrow_mut());
        for (hook, arg) in hooks.into_iter().rev() {
            if hook != 0 {
                let f: unsafe extern "C" fn(*mut c_void) = unsafe { std::mem::transmute(hook) };
                unsafe { f(arg as *mut c_void) };
            }
        }
        values::run_externals(p as napi_env);
        let wraps = std::mem::take(&mut *env.wraps.borrow_mut());
        for (_, w) in wraps {
            if let Some(f) = w.fin {
                unsafe { f(p as napi_env, w.ptr, w.hint) };
            }
        }
        ENV.with(|c| c.set(prev));
        drop(env);
    }
    cancelled
}

pub mod async_work;
mod buffers;
mod objects;
mod values;

include!(concat!(env!("OUT_DIR"), "/napi_stubs.rs"));
