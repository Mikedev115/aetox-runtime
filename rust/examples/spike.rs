//! Spike for the N-API + snapshot slice. Two questions, no product code.
//!
//! 1. Does the Windows loader accept rollup's prebuilt `.node` in a host that
//!    exports no `napi_*` symbols? The addon's import table has no `napi_*`
//!    entry at all — only `napi_register_module_v1` in its export table — so
//!    the answer should be yes and the register function must be findable by
//!    name. If the loader refuses, the whole Windows plan changes.
//! 2. Which door gives back the context a snapshot carries: `from_snapshot(0)`,
//!    `from_snapshot(1)`, or `Context::new`? The first two return None against
//!    a blob built with `set_default_context`; the third is what V8's own doc
//!    on `set_default_context` implies ("the snapshot will not contain the
//!    global proxy … a global object template to create one … provided upon
//!    deserialization").
//!
//! Every number printed here is what the plan's step 1 asks for.

use std::borrow::Cow;
use std::time::Instant;

use v8::ExternalReference;
use v8::MapFnTo;

fn cb_answer(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    rv.set(v8::Number::new(scope, 42.0).into());
}

#[cfg(target_os = "windows")]
#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(
        name: *const u16,
        file: *mut core::ffi::c_void,
        flags: u32,
    ) -> *mut core::ffi::c_void;
    fn GetProcAddress(lib: *mut core::ffi::c_void, name: *const u8) -> *mut core::ffi::c_void;
}

#[cfg(target_os = "windows")]
fn probe_addon(path: &str) {
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let t = Instant::now();
    let h = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), 0) };
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    if h.is_null() {
        println!(
            "addon: LOAD FAILED after {ms:.2} ms: {}",
            std::io::Error::last_os_error()
        );
        return;
    }
    let p = unsafe { GetProcAddress(h, b"napi_register_module_v1\0".as_ptr()) };
    if p.is_null() {
        println!("addon: loaded in {ms:.2} ms but napi_register_module_v1 is missing");
    } else {
        println!("addon: loaded in {ms:.2} ms, napi_register_module_v1 at {p:?}");
    }
}

/// Read the two values the snapshot script stored, through one of three doors.
fn read_snapshot_context(iso: &mut v8::OwnedIsolate, door: u8) -> String {
    let scope = std::pin::pin!(v8::HandleScope::new(iso));
    let scope = &mut scope.init();
    let ctx = match door {
        0 => v8::Context::from_snapshot(scope, 0, Default::default()),
        1 => v8::Context::from_snapshot(scope, 1, Default::default()),
        _ => Some(v8::Context::new(scope, Default::default())),
    };
    let Some(ctx) = ctx else {
        return "no context".to_string();
    };
    let scope = &mut v8::ContextScope::new(scope, ctx);
    let src = v8::String::new(
        scope,
        "String(globalThis.__spikeTotal) + ':' + String(globalThis.__spike && globalThis.__spike.answer())",
    )
    .unwrap();
    match v8::Script::compile(scope, src, None).map(|s| s.run(scope)) {
        Some(Some(v)) => v.to_rust_string_lossy(scope),
        _ => "<threw>".to_string(),
    }
}

fn main() {
    #[cfg(target_os = "windows")]
    probe_addon(
        r"D:\Aetox\Aetox\desktop\frontend\node_modules\@rollup\rollup-win32-x64-msvc\rollup.win32-x64-msvc.node",
    );

    let platform = v8::new_default_platform(0, false).make_shared();
    v8::V8::initialize_platform(platform);
    v8::V8::initialize();

    let refs: &'static [ExternalReference] =
        Box::leak(vec![ExternalReference { function: cb_answer.map_fn_to() }].into_boxed_slice());
    let refs_of = || Cow::Borrowed(refs);

    let t_creator = Instant::now();
    let mut creator = v8::Isolate::snapshot_creator(Some(refs_of()), None);
    println!(
        "snapshot creator isolate: {:.2} ms",
        t_creator.elapsed().as_secs_f64() * 1000.0
    );

    // set_default_context wants `&mut Isolate` while the Local needs a scope
    // over that same isolate. V8 allows it once the scope is gone, so the raw
    // pointer is the door: the scope below is dead before the call.
    let creator_ptr: *mut v8::Isolate = &mut *creator;
    let mut ctx_global: Option<v8::Global<v8::Context>> = None;
    {
        let scope = unsafe { &mut *creator_ptr };
        let scope = std::pin::pin!(v8::HandleScope::new(scope));
        let scope = &mut scope.init();
        let context = v8::Context::new(scope, Default::default());
        {
            let scope = &mut v8::ContextScope::new(scope, context);
            let obj = v8::Object::new(scope);
            let f = v8::Function::new(scope, cb_answer).unwrap();
            let key = v8::String::new(scope, "answer").unwrap();
            let _ = obj.set(scope, key.into(), f.into());
            let global = context.global(scope);
            let name = v8::String::new(scope, "__spike").unwrap();
            let _ = global.set(scope, name.into(), obj.into());
            let src = v8::String::new(
                scope,
                "globalThis.__spikeTotal = globalThis.__spike.answer() + 1;",
            )
            .unwrap();
            let script = v8::Script::compile(scope, src, None).unwrap();
            let ran = script.run(scope).is_some();
            println!("prelude-shaped script ran: {ran}");
        }
        ctx_global = Some(v8::Global::new(scope, context));
    }
    {
        let scope = unsafe { &mut *creator_ptr };
        let scope = std::pin::pin!(v8::HandleScope::new(scope));
        let scope = &mut scope.init();
        let ctx = v8::Local::new(scope, ctx_global.as_ref().unwrap());
        unsafe { (*creator_ptr).set_default_context(ctx) };
    }
    // V8 refuses to serialize a context that is still held by a persistent
    // handle: "handle not serialized: NativeContext", then a fatal check.
    // set_default_context already owns it, so the Global must go before
    // create_blob.
    drop(ctx_global);

    let t_blob = Instant::now();
    let blob = creator.create_blob(v8::FunctionCodeHandling::Clear);
    let Some(blob) = blob else {
        println!("snapshot: create_blob returned None — the mechanism does not work");
        return;
    };
    println!(
        "snapshot: {} bytes in {:.2} ms, rehashed={}",
        blob.len(),
        t_blob.elapsed().as_secs_f64() * 1000.0,
        blob.can_be_rehashed()
    );

    for door in 0..3u8 {
        let t = Instant::now();
        let params = v8::CreateParams::default()
            .snapshot_blob(blob.clone())
            .external_references(refs_of());
        let mut iso = v8::Isolate::new(params);
        let t_iso = t.elapsed().as_secs_f64() * 1000.0;
        let t_ctx = Instant::now();
        let out = read_snapshot_context(&mut iso, door);
        let label = match door {
            0 => "from_snapshot(0)",
            1 => "from_snapshot(1)",
            _ => "Context::new     ",
        };
        println!(
            "  door {label}: isolate {t_iso:.2} ms, context+read {:.2} ms, __spikeTotal:answer = {out}",
            t_ctx.elapsed().as_secs_f64() * 1000.0
        );
    }
}
