//! The startup snapshot's three numbers, over the real prelude.
//!
//!   cargo +stable-x86_64-pc-windows-msvc run --release --example snap-prelude
//!
//! (a) building the blob from `js/prelude.js` + `js/node/*.js` — exactly the
//!     text `host::PRELUDE` embeds (`include_str!`, same `"\n;\n"` join, list in
//!     `src/nodecompat.rs`);
//! (b) `Context::new` on an isolate restored from that blob, which is what a job
//!     pays instead of compiling and running the prelude;
//! (c) the prelude compiled and run once in a fresh isolate, the way
//!     `module::run_prelude` does it today.
//!
//! `snapshot.rs` is compiled straight into this example (`#[path]`): `main.rs`
//! does not know it yet, and this build is what proves it compiles and works.
//! The bridge is that file's inert one — every name the host installs, answering
//! nothing except the versions and the platform, which the prelude reads while it
//! loads. `native::install_bridge` takes its place when the host wires this up;
//! the shape of the work is the same.

#[path = "../src/snapshot.rs"]
mod snapshot;

use std::time::Instant;

#[path = "../src/nodecompat.rs"]
mod nodecompat;

/// The prelude as `host.rs` builds it: one script, one separator. The list of
/// files and their order is the crate's own (`src/nodecompat.rs`), so this
/// example measures exactly the text the host embeds.
fn prelude() -> &'static v8::OneByteConst {
    let text: &'static str = nodecompat::ascii_js(nodecompat::PRELUDE).leak();
    // SAFETY: `ascii_js` answers ASCII.
    Box::leak(Box::new(unsafe { v8::String::create_external_onebyte_const_unchecked(text.as_bytes()) }))
}

fn ms(d: std::time::Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// What the context carries, read from inside it: the prelude's own globals, so
/// a context that merely exists cannot pass for the one the blob holds.
fn probe(scope: &mut v8::PinScope) -> String {
    let src = v8::String::new(
        scope,
        "['Buffer=' + typeof Buffer,\
          'versions=' + (typeof process === 'object' && process.versions ? process.versions.node : '<none>'),\
          'builtins=' + typeof globalThis.__aetoxBuiltins,\
          'osEOL=' + JSON.stringify(globalThis.__aetoxBuiltins.os.EOL),\
          'reset=' + typeof globalThis.__aetoxResetJob].join(' ')",
    )
    .unwrap();
    match v8::Script::compile(scope, src, None).map(|s| s.run(scope)) {
        Some(Some(v)) => v.to_rust_string_lossy(scope),
        _ => "<threw>".to_string(),
    }
}

fn main() {
    println!("prelude source: {} bytes", prelude().len());

    let platform = v8::new_default_platform(0, false).make_shared();
    v8::V8::initialize_platform(platform);
    v8::V8::initialize();

    // ---------------------------------------------------------------- (a) blob
    let t = Instant::now();
    let blob = snapshot::create(prelude());
    let create_ms = ms(t.elapsed());
    let Some(blob) = blob else {
        println!("(a) create: create_blob returned None — there is no snapshot to measure");
        return;
    };
    println!(
        "(a) create (creator + context + prelude + create_blob): {create_ms:.2} ms, blob {} bytes",
        blob.len()
    );

    // ------------------------------------------------------- (b) restore + ctx
    let refs = snapshot::stub_refs();
    let t = Instant::now();
    let mut iso = snapshot::isolate(&blob, refs);
    let iso_ms = ms(t.elapsed());
    let (ctx_ms, seen) = {
        let scope = std::pin::pin!(v8::HandleScope::new(&mut iso));
        let scope = &mut scope.init();
        let t_ctx = Instant::now();
        let ctx = v8::Context::new(scope, Default::default());
        let ctx_ms = ms(t_ctx.elapsed());
        let scope = &mut v8::ContextScope::new(scope, ctx);
        (ctx_ms, probe(&mut *scope))
    };
    println!("(b) isolate from blob: {iso_ms:.2} ms, Context::new: {ctx_ms:.2} ms");
    println!("    restored context holds: {seen}");
    drop(iso);

    // The door a host that runs jobs on several threads needs: the blob kept as
    // bytes (Send + Sync) and a borrow per isolate, with the job's heap bounds.
    let as_bytes: &'static [u8] = Box::leak(snapshot::bytes(&blob).into_boxed_slice());
    let mut shared = snapshot::isolate_bytes(as_bytes, snapshot::stub_refs(), 8 << 20, 64 << 20);
    let again = {
        let scope = std::pin::pin!(v8::HandleScope::new(&mut shared));
        let scope = &mut scope.init();
        let ctx = v8::Context::new(scope, Default::default());
        let scope = &mut v8::ContextScope::new(scope, ctx);
        probe(&mut *scope)
    };
    println!(
        "    from {} bytes shared across threads (+ heap bounds): same context: {}",
        as_bytes.len(),
        again == seen
    );
    drop(shared);

    // ------------------------------------------------ (c) no snapshot, one run
    let t = Instant::now();
    let mut plain = v8::Isolate::new(v8::CreateParams::default());
    let plain_iso_ms = ms(t.elapsed());
    let t = Instant::now();
    let scope = std::pin::pin!(v8::HandleScope::new(&mut plain));
    let scope = &mut scope.init();
    let ctx = v8::Context::new(scope, Default::default());
    let plain_ctx_ms = ms(t.elapsed());
    let scope = &mut v8::ContextScope::new(scope, ctx);
    snapshot::install_stub_bridge(&mut *scope, ctx);

    // `module::run_prelude`'s path: an unbound script with a ScriptOrigin, bound
    // to the context and run.
    let src = v8::String::new_from_onebyte_const(scope, prelude()).unwrap();
    let name = v8::String::new(scope, "<aetox:prelude>").unwrap();
    let origin = v8::ScriptOrigin::new(
        scope, name.into(), 0, 0, false, 0, None, false, false, false, None,
    );
    let mut source_ = v8::script_compiler::Source::new(src, Some(&origin));
    let t = Instant::now();
    let (compile_ms, run_ms, ran) = {
        v8::tc_scope!(let tc, scope);
        match v8::script_compiler::compile_unbound_script(
            tc,
            &mut source_,
            v8::script_compiler::CompileOptions::NoCompileOptions,
            v8::script_compiler::NoCacheReason::NoReason,
        ) {
            Some(unbound) => {
                let compile_ms = ms(t.elapsed());
                let script = unbound.bind_to_current_context(tc);
                let t_run = Instant::now();
                let ran = script.run(tc).is_some();
                let run_ms = ms(t_run.elapsed());
                if !ran {
                    if let Some(e) = tc.exception() {
                        println!("    prelude threw: {}", e.to_rust_string_lossy(tc));
                    }
                }
                (compile_ms, run_ms, ran)
            }
            None => {
                if let Some(e) = tc.exception() {
                    println!("    prelude did not compile: {}", e.to_rust_string_lossy(tc));
                }
                (ms(t.elapsed()), 0.0, false)
            }
        }
    };
    println!(
        "(c) no snapshot: isolate {plain_iso_ms:.2} ms + Context::new {plain_ctx_ms:.2} ms + \
         compile {compile_ms:.2} ms + run {run_ms:.2} ms = {:.2} ms (prelude ran: {ran})",
        plain_iso_ms + plain_ctx_ms + compile_ms + run_ms
    );
}
