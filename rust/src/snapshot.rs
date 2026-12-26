//! The startup snapshot: the prelude, built once and restored into every job.
//!
//! Wired into the host. `host::snapshot_bytes` builds the blob once per process
//! with `create_with(host::PRELUDE, native::external_references(),
//! native::install_bridge)` and memoises it in a `OnceCell`; `host::run_job`
//! takes it from the second job of a process onwards (`jobs >= 2`), and on every
//! job when the binary carries the `embedded-snapshot` feature, where the blob
//! is compiled in from `rust/assets/prelude.snapshot`. The job's isolate is then
//! `isolate_bytes(&blob, native::external_references(), heap_init)` and its
//! context comes back from `v8::Context::new` on that isolate, so no later job
//! runs `module::run_prelude` again: 1.8-2.1 ms per job against 4.6-5.7 ms with
//! the prelude run from source (docs/reports/2026-12-08-prelude-snapshot.md).
//! `AETOX_NO_SNAPSHOT` in the environment makes `snapshot_bytes` return `None`
//! and puts every job back on the prelude-from-source path — that is the A/B the
//! budget line is measured with, on the same binary.
//!
//! `verify/build-windows.ps1` is what puts the blob inside the binary: it builds
//! once, runs `aetox-rt --make-snapshot rust/assets/prelude.snapshot` (whose
//! `create_with` call in `main.rs` writes it), then builds again with
//! `--features embedded-snapshot`, and `host.rs` embeds that file through
//! `include_bytes!`. The feature-less build leaves job 1 on the old path on
//! purpose, because a one-file run must not pay the ~26 ms the blob costs to
//! build; the feature build starts even job 1 from it.
//!
//! `native::install_bridge` is the `setup` because the functions the prelude
//! holds are carried in the blob, and a callback that travels that way must be
//! listed in the `ExternalReference` table given to both sides — the same table
//! `create_with` takes and `isolate_bytes` is handed.
//!
//! The `dead_code` allowance at the top now covers the pieces the host does not
//! call: the inert bridge `create` installs, whose only caller is
//! `rust/examples/snap-prelude.rs`, a file that compiles this module directly.
//!
//! Everything here rests on what `docs/reports/2026-12-07-napi-snapshot-spike.md`
//! measured, and each line is that trap written down:
//!
//! - `Isolate::snapshot_creator(Some(refs), None)` makes the creator isolate.
//! - A live `v8::Global<Context>` at `create_blob` is fatal ("handle not
//!   serialized: NativeContext"), so it is dropped first; `set_default_context`
//!   already keeps the context alive.
//! - `add_context` alone fails `create_blob`
//!   (`contexts_[kDefaultContextIndex].handle_location != nullptr`);
//!   `set_default_context` is what fills that slot.
//! - The restored default context comes back from `v8::Context::new` on an
//!   isolate built with `CreateParams::snapshot_blob`; `Context::from_snapshot`
//!   returns `None` for a `set_default_context` blob (it is for extra contexts).
//! - The same `ExternalReference` table must be given at create and at restore.
//!
//! The bridge itself is the caller's. `create` installs the inert one below so
//! the prelude can load on its own; a real host passes its own through
//! `create_with`, and the prelude then asks for the same functions it always did.
#![allow(dead_code)]

use std::borrow::Cow;

use v8::MapFnTo;

/// The one machine fact the prelude still reads while it loads (`process.versions`
/// is the same in every job), so the inert bridge has to answer it: an undefined
/// here would make `JSON.parse` throw on the prelude's first line.
fn cb_versions_stub(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let v8v = v8::V8::get_version();
    let s = format!(
        "{{\"node\":\"22.22.1\",\"aetox\":\"0.1.0\",\"v8\":\"{}\"}}",
        v8v
    );
    if let Some(v) = v8::String::new(scope, &s) {
        rv.set(v.into());
    }
}

/// Node names the platform win32 on Windows; a runtime that answers "windows"
/// would make every `process.platform === 'win32'` check in the wild fail.
#[cfg(windows)]
const PLATFORM: &str = "win32";
#[cfg(not(windows))]
const PLATFORM: &str = "linux";

fn cb_platform_stub(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    if let Some(v) = v8::String::new(scope, PLATFORM) {
        rv.set(v.into());
    }
}

/// Every other name: the prelude defines what it needs and asks the bridge only
/// when a job uses it, so an inert answer is enough to build a context shape.
fn cb_undefined_stub(
    scope: &mut v8::PinScope,
    _a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    rv.set(v8::undefined(scope).into());
}

/// The names `native::install_bridge` puts on `globalThis.__aetox`
/// (`rust/src/native.rs`), repeated here because this file may not depend on it.
/// Only the three with their own answer differ; the rest get the inert one, so
/// the snapshot this file builds on its own has the same shape as the host's.
const BRIDGE_NAMES: &[&str] = &[
    "print",
    "eprint",
    "now",
    "perf",
    "rand",
    "randBytes",
    "heap",
    "exit",
    "argvJson",
    "envKeys",
    "envGet",
    "cwd",
    "platform",
    "versionsJson",
    "readFile",
    "writeFile",
    "appendFile",
    "exists",
    "readdir",
    "stat",
    "mkdir",
    "rm",
    "rename",
    "timerAdd",
    "timerClear",
    "timerRef",
    "modulesReset",
    "fsOp",
    "contextGet",
    "contextSet",
    "setTimeZone",
    "encodingName",
    "decodeText",
    "valueKinds",
    "promiseDetails",
    "proxyDetails",
    "previewEntries",
    "constructorName",
    "ownNonIndex",
    "utf8Encode",
    "utf8Length",
    "latin1Encode",
    "latin1Decode",
    "bytesFind",
    "bytesCompare",
    "urlParse",
    "urlSet",
    "urlDomain",
    "fetch",
    "osInfo",
    "netConnect",
    "netConnectTls",
    "netListenTls",
    "spawnProcess",
    "spawnProcessSync",
    "killProcess",
    "netWrite",
    "netEnd",
    "netDestroy",
    "netListen",
    "netClose",
    "netLookup",
    "netLookupSync",
    "makeRequire",
    "cjsExports",
];

/// The external reference table the inert bridge needs: one entry per distinct
/// callback, in this order, at create and at restore alike. A fresh vector is
/// cheap and what V8 matches is the callbacks it holds, not the slice it arrived
/// in, so the same table can be built on both sides.
pub fn stub_refs() -> Vec<v8::ExternalReference> {
    vec![
        v8::ExternalReference {
            function: cb_versions_stub.map_fn_to(),
        },
        v8::ExternalReference {
            function: cb_platform_stub.map_fn_to(),
        },
        v8::ExternalReference {
            function: cb_undefined_stub.map_fn_to(),
        },
    ]
}

fn put(
    scope: &mut v8::PinScope,
    obj: v8::Local<v8::Object>,
    name: &str,
    f: impl MapFnTo<v8::FunctionCallback>,
) {
    let Some(func) = v8::Function::new(scope, f) else {
        return;
    };
    if let Some(k) = v8::String::new(scope, name) {
        let _ = obj.set(scope, k.into(), func.into());
    }
}

/// `globalThis.__aetox` with every name the host installs, answering nothing.
/// Enough for the prelude to load: it reads nothing from the bridge while it
/// loads except the versions.
pub fn install_stub_bridge(scope: &mut v8::PinScope, ctx: v8::Local<v8::Context>) {
    let global = ctx.global(scope);
    let obj = v8::Object::new(scope);
    for name in BRIDGE_NAMES {
        match *name {
            "versionsJson" => put(scope, obj, name, cb_versions_stub),
            "platform" => put(scope, obj, name, cb_platform_stub),
            _ => put(scope, obj, name, cb_undefined_stub),
        }
    }
    if let Some(k) = v8::String::new(scope, "__aetox") {
        let _ = global.set(scope, k.into(), obj.into());
    }
}

/// Build the blob: a creator isolate, a default context the prelude runs in, and
/// the context left to `set_default_context` alone.
///
/// V8 must already be initialized (`V8::initialize_platform` + `V8::initialize`),
/// and the caller keeps the blob for the life of the process.
pub fn create(prelude: &'static v8::OneByteConst) -> Option<v8::StartupData> {
    create_with(prelude, stub_refs(), install_stub_bridge)
}

/// `create` with the real bridge: `setup` is `native::install_bridge`, and `refs`
/// must be the reference table that names its callbacks — the same table is
/// needed again at `isolate`.
pub fn create_with(
    prelude: &'static v8::OneByteConst,
    refs: impl Into<Cow<'static, [v8::ExternalReference]>>,
    setup: impl FnOnce(&mut v8::PinScope, v8::Local<v8::Context>),
) -> Option<v8::StartupData> {
    let refs = refs.into();
    let mut creator = v8::Isolate::snapshot_creator(Some(refs), None);

    // set_default_context wants `&mut Isolate` while the context needs a scope
    // over that same isolate; V8 allows it once the scope is gone, so the raw
    // pointer is the door (the spike's recipe).
    let creator_ptr: *mut v8::Isolate = &mut *creator;
    let ctx_global: v8::Global<v8::Context>;
    {
        let scope = unsafe { &mut *creator_ptr };
        let scope = std::pin::pin!(v8::HandleScope::new(scope));
        let scope = &mut scope.init();
        let context = v8::Context::new(scope, Default::default());
        {
            let scope = &mut v8::ContextScope::new(scope, context);
            setup(&mut *scope, context);
            let src = v8::String::new_from_onebyte_const(scope, prelude)?;
            let name = v8::String::new(scope, "<aetox:prelude>")?;
            let origin = v8::ScriptOrigin::new(
                scope, name.into(), 0, 0, false, 0, None, false, false, false, None,
            );
            let script = v8::Script::compile(scope, src, Some(&origin))?;
            script.run(scope)?;
            // The blob is only worth keeping when the prelude can be told a new
            // job started. argv, env and the clock are read through the bridge,
            // and a prelude that captured them at load would hand job 2's values
            // to job 3 through this blob. No hook, no snapshot: every job then
            // compiles the prelude itself, which is what the runtime did before.
            if !has_reset_hook(&mut *scope) {
                return None;
            }
        }
        ctx_global = v8::Global::new(scope, context);
    }
    {
        let scope = unsafe { &mut *creator_ptr };
        let scope = std::pin::pin!(v8::HandleScope::new(scope));
        let scope = &mut scope.init();
        let ctx = v8::Local::new(scope, &ctx_global);
        unsafe { (*creator_ptr).set_default_context(ctx) };
    }
    // A second context in the same blob: the bare realm `vm.createContext` hands
    // out. Each vm realm used to come from `Context::new`, which on an isolate
    // restored from this blob is the *default* context — the prelude's, with
    // `process`, `Buffer`, `__aetox` and every table it installs copied into
    // every realm (measured: 610 KB per realm against node's 250 KB, and a
    // jsdom window that saw 536 globals against node's 488).
    //
    // Creating it here, before the blob, costs ~250 KB of snapshot bytes once
    // per process and saves that copy per realm.
    {
        let scope = unsafe { &mut *creator_ptr };
        let scope = std::pin::pin!(v8::HandleScope::new(scope));
        let scope = &mut scope.init();
        let bare = v8::Context::new(scope, Default::default());
        unsafe { (*creator_ptr).add_context(bare) };
    }
    // The trap: a persistent handle of the context alive at create_blob is
    // "handle not serialized: NativeContext", then a fatal check.
    drop(ctx_global);

    creator.create_blob(v8::FunctionCodeHandling::Clear)
}

fn has_reset_hook(scope: &mut v8::PinScope) -> bool {
    let global = scope.get_current_context().global(scope);
    let Some(name) = v8::String::new(scope, "__aetoxResetJob") else {
        return false;
    };
    global
        .get(scope, name.into())
        .map(|v| v.is_function())
        .unwrap_or(false)
}

fn build(
    blob: v8::StartupData,
    refs: Cow<'static, [v8::ExternalReference]>,
    limits: Option<(usize, usize)>,
) -> v8::OwnedIsolate {
    let mut params = v8::CreateParams::default()
        .snapshot_blob(blob)
        .external_references(refs);
    if let Some((init, max)) = limits {
        params = params.heap_limits(init, max);
    }
    v8::Isolate::new(params)
}

/// An isolate that restores `blob`. `refs` must be the table the blob was built
/// with; a different one is a V8 fatal, not an error code.
pub fn isolate(
    blob: &v8::StartupData,
    refs: impl Into<Cow<'static, [v8::ExternalReference]>>,
) -> v8::OwnedIsolate {
    build(blob.clone(), refs.into(), None)
}

/// `isolate` with the heap bounds `host::run_job` gives a job
/// (`spec.limits`: the maximum, and an eighth of it as the initial size).
pub fn isolate_limited(
    blob: &v8::StartupData,
    refs: impl Into<Cow<'static, [v8::ExternalReference]>>,
    heap_init: usize,
    heap_max: usize,
) -> v8::OwnedIsolate {
    build(blob.clone(), refs.into(), Some((heap_init, heap_max)))
}

/// The blob as bytes, which is what a process running jobs on several threads
/// has to keep: `v8::StartupData` holds a raw pointer and is neither `Send` nor
/// `Sync`, while `StartupData: From<&'static [u8]>` borrows without copying.
pub fn bytes(blob: &v8::StartupData) -> Vec<u8> {
    // StartupData derefs to [u8].
    blob.to_vec()
}

/// `isolate_limited` from a static byte slice — `SNAPSHOT.get()` on a
/// `OnceLock<Vec<u8>>` — so one blob serves every job thread.
pub fn isolate_bytes(
    bytes: &'static [u8],
    refs: impl Into<Cow<'static, [v8::ExternalReference]>>,
    heap_init: usize,
    heap_max: usize,
) -> v8::OwnedIsolate {
    build(
        v8::StartupData::from(bytes),
        refs.into(),
        Some((heap_init, heap_max)),
    )
}
