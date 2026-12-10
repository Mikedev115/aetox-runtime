//! Module graph, TS strip at load time, and the event loop.

use crate::host::*;
use crate::loader::{self, Resolved};
use crate::proto::JobSpec;
use crate::transform;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The program a `compile`d executable carries: the path it is run under and
/// the bundled source compiled instead of the file. The path is inside the
/// entry's own directory, so every relative import still resolves there, and
/// the file at it need not exist — which is the feature: the executable runs
/// with no source beside it.
static VIRTUAL_ENTRY: OnceLock<(PathBuf, String)> = OnceLock::new();

pub fn set_virtual_entry(path: PathBuf, source: String) {
    let _ = VIRTUAL_ENTRY.set((path, source));
}

/// The bundled source for `abs`, when it is the embedded entry.
fn virtual_source(abs: &Path) -> Option<String> {
    VIRTUAL_ENTRY
        .get()
        .filter(|(p, _)| p == abs)
        .map(|(_, s)| s.clone())
}

/// The embedded entry's path, when `entry` is the spelling it was run under.
fn virtual_entry(entry: &str) -> Option<PathBuf> {
    VIRTUAL_ENTRY
        .get()
        .filter(|(p, _)| p.to_string_lossy() == entry)
        .map(|(p, _)| p.clone())
}

/// Tell the prelude a new job started. When the prelude came out of the startup
/// snapshot, argv, env, cwd and the clock are the only state that has to move:
/// the prelude reads them lazily through the bridge and memoises them, which is
/// why it publishes a hook for exactly this.
fn reset_job(scope: &mut v8::PinScope) {
    let global = scope.get_current_context().global(scope);
    let Some(name) = v8::String::new(scope, "__aetoxResetJob") else {
        return;
    };
    let Some(hook) = global
        .get(scope, name.into())
        .and_then(|v| v8::Local::<v8::Function>::try_from(v).ok())
    else {
        return;
    };
    let _ = hook.call(scope, v8::undefined(scope).into(), &[]);
}

pub fn execute(
    scope: &mut v8::PinScope,
    spec: &JobSpec,
    _id: u64,
    from_snapshot: bool,
) -> Option<serde_json::Value> {
    let t_exec = std::time::Instant::now();
    let j = job();
    // The on-disk code cache is written once, at the end of the job, the way
    // Node writes its own when the instance is about to exit. A guard rather
    // than a call on each of this function's dozen return paths.
    struct FlushCache;
    impl Drop for FlushCache {
        fn drop(&mut self) {
            crate::codecache::flush();
            if std::env::var_os("AETOX_TIMING").is_some() {
                eprintln!("timing {}", crate::codecache::report());
            }
        }
    }
    let _flush_cache = FlushCache;
    if from_snapshot {
        // Bridge and prelude both came back with the blob, so the only thing a
        // new job owes the prelude is the news that its values changed.
        reset_job(scope);
    } else {
        let ctx = scope.get_current_context();
        crate::native::install_bridge(scope, ctx);
        crate::host::timing("bridge", t_exec);
        if let Some(e) = run_prelude(scope) {
            return Some(j.error_event(Caught::internal(format!("prelude: {}", e))));
        }
        crate::host::timing("prelude", t_exec);
    }

    // A compiled program's entry is a path that may not exist: its source is
    // the bundle this process carries, not a file to resolve.
    let entry_abs = match virtual_entry(&spec.entry) {
        Some(p) => p,
        None => match loader::resolve(&spec.entry, None, &j.cwd, &j.store) {
        Ok(Resolved::File(p)) => p,
        Ok(Resolved::Builtin(_)) => {
            return Some(j.error_event(Caught {
                code: "module:not-found".into(),
                message: "the entry must be a file".into(),
                file: None,
                line: 0,
                col: 0,
            }))
        }
        Err(e) => {
            return Some(j.error_event(Caught {
                code: resolve_code(&spec.entry),
                message: e,
                file: Some(spec.entry.clone()),
                line: 0,
                col: 0,
            }))
        }
        },
    };

    // A realm keeps the module it ran. The same entry in the same realm answers
    // with what is already there instead of running its top level again, which
    // is node's module cache: a second `import()` of one specifier in one
    // process executes the file once. `console.log` of a cached entry therefore
    // prints once per realm and not once per call — that is the behaviour being
    // followed, not a print that went missing.
    //
    // A module that is in the table but never finished — `Errored`, or still
    // `Instantiated` because a job was stopped while it evaluated — is not a
    // hit: the call below retries it, which is what node does with a module
    // whose top level threw.
    let cached_entry = j.modules.borrow().get(&entry_abs).cloned();
    if let Some(g) = cached_entry {
        let m = v8::Local::new(scope, &g);
        if m.get_status() == v8::ModuleStatus::Evaluated {
            crate::host::timing("cached", t_exec);
            j.sample_heap(scope);
            if j.cancel.timed_out.load(std::sync::atomic::Ordering::SeqCst) {
                return Some(killed_event(j, "timeout"));
            }
            return Some(json!({"v":0,"ev":"job.result","id":j.id,"ok":true,
                "ms":j.ms(),"peak_heap_mb":j.peak_mb()}));
        }
    }

    let module = match load_one_checked(scope, &entry_abs, Some(&spec.entry)) {
        Ok(m) => m,
        Err(c) => return Some(j.error_event(c)),
    };
    crate::host::timing("load", t_exec);

    let fail = {
        v8::tc_scope!(let tc, scope);
        match module.instantiate_module(tc, resolve_cb) {
            Some(true) => None,
            _ => Some(caught(tc)),
        }
    };
    if let Some(c) = fail {
        if let Some(k) = killed_check(j) {
            return Some(k);
        }
        return Some(j.error_event(c));
    }

    crate::host::timing("instantiate", t_exec);
    if std::env::var_os("AETOX_TIMING").is_some() {
        eprintln!(
            "timing modules        {:7.2} ms compile, {:7.2} ms read, {:7.2} ms resolve, {:7.2} ms load over {} modules (cache {} hits, {} misses)",
            j.compile_ms.get(),
            j.read_ms.get(),
            j.resolve_ms.get(),
            j.load_ms.get(),
            j.module_count.get(),
            crate::loader::RESOLVE_HITS.load(std::sync::atomic::Ordering::Relaxed),
            crate::loader::RESOLVE_MISSES.load(std::sync::atomic::Ordering::Relaxed)
        );
    }
    // `--inspect-brk` stops on the first statement of the entry module: this is
    // the last moment before it runs, and the first line of user code.
    crate::inspector::before_entry();
    let eval = {
        v8::tc_scope!(let tc, scope);
        match module.evaluate(tc) {
            Some(v) => Ok(v),
            None => Err(caught(tc)),
        }
    };
    crate::host::timing("evaluate", t_exec);
    let eval = match eval {
        Ok(v) => v,
        Err(c) => {
            if let Some(k) = killed_check(j) {
                return Some(k);
            }
            return Some(j.error_event(c));
        }
    };

    let promise = v8::Local::<v8::Promise>::try_from(eval).ok();
    if let Some(ev) = pump(scope, promise) {
        return Some(ev);
    }
    j.sample_heap(scope);

    if let Some(code) = j.exit_code.get() {
        if code == 0 {
            return Some(json!({"v":0,"ev":"job.result","id":j.id,"ok":true,
                "ms":j.ms(),"peak_heap_mb":j.peak_mb()}));
        }
        return Some(json!({"v":0,"ev":"job.error","id":j.id,"code":"error",
            "message":format!("process.exit({})", code),"loc":null,"ms":j.ms()}));
    }
    if j.cancel.timed_out.load(std::sync::atomic::Ordering::SeqCst) {
        return Some(killed_event(j, "timeout"));
    }
    if heap_check(j) {
        return Some(killed_event(j, "heap"));
    }
    if j.cancel.cancelled.load(std::sync::atomic::Ordering::SeqCst) {
        return Some(json!({"v":0,"ev":"job.error","id":j.id,"code":"canceled",
            "message":"job canceled","loc":null,"ms":j.ms()}));
    }
    Some(json!({"v":0,"ev":"job.result","id":j.id,"ok":true,
        "ms":j.ms(),"peak_heap_mb":j.peak_mb()}))
}

/// The event a stopped job ends with: `job.killed`, and the source line it was
/// stopped at when the host saw one.
///
/// `loc` is optional on this event on purpose (`docs/RUN-01.md` §4): a kill that
/// lands between statements, or inside code V8 has no frame for, has no line to
/// name, and a made-up one would send a person to the wrong place. The frame is
/// the one `dump_stack` kept on this thread while the stack was still there.
fn killed_event(j: &Job, reason: &str) -> serde_json::Value {
    match kill_frame() {
        Some(f) => json!({"v":0,"ev":"job.killed","id":j.id,"reason":reason,"ms":j.ms(),
            "loc":{"file":f.file,"line":f.line,"col":f.col}}),
        None => json!({"v":0,"ev":"job.killed","id":j.id,"reason":reason,"ms":j.ms()}),
    }
}

pub(crate) fn killed_check(j: &Job) -> Option<serde_json::Value> {
    use std::sync::atomic::Ordering::SeqCst;
    if j.cancel.timed_out.load(SeqCst) {
        j.iso().cancel_terminate_execution();
        return Some(killed_event(j, "timeout"));
    }
    if j.cancel.heap_out.load(SeqCst) {
        j.iso().cancel_terminate_execution();
        // Out of heap before this point: said here, with the numbers, so a job
        // stopped for its heap never reads as a bare `Error: null`.
        let used = j.iso().get_heap_statistics().used_heap_size();
        heap_stopped(j, Some(used));
        return Some(killed_event(j, "heap"));
    }
    if j.cancel.cancelled.load(SeqCst) {
        return Some(json!({"v":0,"ev":"job.error","id":j.id,"code":"canceled",
            "message":"job canceled","loc":null,"ms":j.ms()}));
    }
    None
}

/// V8 bytecode for the prelude, produced by the first job of the process and
/// consumed by every job after it.
///
/// The prelude is the same source in every isolate, and compiling it cost ~3 ms
/// of every job's ~5 ms — the single largest item in the per-file budget, and
/// the reason the floor corpus sat at 5 ms against a 4 ms hold. Compiling it
/// once per process and deserialising the bytecode is what V8's code cache is
/// for. A cache that cannot be consumed is not an error: V8 falls back to
/// parsing the source, which is where this runtime was before.
static PRELUDE_CACHE: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();

fn run_prelude(scope: &mut v8::PinScope) -> Option<String> {
    let src = v8::String::new(scope, PRELUDE)?;
    let name = v8::String::new(scope, "<aetox:prelude>")?;
    let origin = v8::ScriptOrigin::new(
        scope, name.into(), 0, 0, false, 0, None, false, false, false, None,
    );
    v8::tc_scope!(let tc, scope);
    let cached = PRELUDE_CACHE.get();
    let mut source_ = match cached {
        Some(bytes) => v8::script_compiler::Source::new_with_cached_data(
            src,
            Some(&origin),
            v8::CachedData::new(bytes),
        ),
        None => v8::script_compiler::Source::new(src, Some(&origin)),
    };
    let opts = if cached.is_some() {
        v8::script_compiler::CompileOptions::ConsumeCodeCache
    } else {
        v8::script_compiler::CompileOptions::NoCompileOptions
    };
    let unbound = v8::script_compiler::compile_unbound_script(
        tc,
        &mut source_,
        opts,
        v8::script_compiler::NoCacheReason::NoReason,
    );
    let Some(unbound) = unbound else {
        let why = tc
            .exception()
            .map(|e| e.to_rust_string_lossy(tc))
            .unwrap_or_else(|| "compile failed".into());
        return Some(format!("compile failed: {why}"));
    };
    if cached.is_none() {
        if let Some(cc) = unbound.create_code_cache() {
            let _ = PRELUDE_CACHE.set(cc.to_vec());
        }
    }
    let script = unbound.bind_to_current_context(tc);
    if script.run(tc).is_none() {
        // The message, not just "run failed": a prelude that throws on load is
        // every job failing at once, and the exception text is the only way to
        // find the line without rebuilding the host to print it.
        let why = tc
            .exception()
            .map(|e| e.to_rust_string_lossy(tc))
            .unwrap_or_else(|| "run failed".into());
        return Some(format!("run failed: {why}"));
    }
    None
}

// ---- CommonJS interop ----------------------------------------------------

/// A JS binding name an `export const` can carry.
fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(f) = chars.next() else { return false };
    if !(f.is_ascii_alphabetic() || f == '_' || f == '$') {
        return false;
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$') {
        return false;
    }
    !matches!(
        s,
        "break" | "case" | "catch" | "class" | "const" | "continue" | "debugger" | "default"
            | "delete" | "do" | "else" | "enum" | "export" | "extends" | "false" | "finally"
            | "for" | "function" | "if" | "import" | "in" | "instanceof" | "new" | "null"
            | "return" | "super" | "switch" | "this" | "throw" | "true" | "try" | "typeof"
            | "var" | "void" | "while" | "with" | "yield" | "let" | "static" | "await"
            | "implements" | "interface" | "package" | "private" | "protected" | "public"
    )
}

/// `module.exports` of a CommonJS file, Node-style: a function wrapper called
/// with exports/require/module/__filename/__dirname, cached before it runs so
/// a require cycle sees the partial exports.
fn load_cjs<'s>(scope: &mut v8::PinScope<'s, '_>, abs: &Path) -> Option<v8::Local<'s, v8::Value>> {
    let j = job();
    if let Some(g) = j.cjs.borrow().get(abs) {
        let m = v8::Local::new(scope, g);
        let k = v8::String::new(scope, "exports")?;
        return m.get(scope, k.into());
    }
    // A `.node` file reaches here too, and from an ES module as well as from
    // `require`: its exports are CommonJS `module.exports`, so it loads and
    // caches like any other CommonJS file. The grant is `native`, not `fs`:
    // running machine code in this process is its own permission. Without this
    // branch the file was read as source text and failed with "Cannot read
    // CommonJS file …", which is what `import('@rollup/rollup-win32-x64-msvc')`
    // hit in the package smoke.
    let ext = abs
        .extension()
        .map(|e| e.to_string_lossy().to_string())
        .unwrap_or_default();
    if ext == "node" {
        if !j.allow_native(abs) {
            let msg = j.denied("native", &abs.display().to_string());
            throw_code(scope, &msg, &msg);
            return None;
        }
        let exports = crate::napi::open(scope, abs).ok()?;
        let holder = v8::Object::new(scope);
        let key = v8::String::new(scope, "exports")?;
        let _ = holder.set(scope, key.into(), exports);
        j.cjs
            .borrow_mut()
            .insert(abs.to_path_buf(), v8::Global::new(scope, holder));
        return Some(exports);
    }
    if !j.allow_module(abs) {
        let msg = j.denied("fs", &abs.display().to_string());
        throw_code(scope, &msg, &msg);
        return None;
    }
    let raw = match std::fs::read_to_string(abs) {
        Ok(s) => s,
        Err(e) => {
            throw_code(
                scope,
                "module:cjs",
                &format!("Cannot read CommonJS file {}: {}", abs.display(), e),
            );
            return None;
        }
    };
    let raw = raw.trim_start_matches('\u{feff}').to_string();
    let module = v8::Object::new(scope);
    let exports = v8::Object::new(scope);
    let ek = v8::String::new(scope, "exports")?;
    let _ = module.set(scope, ek.into(), exports.into());
    j.cjs
        .borrow_mut()
        .insert(abs.to_path_buf(), v8::Global::new(scope, module));
    let dir = abs
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("/"));
    let dir_s = v8::String::new(scope, &dir.display().to_string())?;
    let require = v8::Function::builder(cb_cjs_require)
        .data(dir_s.into())
        .build(scope)?;
    // `require.resolve(spec)` — the path a require would load, without loading
    // it. esbuild's entry asks for it before it can start (`downloadedBinPath`),
    // and it is the ordinary way a CommonJS package finds a file it means to
    // hand to something else.
    if let Some(rf) = v8::Function::builder(cb_cjs_resolve)
        .data(v8::String::new(scope, &dir.display().to_string())?.into())
        .build(scope)
    {
        if let Some(key) = v8::String::new(scope, "resolve") {
            let _ = require.set(scope, key.into(), rf.into());
        }
    }
    let filename = v8::String::new(scope, &abs.display().to_string())?;
    let wrapped = format!(
        "(function (exports, require, module, __filename, __dirname) {{\n{}\n}})",
        raw
    );
    let src = v8::String::new(scope, &wrapped)?;
    // The wrapper carries the file as its script origin, and the same name is
    // registered as this module's display name. Without both, an `import()`
    // inside a CommonJS module has no referrer — svelte-preprocess loads its
    // transformers with `await import('./transformers/' + name + '.js')`, and
    // a referrer of `undefined` makes every one of them "Cannot find module".
    let display = loader::display_name(abs, &job().cwd, None, false);
    let origin = v8::ScriptOrigin::new(
        scope,
        v8::String::new(scope, &display)?.into(),
        0,
        0,
        false,
        0,
        None,
        false,
        false,
        false,
        None,
    );
    crate::coverage::note_source(&display, &wrapped);
    job()
        .abs_by_display
        .borrow_mut()
        .insert(display, abs.to_path_buf());
    // The CommonJS half of the on-disk cache: the key is the wrapped source,
    // which is the text V8 compiles.
    let cache_key = crate::codecache::enabled()
        .then(|| crate::codecache::key(&wrapped, "cjs", job().deterministic));
    let fail = {
        v8::tc_scope!(let tc, scope);
        let cached = cache_key.as_deref().and_then(crate::codecache::load);
        let mut source_ = match &cached {
            Some(bytes) => v8::script_compiler::Source::new_with_cached_data(
                src,
                Some(&origin),
                v8::CachedData::new(bytes),
            ),
            None => v8::script_compiler::Source::new(src, Some(&origin)),
        };
        let opts = if cached.is_some() {
            v8::script_compiler::CompileOptions::ConsumeCodeCache
        } else {
            v8::script_compiler::CompileOptions::NoCompileOptions
        };
        let script = v8::script_compiler::compile(
            tc,
            &mut source_,
            opts,
            v8::script_compiler::NoCacheReason::NoReason,
        );
        if let Some(k) = &cache_key {
            let rejected = source_
                .get_cached_data()
                .map(|c| c.rejected())
                .unwrap_or(false);
            if cached.is_none() || rejected {
                if let Some(s) = &script {
                    if let Some(cc) = s.get_unbound_script(tc).create_code_cache() {
                        crate::codecache::store(k.clone(), &cc);
                    }
                }
            }
        }
        match script {
            None => Some(caught(tc)),
            Some(script) => match script.run(tc) {
                None => Some(caught(tc)),
                Some(v) => match v8::Local::<v8::Function>::try_from(v) {
                    Err(_) => Some(Caught::plain(
                        "the CommonJS wrapper did not evaluate to a function".into(),
                    )),
                    Ok(f) => {
                        let undef = v8::undefined(tc);
                        let argv = [
                            exports.into(),
                            require.into(),
                            module.into(),
                            filename.into(),
                            dir_s.into(),
                        ];
                        match f.call(tc, undef.into(), &argv) {
                            Some(_) => None,
                            None => Some(caught(tc)),
                        }
                    }
                },
            },
        }
    };
    if let Some(c) = fail {
        // A module that threw while it ran is not a module with no exports.
        // Leaving the half-built `module` in the cache made the next importer
        // see an empty exports object, and V8 then reported "does not provide
        // an export named 'parse'" instead of the error that actually
        // happened (rollup's native binding, whose `require` fails inside a
        // try/catch that re-throws with the real cause). Node removes it too.
        j.cjs.borrow_mut().remove(abs);
        // `caught` has already formatted the text as "<name>: <message>", so
        // passing it whole to a new Error makes the outer catch print
        // "Error: Error: …". Our own throw_full is the source of a rethrow
        // here, so the leading "Error: " is the one to drop.
        let msg = c.message.strip_prefix("Error: ").unwrap_or(&c.message);
        throw_full(scope, &c.code, msg, c.file.map(|f| (f, c.line, c.col)));
        return None;
    }
    let k = v8::String::new(scope, "exports")?;
    module.get(scope, k.into())
}

/// `require.resolve(spec)` — where a `require` from this directory would look,
/// answered without loading anything. A builtin answers with its own specifier,
/// as in Node.
pub(crate) fn cb_cjs_resolve(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let spec = a
        .get(0)
        .to_string(scope)
        .map(|s| s.to_rust_string_lossy(scope))
        .unwrap_or_default();
    let from = a
        .data()
        .to_string(scope)
        .map(|s| s.to_rust_string_lossy(scope))
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    let bare = spec.trim_start_matches("node:");
    if loader::BUILTINS.contains(&bare) {
        if let Some(s) = v8::String::new(scope, &spec) {
            rv.set(s.into());
        }
        return;
    }
    match loader::resolve_cjs(&spec, &from, &j.cwd, &j.store) {
        Some(p) => {
            if let Some(s) = v8::String::new(scope, &p.display().to_string()) {
                rv.set(s.into());
            }
        }
        None => {
            let msg = loader::unimplemented(&spec).unwrap_or_else(|| {
                format!(
                    "Cannot find module '{}' required from {}",
                    spec,
                    from.display()
                )
            });
            throw_code(scope, &resolve_code(&spec), &msg);
        }
    }
}

pub(crate) fn cb_cjs_require(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let j = job();
    let spec = a
        .get(0)
        .to_string(scope)
        .map(|s| s.to_rust_string_lossy(scope))
        .unwrap_or_default();
    let from = a
        .data()
        .to_string(scope)
        .map(|s| s.to_rust_string_lossy(scope))
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    // A CommonJS package requires a builtin by name ('fs', 'path', 'node:fs'),
    // and that call has to land on the same object the ESM stub re-exports.
    // The TypeScript compiler is the first real caller: its lib is CommonJS
    // from top to bottom, and it starts with require('fs').
    let bare = spec.trim_start_matches("node:");
    if loader::BUILTINS.contains(&bare) && bare != "vitest" {
        let global = scope.get_current_context().global(scope);
        let key = v8::String::new(scope, "__aetoxBuiltins").expect("static key");
        let builtins = global.get(scope, key.into());
        if let Some(builtins) = builtins.and_then(|b| b.to_object(scope)) {
            let name = v8::String::new(scope, bare).expect("builtin name");
            if let Some(v) = builtins.get(scope, name.into()) {
                if v.is_object() {
                    rv.set(v);
                    return;
                }
            }
        }
    }
    let Some(p) = loader::resolve_cjs(&spec, &from, &j.cwd, &j.store) else {
        // `require('node:worker_threads')` meets the same message the ESM path
        // gives, not "Cannot find module": the module is real, ours is missing.
        let msg = loader::unimplemented(&spec).unwrap_or_else(|| {
            format!("Cannot find module '{}' required from {}", spec, from.display())
        });
        throw_code(scope, &resolve_code(&spec), &msg);
        return;
    };
    let ext = p
        .extension()
        .map(|e| e.to_string_lossy().to_string())
        .unwrap_or_default();
    // A `.node` file is machine code this process runs in its own address
    // space: reading it (the fs grant) is not the same permission as loading
    // it, so it has a grant of its own and it is denied by default. The
    // refusal names the grant, like every other one.
    if ext == "node" {
        if !j.allow_native(&p) {
            let msg = j.denied("native", &p.display().to_string());
            throw_code(scope, &msg, &msg);
            return;
        }
        match crate::napi::open(scope, &p) {
            Ok(v) => rv.set(v),
            Err(e) => throw_code(scope, "native:load", &e),
        }
        return;
    }
    if ext == "json" {
        if !j.allow_module(&p) {
            let msg = j.denied("fs", &p.display().to_string());
            throw_code(scope, &msg, &msg);
            return;
        }
        let text = match std::fs::read_to_string(&p) {
            Ok(t) => t,
            Err(e) => {
                throw_code(scope, "module:cjs", &format!("Cannot read {}: {}", p.display(), e));
                return;
            }
        };
        match (v8::String::new(scope, &text)).and_then(|s| v8::json::parse(scope, s)) {
            Some(v) => rv.set(v),
            None => throw_code(scope, "error", &format!("Invalid JSON in {}", p.display())),
        }
        return;
    }
    // Node 22 answers `require()` of an ES module with the module's own
    // namespace (`require(esm)`), and packages rely on it: html-encoding-sniffer
    // and data-urls are CommonJS and require `@exodus/bytes/encoding-lite.js`
    // and `tr46`, which are ESM-only. Wrapping one of those in the CommonJS
    // wrapper is `Unexpected token 'export'` — the file was never CommonJS.
    if loader::format_of(&p) == loader::Format::Esm {
        if let Some(v) = require_esm(scope, &p) {
            rv.set(v);
        }
        return;
    }
    if let Some(v) = load_cjs(scope, &p) {
        rv.set(v);
    }
}

/// `require()` of an ES module: load it, link it, run it, and answer its
/// namespace. An exception anywhere in that becomes the pending exception of
/// the calling `require`, exactly as a throwing CommonJS module would.
fn require_esm<'s>(scope: &mut v8::PinScope<'s, '_>, abs: &Path) -> Option<v8::Local<'s, v8::Value>> {
    let mut failed: Option<v8::Local<'s, v8::Value>> = None;
    let module = {
        v8::tc_scope!(let tc, scope);
        match load_one(tc, abs, None) {
            None => {
                failed = tc.exception();
                None
            }
            Some(m) => match m.instantiate_module(tc, resolve_cb) {
                Some(true) => Some(m),
                _ => {
                    failed = tc.exception();
                    None
                }
            },
        }
    };
    if let Some(e) = failed {
        scope.throw_exception(e);
        return None;
    }
    let module = module?;
    let value = {
        v8::tc_scope!(let tc, scope);
        match module.evaluate(tc) {
            Some(v) => Some(v),
            None => {
                failed = tc.exception();
                None
            }
        }
    };
    if let Some(e) = failed {
        scope.throw_exception(e);
        return None;
    }
    // A module whose graph is asynchronous (`top-level await` somewhere below
    // it) evaluates to a promise. Node's rule is the state of that promise: one
    // that has already settled is a finished module — @exodus/bytes is the one
    // that made this visible, and Node requires it happily — while one still
    // pending cannot be waited for from a synchronous `require`
    // (ERR_REQUIRE_ASYNC_MODULE there).
    if let Some(v) = value {
        if let Ok(p) = v8::Local::<v8::Promise>::try_from(v) {
            match p.state() {
                v8::PromiseState::Fulfilled => {}
                v8::PromiseState::Rejected => {
                    let reason = p.result(scope);
                    scope.throw_exception(reason);
                    return None;
                }
                v8::PromiseState::Pending => {
                    let msg = format!(
                        "require() of {} cannot complete: the module uses top-level await",
                        loader::display_name(abs, &job().cwd, None, false)
                    );
                    throw_code(scope, "error", &msg);
                    return None;
                }
            }
        }
    }
    Some(module.get_module_namespace())
}

/// `__aetox.cjsExports(sid)` — the exports a CJS module already produced,
/// handed to the ES module wrapper that stands in for it.
pub fn cb_cjs_exports(
    scope: &mut v8::PinScope,
    a: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let sid = a.get(0).int32_value(scope).unwrap_or(-1);
    if sid < 0 {
        return;
    }
    let j = job();
    if let Some(g) = j.cjs_by_sid.borrow().get(&(sid as u32)) {
        rv.set(v8::Local::new(scope, g));
    }
}

/// The ES module source that stands in for a CommonJS file: default export
/// plus one named export per own enumerable key that can be a binding name.
fn cjs_wrapper_source(scope: &mut v8::PinScope, abs: &Path) -> Option<String> {
    let j = job();
    let exports = load_cjs(scope, abs)?;
    let sid = j.next_sid.get();
    j.next_sid.set(sid + 1);
    j.cjs_by_sid
        .borrow_mut()
        .insert(sid as u32, v8::Global::new(scope, exports));
    let mut src = format!(
        "const m = globalThis.__aetox.cjsExports({});\nexport default m;\n",
        sid
    );
    if let Ok(obj) = v8::Local::<v8::Object>::try_from(exports) {
        let args = v8::GetPropertyNamesArgs {
            mode: v8::KeyCollectionMode::OwnOnly,
            property_filter: v8::PropertyFilter::ONLY_ENUMERABLE
                | v8::PropertyFilter::SKIP_SYMBOLS,
            index_filter: v8::IndexFilter::IncludeIndices,
            key_conversion: v8::KeyConversionMode::ConvertToString,
        };
        if let Some(keys) = obj.get_property_names(scope, args) {
            for i in 0..keys.length() {
                let Some(k) = keys.get_index(scope, i) else {
                    continue;
                };
                let Some(ks) = k.to_string(scope) else {
                    continue;
                };
                let name = ks.to_rust_string_lossy(scope);
                if !is_ident(&name) {
                    continue;
                }
                src.push_str(&format!("export const {} = m.{};\n", name, name));
            }
        }
    }
    Some(src)
}

// ---- module loading ------------------------------------------------------

fn load_one_checked<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    abs: &Path,
    entry_spelling: Option<&str>,
) -> Result<v8::Local<'s, v8::Module>, Caught> {
    let fail = {
        v8::tc_scope!(let tc, scope);
        match load_one(tc, abs, entry_spelling) {
            Some(m) => Ok(m),
            None => Err(caught(tc)),
        }
    };
    match fail {
        Ok(m) => Ok(m),
        Err(mut c) => {
            if c.file.is_none() {
                c.file = Some(
                    entry_spelling
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| abs.display().to_string()),
                );
            }
            Err(c)
        }
    }
}

/// The source the host answers for a bare specifier. Public so the browser test
/// page can serve the same `vitest` shim the host does, from one copy.
pub fn builtin_source(name: &str) -> &'static str {
    match name {
        "fs" => "const m = globalThis.__aetoxBuiltins.fs;\nexport default m;\nexport const readFileSync = m.readFileSync;\nexport const writeFileSync = m.writeFileSync;\nexport const appendFileSync = m.appendFileSync;\nexport const existsSync = m.existsSync;\nexport const readdirSync = m.readdirSync;\nexport const statSync = m.statSync;\nexport const lstatSync = m.lstatSync;\nexport const mkdirSync = m.mkdirSync;\nexport const rmSync = m.rmSync;\nexport const unlinkSync = m.unlinkSync;\nexport const renameSync = m.renameSync;\nexport const realpathSync = m.realpathSync;\nexport const copyFileSync = m.copyFileSync;\nexport const accessSync = m.accessSync;\nexport const readlinkSync = m.readlinkSync;\nexport const constants = m.constants;\nexport const promises = m.promises;\nexport const readFile = m.readFile;\nexport const writeFile = m.writeFile;\nexport const appendFile = m.appendFile;\nexport const readdir = m.readdir;\nexport const stat = m.stat;\nexport const lstat = m.lstat;\nexport const mkdir = m.mkdir;\nexport const rm = m.rm;\nexport const unlink = m.unlink;\nexport const rename = m.rename;\nexport const copyFile = m.copyFile;\nexport const access = m.access;\nexport const realpath = m.realpath;\nexport const exists = m.exists;\nexport const openSync = m.openSync;\nexport const open = m.open;\nexport const readSync = m.readSync;\nexport const read = m.read;\nexport const writeSync = m.writeSync;\nexport const write = m.write;\nexport const closeSync = m.closeSync;\nexport const close = m.close;\nexport const fstatSync = m.fstatSync;\nexport const fsyncSync = m.fsyncSync;\nexport const ftruncateSync = m.ftruncateSync;\nexport const truncateSync = m.truncateSync;\nexport const createReadStream = m.createReadStream;\nexport const createWriteStream = m.createWriteStream;\nexport const watch = m.watch;\nexport const watchFile = m.watchFile;\nexport const unwatchFile = m.unwatchFile;\nexport const chmodSync = m.chmodSync;\nexport const chownSync = m.chownSync;\nexport const linkSync = m.linkSync;\nexport const symlinkSync = m.symlinkSync;\nexport const mkdtempSync = m.mkdtempSync;\nexport const cpSync = m.cpSync;\nexport const opendirSync = m.opendirSync;\nexport const utimesSync = m.utimesSync;\nexport const rmdirSync = m.rmdirSync;\n\nexport const Stats = m.Stats;\nexport const Dirent = m.Dirent;\nexport const fstat = m.fstat;\nexport const fsync = m.fsync;\nexport const fdatasyncSync = m.fdatasyncSync;\nexport const truncate = m.truncate;\nexport const chmod = m.chmod;\nexport const chown = m.chown;\nexport const lchownSync = m.lchownSync;\nexport const lchown = m.lchown;\nexport const lchmodSync = m.lchmodSync;\nexport const lchmod = m.lchmod;\nexport const link = m.link;\nexport const symlink = m.symlink;\nexport const mkdtemp = m.mkdtemp;\nexport const cp = m.cp;\nexport const opendir = m.opendir;\nexport const utimes = m.utimes;\nexport const lutimesSync = m.lutimesSync;\nexport const lutimes = m.lutimes;\nexport const futimesSync = m.futimesSync;\nexport const rmdir = m.rmdir;\nexport const readvSync = m.readvSync;\nexport const readv = m.readv;\nexport const writevSync = m.writevSync;\nexport const writev = m.writev;\nexport const statfsSync = m.statfsSync;\nexport const statfs = m.statfs;\nexport const futimes = m.futimes;\nexport const FileHandle = m.FileHandle;\nexport const F_OK = m.F_OK;\nexport const R_OK = m.R_OK;\nexport const W_OK = m.W_OK;\nexport const X_OK = m.X_OK;\nexport const _toUnixTimestamp = m._toUnixTimestamp;\nexport const SlowBuffer = m.SlowBuffer;\nexport const ReadStream = m.ReadStream;\nexport const WriteStream = m.WriteStream;\nexport const FileReadStream = m.FileReadStream;\nexport const FileWriteStream = m.FileWriteStream;\nexport const Dir = m.Dir;\nexport const globSync = m.globSync;\nexport const glob = m.glob;\nexport const openAsBlob = m.openAsBlob;\nexport const readlink = m.readlink;\nexport const fdatasync = m.fdatasync;\nexport const ftruncate = m.ftruncate;\nexport const fchmodSync = m.fchmodSync;\nexport const fchmod = m.fchmod;\nexport const fchownSync = m.fchownSync;\nexport const fchown = m.fchown;",
        "path" => "const m = globalThis.__aetoxBuiltins.path;\nexport default m;\nexport const join = m.join;\nexport const resolve = m.resolve;\nexport const dirname = m.dirname;\nexport const basename = m.basename;\nexport const extname = m.extname;\nexport const sep = m.sep;\nexport const delimiter = m.delimiter;\nexport const posix = m.posix;\nexport const win32 = m.win32;\nexport const normalize = m.normalize;\nexport const isAbsolute = m.isAbsolute;\nexport const relative = m.relative;\nexport const parse = m.parse;\n\nexport const format = m.format;\nexport const toNamespacedPath = m.toNamespacedPath;\nexport const _makeLong = m._makeLong;\nexport const matchesGlob = m.matchesGlob;",
        "url" => "const m = globalThis.__aetoxBuiltins.url;\nexport default m;\nexport const URL = m.URL;\nexport const URLSearchParams = m.URLSearchParams;\nexport const fileURLToPath = m.fileURLToPath;\nexport const pathToFileURL = m.pathToFileURL;\nexport const format = m.format;\nexport const urlToHttpOptions = m.urlToHttpOptions;\nexport const domainToASCII = m.domainToASCII;\nexport const domainToUnicode = m.domainToUnicode;\nexport const resolve = m.resolve;\nexport const parse = m.parse;\n\nexport const Url = m.Url;\nexport const fileURLToPathBuffer = m.fileURLToPathBuffer;\nexport const resolveObject = m.resolveObject;",
        "util/types" => "const m = globalThis.__aetoxBuiltins['util/types'];\nexport default m;\nexport const isAnyArrayBuffer = m.isAnyArrayBuffer;\nexport const isArgumentsObject = m.isArgumentsObject;\nexport const isArrayBuffer = m.isArrayBuffer;\nexport const isAsyncFunction = m.isAsyncFunction;\nexport const isBigIntObject = m.isBigIntObject;\nexport const isBooleanObject = m.isBooleanObject;\nexport const isBoxedPrimitive = m.isBoxedPrimitive;\nexport const isDataView = m.isDataView;\nexport const isDate = m.isDate;\nexport const isExternal = m.isExternal;\nexport const isGeneratorFunction = m.isGeneratorFunction;\nexport const isMap = m.isMap;\nexport const isMapIterator = m.isMapIterator;\nexport const isModuleNamespaceObject = m.isModuleNamespaceObject;\nexport const isNativeError = m.isNativeError;\nexport const isNumberObject = m.isNumberObject;\nexport const isPromise = m.isPromise;\nexport const isProxy = m.isProxy;\nexport const isRegExp = m.isRegExp;\nexport const isSet = m.isSet;\nexport const isSetIterator = m.isSetIterator;\nexport const isSharedArrayBuffer = m.isSharedArrayBuffer;\nexport const isStringObject = m.isStringObject;\nexport const isSymbolObject = m.isSymbolObject;\nexport const isTypedArray = m.isTypedArray;\nexport const isWeakMap = m.isWeakMap;\nexport const isWeakSet = m.isWeakSet;\n\nexport const isFloat32Array = m.isFloat32Array;\nexport const isFloat64Array = m.isFloat64Array;\nexport const isUint8Array = m.isUint8Array;\nexport const isUint8ClampedArray = m.isUint8ClampedArray;",
        "process" => "const m = globalThis.__aetoxBuiltins.process;\nexport default m;\nexport const argv = m.argv;\nexport const env = m.env;\nexport const exit = m.exit;\nexport const cwd = m.cwd;\nexport const platform = m.platform;\nexport const versions = m.versions;\nexport const nextTick = m.nextTick;\nexport const stdin = m.stdin;\nexport const stdout = m.stdout;\nexport const stderr = m.stderr;\n\nexport const argv0 = m.argv0;\nexport const chdir = m.chdir;\nexport const arch = m.arch;\nexport const execArgv = m.execArgv;\nexport const recordreplay = m.recordreplay;\nexport const report = m.report;\nexport const pid = m.pid;\nexport const ppid = m.ppid;\nexport const version = m.version;\nexport const exitCode = m.exitCode;\nexport const hrtime = m.hrtime;\nexport const uptime = m.uptime;\nexport const memoryUsage = m.memoryUsage;\nexport const on = m.on;\nexport const once = m.once;\nexport const off = m.off;\nexport const emit = m.emit;\nexport const emitWarning = m.emitWarning;\nexport const kill = m.kill;\nexport const umask = m.umask;\nexport const browser = m.browser;\nexport const release = m.release;\nexport const title = m.title;\nexport const features = m.features;\nexport const _events = m._events;\nexport const _eventsCount = m._eventsCount;\nexport const _maxListeners = m._maxListeners;\nexport const _exiting = m._exiting;\nexport const _preload_modules = m._preload_modules;\nexport const _fatalException = m._fatalException;\nexport const _getActiveHandles = m._getActiveHandles;\nexport const _getActiveRequests = m._getActiveRequests;\nexport const _tickCallback = m._tickCallback;\nexport const _startProfilerIdleNotifier = m._startProfilerIdleNotifier;\nexport const _stopProfilerIdleNotifier = m._stopProfilerIdleNotifier;\nexport const _debugEnd = m._debugEnd;\nexport const _debugProcess = m._debugProcess;\nexport const _rawDebug = m._rawDebug;\nexport const _kill = m._kill;\nexport const _linkedBinding = m._linkedBinding;\nexport const binding = m.binding;\nexport const dlopen = m.dlopen;\nexport const execve = m.execve;\nexport const abort = m.abort;\nexport const reallyExit = m.reallyExit;\nexport const ref = m.ref;\nexport const unref = m.unref;\nexport const openStdin = m.openStdin;\nexport const availableMemory = m.availableMemory;\nexport const constrainedMemory = m.constrainedMemory;\nexport const cpuUsage = m.cpuUsage;\nexport const threadCpuUsage = m.threadCpuUsage;\nexport const resourceUsage = m.resourceUsage;\nexport const getActiveResourcesInfo = m.getActiveResourcesInfo;\nexport const getBuiltinModule = m.getBuiltinModule;\nexport const hasUncaughtExceptionCaptureCallback = m.hasUncaughtExceptionCaptureCallback;\nexport const setUncaughtExceptionCaptureCallback = m.setUncaughtExceptionCaptureCallback;\nexport const assert = m.assert;\nexport const loadEnvFile = m.loadEnvFile;\nexport const debugPort = m.debugPort;\nexport const domain = m.domain;\nexport const moduleLoadList = m.moduleLoadList;\nexport const config = m.config;\nexport const allowedNodeEnvironmentFlags = m.allowedNodeEnvironmentFlags;\nexport const finalization = m.finalization;\nexport const execPath = m.execPath;\nexport const sourceMapsEnabled = m.sourceMapsEnabled;\nexport const setSourceMapsEnabled = m.setSourceMapsEnabled;",
        "buffer" => "const m = globalThis.__aetoxBuiltins.buffer;\nexport default m;\nexport const Buffer = m.Buffer;\nexport const constants = m.constants;\nexport const isAscii = m.isAscii;\nexport const isUtf8 = m.isUtf8;\n\nexport const kStringMaxLength = m.kStringMaxLength;\nexport const kMaxLength = m.kMaxLength;\nexport const atob = m.atob;\nexport const btoa = m.btoa;\nexport const transcode = m.transcode;\nexport const INSPECT_MAX_BYTES = m.INSPECT_MAX_BYTES;\nexport const Blob = m.Blob;\nexport const SlowBuffer = m.SlowBuffer;",
        "events" => "const m = globalThis.__aetoxBuiltins.events;\nexport default m;\nexport const EventEmitter = m.EventEmitter;\nexport const once = m.once;\nexport const on = m.on;\nexport const addAbortListener = m.addAbortListener;\nexport const getEventListeners = m.getEventListeners;\nexport const getMaxListeners = m.getMaxListeners;\nexport const setMaxListeners = m.setMaxListeners;\nexport const listenerCount = m.listenerCount;\nexport const init = m.init;\n\nexport const defaultMaxListeners = m.defaultMaxListeners;\nexport const errorMonitor = m.errorMonitor;\nexport const captureRejectionSymbol = m.captureRejectionSymbol;\nexport const captureRejections = m.captureRejections;\nexport const usingDomains = m.usingDomains;\nexport const EventEmitterAsyncResource = m.EventEmitterAsyncResource;",
        "stream" => "const m = globalThis.__aetoxBuiltins.stream;\nexport default m;\nexport const Stream = m.Stream;\nexport const Readable = m.Readable;\nexport const Writable = m.Writable;\nexport const Duplex = m.Duplex;\nexport const Transform = m.Transform;\nexport const PassThrough = m.PassThrough;\nexport const finished = m.finished;\nexport const pipeline = m.pipeline;\nexport const promises = m.promises;\nexport const addAbortSignal = m.addAbortSignal;\nexport const isReadable = m.isReadable;\nexport const isWritable = m.isWritable;\nexport const getDefaultHighWaterMark = m.getDefaultHighWaterMark;\n\nexport const setDefaultHighWaterMark = m.setDefaultHighWaterMark;\nexport const _isArrayBufferView = m._isArrayBufferView;\nexport const _isUint8Array = m._isUint8Array;\nexport const _uint8ArrayToBuffer = m._uint8ArrayToBuffer;\nexport const isDestroyed = m.isDestroyed;\nexport const isDisturbed = m.isDisturbed;\nexport const isErrored = m.isErrored;\nexport const destroy = m.destroy;\nexport const duplexPair = m.duplexPair;",
        "util" => "const m = globalThis.__aetoxBuiltins.util;\nexport default m;\nexport const format = m.format;\nexport const formatWithOptions = m.formatWithOptions;\nexport const inspect = m.inspect;\nexport const isDeepStrictEqual = m.isDeepStrictEqual;\nexport const promisify = m.promisify;\nexport const callbackify = m.callbackify;\nexport const inherits = m.inherits;\nexport const types = m.types;\nexport const deprecate = m.deprecate;\nexport const parseArgs = m.parseArgs;\nexport const stripVTControlCharacters = m.stripVTControlCharacters;\nexport const debuglog = m.debuglog;\nexport const getSystemErrorName = m.getSystemErrorName;\nexport const toUSVString = m.toUSVString;\nexport const isArray = m.isArray;\nexport const aborted = m.aborted;\nexport const TextEncoder = m.TextEncoder;\nexport const TextDecoder = m.TextDecoder;\nexport const styleText = m.styleText;\n\nexport const isBoolean = m.isBoolean;\nexport const isBuffer = m.isBuffer;\nexport const isDate = m.isDate;\nexport const isError = m.isError;\nexport const isFunction = m.isFunction;\nexport const isNull = m.isNull;\nexport const isNullOrUndefined = m.isNullOrUndefined;\nexport const isNumber = m.isNumber;\nexport const isObject = m.isObject;\nexport const isPrimitive = m.isPrimitive;\nexport const isRegExp = m.isRegExp;\nexport const isString = m.isString;\nexport const isSymbol = m.isSymbol;\nexport const isUndefined = m.isUndefined;\nexport const _errnoException = m._errnoException;\nexport const _exceptionWithHostPort = m._exceptionWithHostPort;\nexport const _extend = m._extend;\nexport const debug = m.debug;\nexport const log = m.log;\nexport const diff = m.diff;\nexport const parseEnv = m.parseEnv;\nexport const getCallSite = m.getCallSite;\nexport const getCallSites = m.getCallSites;\nexport const getSystemErrorMap = m.getSystemErrorMap;\nexport const getSystemErrorMessage = m.getSystemErrorMessage;\nexport const setTraceSigInt = m.setTraceSigInt;\nexport const transferableAbortController = m.transferableAbortController;\nexport const transferableAbortSignal = m.transferableAbortSignal;\nexport const MIMEType = m.MIMEType;\nexport const MIMEParams = m.MIMEParams;",
        "os" => "const m = globalThis.__aetoxBuiltins.os;\nexport default m;\nexport const EOL = m.EOL;\nexport const devNull = m.devNull;\nexport const constants = m.constants;\nexport const arch = m.arch;\nexport const platform = m.platform;\nexport const type = m.type;\nexport const release = m.release;\nexport const version = m.version;\nexport const machine = m.machine;\nexport const hostname = m.hostname;\nexport const homedir = m.homedir;\nexport const tmpdir = m.tmpdir;\nexport const endianness = m.endianness;\nexport const cpus = m.cpus;\nexport const availableParallelism = m.availableParallelism;\nexport const totalmem = m.totalmem;\nexport const freemem = m.freemem;\nexport const uptime = m.uptime;\nexport const loadavg = m.loadavg;\nexport const userInfo = m.userInfo;\nexport const networkInterfaces = m.networkInterfaces;\n\nexport const getPriority = m.getPriority;\nexport const setPriority = m.setPriority;",
        "async_hooks" => "const m = globalThis.__aetoxBuiltins.async_hooks;\nexport default m;\nexport const AsyncLocalStorage = m.AsyncLocalStorage;\nexport const AsyncResource = m.AsyncResource;\nexport const executionAsyncId = m.executionAsyncId;\nexport const triggerAsyncId = m.triggerAsyncId;\nexport const executionAsyncResource = m.executionAsyncResource;\nexport const createHook = m.createHook;\n",
        "module" => "const m = globalThis.__aetoxBuiltins.module;\nexport default m;\nexport const Module = m.Module;\nexport const builtinModules = m.builtinModules;\nexport const isBuiltin = m.isBuiltin;\nexport const createRequire = m.createRequire;\nexport const syncBuiltinESMExports = m.syncBuiltinESMExports;\nexport const findSourceMap = m.findSourceMap;\nexport const SourceMap = m.SourceMap;\n\nexport const _cache = m._cache;\nexport const _extensions = m._extensions;\nexport const _pathCache = m._pathCache;\nexport const _debug = m._debug;\nexport const _initPaths = m._initPaths;\nexport const _preloadModules = m._preloadModules;\nexport const _nodeModulePaths = m._nodeModulePaths;\nexport const _resolveFilename = m._resolveFilename;\nexport const _resolveLookupPaths = m._resolveLookupPaths;\nexport const _findPath = m._findPath;\nexport const _load = m._load;\nexport const globalPaths = m.globalPaths;\nexport const constants = m.constants;\nexport const findPackageJSON = m.findPackageJSON;\nexport const getSourceMapsSupport = m.getSourceMapsSupport;\nexport const setSourceMapsSupport = m.setSourceMapsSupport;\nexport const enableCompileCache = m.enableCompileCache;\nexport const getCompileCacheDir = m.getCompileCacheDir;\nexport const flushCompileCache = m.flushCompileCache;\nexport const register = m.register;\nexport const registerHooks = m.registerHooks;\nexport const runMain = m.runMain;\nexport const stripTypeScriptTypes = m.stripTypeScriptTypes;",
        "fs/promises" => "const m = globalThis.__aetoxBuiltins['fs/promises'];\nexport default m;\nexport const readFile = m.readFile;\nexport const writeFile = m.writeFile;\nexport const appendFile = m.appendFile;\nexport const readdir = m.readdir;\nexport const stat = m.stat;\nexport const lstat = m.lstat;\nexport const mkdir = m.mkdir;\nexport const rm = m.rm;\nexport const unlink = m.unlink;\nexport const rename = m.rename;\nexport const copyFile = m.copyFile;\nexport const access = m.access;\nexport const realpath = m.realpath;\nexport const constants = m.constants;\nexport const open = m.open;\nexport const opendir = m.opendir;\nexport const mkdtemp = m.mkdtemp;\nexport const readlink = m.readlink;\nexport const symlink = m.symlink;\nexport const chmod = m.chmod;\nexport const chown = m.chown;\nexport const utimes = m.utimes;\nexport const truncate = m.truncate;\nexport const rmdir = m.rmdir;\nexport const cp = m.cp;\nexport const watch = m.watch;\nexport const link = m.link;\n\nexport const lchown = m.lchown;\nexport const lchmod = m.lchmod;\nexport const lutimes = m.lutimes;\nexport const statfs = m.statfs;\nexport const readv = m.readv;\nexport const writev = m.writev;\nexport const openAsBlob = m.openAsBlob;\nexport const glob = m.glob;",
        "assert" => "const m = globalThis.__aetoxBuiltins.assert;\nexport default m;\nexport const ok = m.ok;\nexport const fail = m.fail;\nexport const equal = m.equal;\nexport const notEqual = m.notEqual;\nexport const strictEqual = m.strictEqual;\nexport const notStrictEqual = m.notStrictEqual;\nexport const deepEqual = m.deepEqual;\nexport const deepStrictEqual = m.deepStrictEqual;\nexport const notDeepStrictEqual = m.notDeepStrictEqual;\nexport const throws = m.throws;\nexport const doesNotThrow = m.doesNotThrow;\nexport const rejects = m.rejects;\nexport const match = m.match;\nexport const ifError = m.ifError;\nexport const AssertionError = m.AssertionError;\nexport const strict = m.strict;\n\nexport const Assert = m.Assert;\nexport const notDeepEqual = m.notDeepEqual;\nexport const doesNotMatch = m.doesNotMatch;\nexport const doesNotReject = m.doesNotReject;\nexport const partialDeepStrictEqual = m.partialDeepStrictEqual;\nexport const CallTracker = m.CallTracker;",
        "querystring" => "const m = globalThis.__aetoxBuiltins.querystring;\nexport default m;\nexport const parse = m.parse;\nexport const stringify = m.stringify;\nexport const escape = m.escape;\nexport const unescape = m.unescape;\n\nexport const encode = m.encode;\nexport const decode = m.decode;\nexport const unescapeBuffer = m.unescapeBuffer;",
        "string_decoder" => "const m = globalThis.__aetoxBuiltins.string_decoder;\nexport default m;\nexport const StringDecoder = m.StringDecoder;\n",
        "tty" => "const m = globalThis.__aetoxBuiltins.tty;\nexport default m;\nexport const isatty = m.isatty;\nexport const ReadStream = m.ReadStream;\nexport const WriteStream = m.WriteStream;\n",
        "readline" => "const m = globalThis.__aetoxBuiltins.readline;\nexport default m;\nexport const Interface = m.Interface;\nexport const createInterface = m.createInterface;\nexport const clearLine = m.clearLine;\nexport const clearScreenDown = m.clearScreenDown;\nexport const cursorTo = m.cursorTo;\nexport const moveCursor = m.moveCursor;\nexport const emitKeypressEvents = m.emitKeypressEvents;\n\nexport const promises = m.promises;",
        "perf_hooks" => "const m = globalThis.__aetoxBuiltins.perf_hooks;\nexport default m;\nexport const performance = m.performance;\nexport const PerformanceObserver = m.PerformanceObserver;\nexport const PerformanceEntry = m.PerformanceEntry;\nexport const PerformanceMark = m.PerformanceMark;\nexport const PerformanceMeasure = m.PerformanceMeasure;\nexport const PerformanceObserverEntryList = m.PerformanceObserverEntryList;\nexport const monitorEventLoopDelay = m.monitorEventLoopDelay;\nexport const constants = m.constants;\n\nexport const Performance = m.Performance;\nexport const PerformanceResourceTiming = m.PerformanceResourceTiming;",
        // The test API the runtime answers itself: a test file's `from 'vitest'`
        // must not reach the real vitest, which needs the Node process this
        // runtime exists to replace.
        "vitest" => include_str!("js/vitest.js"),
        // Every name `node:crypto` exports, so `import { hkdfSync } from
        // 'node:crypto'` links. A name this runtime has not implemented is
        // still exported: reading it is what a package does at load time, and
        // calling it is where the runtime says it is missing.
        "crypto" => "const m = globalThis.__aetoxBuiltins.crypto;\nexport default m;\nexport const Certificate = m.Certificate;\nexport const Cipher = m.Cipher;\nexport const Cipheriv = m.Cipheriv;\nexport const Decipher = m.Decipher;\nexport const Decipheriv = m.Decipheriv;\nexport const DiffieHellman = m.DiffieHellman;\nexport const DiffieHellmanGroup = m.DiffieHellmanGroup;\nexport const ECDH = m.ECDH;\nexport const Hash = m.Hash;\nexport const Hmac = m.Hmac;\nexport const KeyObject = m.KeyObject;\nexport const Sign = m.Sign;\nexport const Verify = m.Verify;\nexport const X509Certificate = m.X509Certificate;\nexport const checkPrime = m.checkPrime;\nexport const checkPrimeSync = m.checkPrimeSync;\nexport const constants = m.constants;\nexport const createCipheriv = m.createCipheriv;\nexport const createDecipheriv = m.createDecipheriv;\nexport const createDiffieHellman = m.createDiffieHellman;\nexport const createDiffieHellmanGroup = m.createDiffieHellmanGroup;\nexport const createECDH = m.createECDH;\nexport const createHash = m.createHash;\nexport const createHmac = m.createHmac;\nexport const createPrivateKey = m.createPrivateKey;\nexport const createPublicKey = m.createPublicKey;\nexport const createSecretKey = m.createSecretKey;\nexport const createSign = m.createSign;\nexport const createVerify = m.createVerify;\nexport const diffieHellman = m.diffieHellman;\nexport const generateKey = m.generateKey;\nexport const generateKeyPair = m.generateKeyPair;\nexport const generateKeyPairSync = m.generateKeyPairSync;\nexport const generateKeySync = m.generateKeySync;\nexport const generatePrime = m.generatePrime;\nexport const generatePrimeSync = m.generatePrimeSync;\nexport const getCipherInfo = m.getCipherInfo;\nexport const getCiphers = m.getCiphers;\nexport const getCurves = m.getCurves;\nexport const getDiffieHellman = m.getDiffieHellman;\nexport const getFips = m.getFips;\nexport const getHashes = m.getHashes;\nexport const getRandomValues = m.getRandomValues;\nexport const hash = m.hash;\nexport const hkdf = m.hkdf;\nexport const hkdfSync = m.hkdfSync;\nexport const pbkdf2 = m.pbkdf2;\nexport const pbkdf2Sync = m.pbkdf2Sync;\nexport const privateDecrypt = m.privateDecrypt;\nexport const privateEncrypt = m.privateEncrypt;\nexport const publicDecrypt = m.publicDecrypt;\nexport const publicEncrypt = m.publicEncrypt;\nexport const randomBytes = m.randomBytes;\nexport const randomFill = m.randomFill;\nexport const randomFillSync = m.randomFillSync;\nexport const randomInt = m.randomInt;\nexport const randomUUID = m.randomUUID;\nexport const scrypt = m.scrypt;\nexport const scryptSync = m.scryptSync;\nexport const secureHeapUsed = m.secureHeapUsed;\nexport const setEngine = m.setEngine;\nexport const setFips = m.setFips;\nexport const sign = m.sign;\nexport const subtle = m.subtle;\nexport const timingSafeEqual = m.timingSafeEqual;\nexport const verify = m.verify;\nexport const webcrypto = m.webcrypto;\n",
        // The socket family. Each is a lazy getter on `__aetoxBuiltins`, so a
        // module graph that imports one pays for it and a job that imports none
        // pays for nothing.
        "net" => "const m = globalThis.__aetoxBuiltins.net;\nexport default m;\nexport const Socket = m.Socket;\nexport const Server = m.Server;\nexport const Stream = m.Stream;\nexport const connect = m.connect;\nexport const createConnection = m.createConnection;\nexport const createServer = m.createServer;\nexport const isIP = m.isIP;\nexport const isIPv4 = m.isIPv4;\nexport const isIPv6 = m.isIPv6;\nexport const isIPInput = m.isIP;\nexport const BlockList = m.BlockList;\n\nexport const _tables = m._tables;\nexport const SocketAddress = m.SocketAddress;\nexport const getDefaultAutoSelectFamily = m.getDefaultAutoSelectFamily;\nexport const setDefaultAutoSelectFamily = m.setDefaultAutoSelectFamily;\nexport const getDefaultAutoSelectFamilyAttemptTimeout = m.getDefaultAutoSelectFamilyAttemptTimeout;\nexport const setDefaultAutoSelectFamilyAttemptTimeout = m.setDefaultAutoSelectFamilyAttemptTimeout;",
        "http" => "const m = globalThis.__aetoxBuiltins.http;\nexport default m;\nexport const Server = m.Server;\nexport const IncomingMessage = m.IncomingMessage;\nexport const ServerResponse = m.ServerResponse;\nexport const OutgoingMessage = m.ServerResponse;\nexport const ClientRequest = m.ClientRequest;\nexport const createServer = m.createServer;\nexport const request = m.request;\nexport const get = m.get;\nexport const STATUS_CODES = m.STATUS_CODES;\nexport const METHODS = m.METHODS;\nexport const validateHeaderName = m.validateHeaderName;\nexport const validateHeaderValue = m.validateHeaderValue;\nexport const maxHeaderSize = m.maxHeaderSize;\nexport const setMaxIdleHTTPParsers = m.setMaxIdleHTTPParsers;\n\nexport const Agent = m.Agent;\nexport const globalAgent = m.globalAgent;\nexport const _Conn = m._Conn;\nexport const _IncomingMessage = m._IncomingMessage;\nexport const _ServerResponse = m._ServerResponse;\nexport const WebSocket = m.WebSocket;",
        "https" => "const m = globalThis.__aetoxBuiltins.https;\nexport default m;\nexport const Server = m.Server;\nexport const createServer = m.createServer;\nexport const request = m.request;\nexport const get = m.get;\nexport const Agent = m.Agent;\nexport const globalAgent = m.globalAgent;\n",
        "tls" => "const m = globalThis.__aetoxBuiltins.tls;\nexport default m;\nexport const connect = m.connect;\nexport const createServer = m.createServer;\nexport const createSecureContext = m.createSecureContext;\nexport const TLSSocket = m.TLSSocket;\nexport const Server = m.Server;\nexport const SecureContext = m.SecureContext;\nexport const rootCertificates = m.rootCertificates;\nexport const DEFAULT_MIN_VERSION = m.DEFAULT_MIN_VERSION;\nexport const DEFAULT_MAX_VERSION = m.DEFAULT_MAX_VERSION;\n\nexport const checkServerIdentity = m.checkServerIdentity;\nexport const getCiphers = m.getCiphers;\nexport const CLIENT_RENEG_LIMIT = m.CLIENT_RENEG_LIMIT;\nexport const CLIENT_RENEG_WINDOW = m.CLIENT_RENEG_WINDOW;\nexport const DEFAULT_ECDH_CURVE = m.DEFAULT_ECDH_CURVE;\nexport const DEFAULT_CIPHERS = m.DEFAULT_CIPHERS;\nexport const convertALPNProtocols = m.convertALPNProtocols;",
        "child_process" => "const m = globalThis.__aetoxBuiltins.child_process;\nexport default m;\nexport const spawn = m.spawn;\nexport const spawnSync = m.spawnSync;\nexport const exec = m.exec;\nexport const execSync = m.execSync;\nexport const execFile = m.execFile;\nexport const execFileSync = m.execFileSync;\nexport const fork = m.fork;\nexport const ChildProcess = m.ChildProcess;\n",
        "zlib" => "const m = globalThis.__aetoxBuiltins.zlib;\nexport default m;\nexport const constants = m.constants;\nexport const crc32 = m.crc32;\nexport const deflate = m.deflate;\nexport const deflateSync = m.deflateSync;\nexport const inflate = m.inflate;\nexport const inflateSync = m.inflateSync;\nexport const deflateRaw = m.deflateRaw;\nexport const deflateRawSync = m.deflateRawSync;\nexport const inflateRaw = m.inflateRaw;\nexport const inflateRawSync = m.inflateRawSync;\nexport const gzip = m.gzip;\nexport const gzipSync = m.gzipSync;\nexport const gunzip = m.gunzip;\nexport const gunzipSync = m.gunzipSync;\nexport const unzip = m.unzip;\nexport const unzipSync = m.unzipSync;\nexport const brotliCompress = m.brotliCompress;\nexport const brotliCompressSync = m.brotliCompressSync;\nexport const brotliDecompress = m.brotliDecompress;\nexport const brotliDecompressSync = m.brotliDecompressSync;\nexport const createGzip = m.createGzip;\nexport const createGunzip = m.createGunzip;\nexport const createDeflate = m.createDeflate;\nexport const createInflate = m.createInflate;\nexport const createDeflateRaw = m.createDeflateRaw;\nexport const createInflateRaw = m.createInflateRaw;\nexport const createUnzip = m.createUnzip;\nexport const Zlib = m.Zlib;\n\nexport const createBrotliCompress = m.createBrotliCompress;\nexport const createBrotliDecompress = m.createBrotliDecompress;\nexport const Deflate = m.Deflate;\nexport const Inflate = m.Inflate;\nexport const Gzip = m.Gzip;\nexport const Gunzip = m.Gunzip;\nexport const DeflateRaw = m.DeflateRaw;\nexport const InflateRaw = m.InflateRaw;\nexport const Unzip = m.Unzip;\nexport const BrotliCompress = m.BrotliCompress;\nexport const BrotliDecompress = m.BrotliDecompress;",
        "v8" => "const m = globalThis.__aetoxBuiltins.v8;\nexport default m;\nexport const getHeapStatistics = m.getHeapStatistics;\nexport const getHeapSpaceStatistics = m.getHeapSpaceStatistics;\nexport const cachedDataVersionTag = m.cachedDataVersionTag;\nexport const setFlagsFromString = m.setFlagsFromString;\nexport const serialize = m.serialize;\nexport const deserialize = m.deserialize;\nexport const DefaultSerializer = m.DefaultSerializer;\nexport const DefaultDeserializer = m.DefaultDeserializer;\nexport const writeHeapSnapshot = m.writeHeapSnapshot;\nexport const takeCoverage = m.takeCoverage;\nexport const stopCoverage = m.stopCoverage;\nexport const startupSnapshot = m.startupSnapshot;\n\nexport const getHeapSnapshot = m.getHeapSnapshot;\nexport const queryObjects = m.queryObjects;\nexport const GCProfiler = m.GCProfiler;",
        "vm" => "const m = globalThis.__aetoxBuiltins.vm;\nexport default m;\nexport const runInThisContext = m.runInThisContext;\nexport const runInNewContext = m.runInNewContext;\nexport const runInContext = m.runInContext;\nexport const createContext = m.createContext;\nexport const isContext = m.isContext;\nexport const compileFunction = m.compileFunction;\nexport const Script = m.Script;\nexport const Module = m.Module;\nexport const SourceTextModule = m.SourceTextModule;\nexport const SyntheticModule = m.SyntheticModule;\nexport const measureMemory = m.measureMemory;\nexport const constants = m.constants;\n",
        "timers" => "const m = globalThis.__aetoxBuiltins.timers;\nexport default m;\nexport const setTimeout = m.setTimeout;\nexport const clearTimeout = m.clearTimeout;\nexport const setInterval = m.setInterval;\nexport const clearInterval = m.clearInterval;\nexport const setImmediate = m.setImmediate;\nexport const clearImmediate = m.clearImmediate;\nexport const promises = m.promises;\n",
        "timers/promises" => "const m = globalThis.__aetoxBuiltins['timers/promises'];\nexport default m;\nexport const setTimeout = m.setTimeout;\nexport const setImmediate = m.setImmediate;\nexport const setInterval = m.setInterval;\nexport const scheduler = m.scheduler;\n",
        "console" => "const m = globalThis.__aetoxBuiltins.console;\nexport default m;\nexport const console = m.console;\nexport const Console = m.Console;\nexport const clear = m.clear;\n\nexport const context = m.context;\nexport const createTask = m.createTask;\nexport const assert = m.assert;\nexport const count = m.count;\nexport const countReset = m.countReset;\nexport const debug = m.debug;\nexport const dir = m.dir;\nexport const dirxml = m.dirxml;\nexport const error = m.error;\nexport const group = m.group;\nexport const groupCollapsed = m.groupCollapsed;\nexport const groupEnd = m.groupEnd;\nexport const info = m.info;\nexport const log = m.log;\nexport const profile = m.profile;\nexport const profileEnd = m.profileEnd;\nexport const table = m.table;\nexport const time = m.time;\nexport const timeEnd = m.timeEnd;\nexport const timeLog = m.timeLog;\nexport const timeStamp = m.timeStamp;\nexport const trace = m.trace;\nexport const warn = m.warn;",
        "worker_threads" => "const m = globalThis.__aetoxBuiltins.worker_threads;\nexport default m;\nexport const isMainThread = m.isMainThread;\nexport const threadId = m.threadId;\nexport const workerData = m.workerData;\nexport const parentPort = m.parentPort;\nexport const resourceLimits = m.resourceLimits;\nexport const SHARE_ENV = m.SHARE_ENV;\nexport const Worker = m.Worker;\nexport const MessagePort = m.MessagePort;\nexport const MessageChannel = m.MessageChannel;\nexport const BroadcastChannel = m.BroadcastChannel;\nexport const receiveMessageOnPort = m.receiveMessageOnPort;\nexport const markAsUntransferable = m.markAsUntransferable;\nexport const moveMessagePortToContext = m.moveMessagePortToContext;\nexport const setEnvironmentData = m.setEnvironmentData;\nexport const getEnvironmentData = m.getEnvironmentData;\n\nexport const markAsUncloneable = m.markAsUncloneable;\nexport const isMarkedAsUntransferable = m.isMarkedAsUntransferable;\nexport const getHeapSnapshot = m.getHeapSnapshot;\nexport const threadName = m.threadName;\nexport const isInternalThread = m.isInternalThread;",
        "cluster" => "const m = globalThis.__aetoxBuiltins.cluster;\nexport default m;\nexport const isPrimary = m.isPrimary;\nexport const isMaster = m.isMaster;\nexport const isWorker = m.isWorker;\nexport const worker = m.worker;\nexport const workers = m.workers;\nexport const settings = m.settings;\nexport const fork = m.fork;\nexport const disconnect = m.disconnect;\nexport const setupPrimary = m.setupPrimary;\nexport const setupMaster = m.setupMaster;\n\nexport const _events = m._events;\nexport const _eventsCount = m._eventsCount;\nexport const _maxListeners = m._maxListeners;\nexport const SCHED_NONE = m.SCHED_NONE;\nexport const SCHED_RR = m.SCHED_RR;\nexport const schedulingPolicy = m.schedulingPolicy;",
        "stream/promises" => "const m = globalThis.__aetoxBuiltins['stream/promises'];\nexport default m;\nexport const pipeline = m.pipeline;\nexport const finished = m.finished;\n",
        "diagnostics_channel" => "const m = globalThis.__aetoxBuiltins.diagnostics_channel;\nexport default m;\nexport const channel = m.channel;\nexport const Channel = m.Channel;\nexport const subscribe = m.subscribe;\nexport const unsubscribe = m.unsubscribe;\nexport const hasSubscribers = m.hasSubscribers;\nexport const tracingChannel = m.tracingChannel;\n",
        "dns" => "const m = globalThis.__aetoxBuiltins.dns;\nexport default m;\nexport const lookup = m.lookup;\nexport const lookupService = m.lookupService;\nexport const resolve = m.resolve;\nexport const resolve4 = m.resolve4;\nexport const resolve6 = m.resolve6;\nexport const resolveAny = m.resolveAny;\nexport const resolveCname = m.resolveCname;\nexport const resolveMx = m.resolveMx;\nexport const resolveNs = m.resolveNs;\nexport const resolveSrv = m.resolveSrv;\nexport const resolveTxt = m.resolveTxt;\nexport const reverse = m.reverse;\nexport const promises = m.promises;\nexport const getServers = m.getServers;\nexport const setServers = m.setServers;\nexport const Resolver = m.Resolver;\n\nexport const lookupSync = m.lookupSync;\nexport const resolveCaa = m.resolveCaa;\nexport const resolvePtr = m.resolvePtr;\nexport const resolveSoa = m.resolveSoa;\nexport const resolveNaptr = m.resolveNaptr;\nexport const resolveTlsa = m.resolveTlsa;\nexport const getDefaultResultOrder = m.getDefaultResultOrder;\nexport const setDefaultResultOrder = m.setDefaultResultOrder;\nexport const ADDRCONFIG = m.ADDRCONFIG;\nexport const V4MAPPED = m.V4MAPPED;\nexport const ALL = m.ALL;\nexport const NODATA = m.NODATA;\nexport const FORMERR = m.FORMERR;\nexport const SERVFAIL = m.SERVFAIL;\nexport const NOTFOUND = m.NOTFOUND;\nexport const NOTIMP = m.NOTIMP;\nexport const REFUSED = m.REFUSED;\nexport const BADQUERY = m.BADQUERY;\nexport const BADNAME = m.BADNAME;\nexport const BADFAMILY = m.BADFAMILY;\nexport const BADRESP = m.BADRESP;\nexport const CONNREFUSED = m.CONNREFUSED;\nexport const TIMEOUT = m.TIMEOUT;\nexport const EOF = m.EOF;\nexport const FILE = m.FILE;\nexport const NOMEM = m.NOMEM;\nexport const DESTRUCTION = m.DESTRUCTION;\nexport const BADSTR = m.BADSTR;\nexport const BADFLAGS = m.BADFLAGS;\nexport const NONAME = m.NONAME;\nexport const BADHINTS = m.BADHINTS;\nexport const NOTINITIALIZED = m.NOTINITIALIZED;\nexport const LOADIPHLPAPI = m.LOADIPHLPAPI;\nexport const ADDRGETNETWORKPARAMS = m.ADDRGETNETWORKPARAMS;\nexport const CANCELLED = m.CANCELLED;",
        "dgram" => "const m = globalThis.__aetoxBuiltins.dgram;\nexport default m;\nexport const createSocket = m.createSocket;\nexport const Socket = m.Socket;\n\nexport const _tables = m._tables;",
        "http2" => "const m = globalThis.__aetoxBuiltins.http2;\nexport default m;\nexport const connect = m.connect;\nexport const createServer = m.createServer;\nexport const createSecureServer = m.createSecureServer;\nexport const Http2Session = m.Http2Session;\nexport const ServerHttp2Session = m.ServerHttp2Session;\nexport const ClientHttp2Session = m.ClientHttp2Session;\nexport const Http2Stream = m.Http2Stream;\nexport const ServerHttp2Stream = m.ServerHttp2Stream;\nexport const ClientHttp2Stream = m.ClientHttp2Stream;\nexport const Http2Server = m.Http2Server;\nexport const Http2SecureServer = m.Http2SecureServer;\nexport const Http2ServerRequest = m.Http2ServerRequest;\nexport const Http2ServerResponse = m.Http2ServerResponse;\nexport const constants = m.constants;\nexport const sensitiveHeaders = m.sensitiveHeaders;\nexport const getDefaultSettings = m.getDefaultSettings;\nexport const getPackedSettings = m.getPackedSettings;\nexport const getUnpackedSettings = m.getUnpackedSettings;\n",
        // `node:test` is plain JavaScript in the prelude; the shim is only the
        // named bindings a test file imports.
        "test" => "const m = globalThis.__aetoxBuiltins.test;\nexport default m;\nexport const test = m.test;\nexport const it = m.it;\nexport const describe = m.describe;\nexport const suite = m.suite;\nexport const before = m.before;\nexport const after = m.after;\nexport const beforeEach = m.beforeEach;\nexport const afterEach = m.afterEach;\nexport const mock = m.mock;\nexport const run = m.run;\n",
        "test/reporters" => "const m = globalThis.__aetoxBuiltins['test/reporters'];\nexport default m;\nexport const spec = m.spec;\nexport const tap = m.tap;\nexport const dot = m.dot;\n",
        // The constants table is 242 names; the default export is the whole of
        // it and the named ones here are what an `import { F_OK }` in the wild
        // asks for. A name that is not listed is still reachable through the
        // default, which is how the module is read anyway.
        "constants" => "const m = globalThis.__aetoxBuiltins.constants;\nexport default m;\nexport const F_OK = m.F_OK;\nexport const R_OK = m.R_OK;\nexport const W_OK = m.W_OK;\nexport const X_OK = m.X_OK;\nexport const O_RDONLY = m.O_RDONLY;\nexport const O_WRONLY = m.O_WRONLY;\nexport const O_RDWR = m.O_RDWR;\nexport const O_CREAT = m.O_CREAT;\nexport const O_TRUNC = m.O_TRUNC;\nexport const O_APPEND = m.O_APPEND;\nexport const O_EXCL = m.O_EXCL;\nexport const S_IFMT = m.S_IFMT;\nexport const S_IFREG = m.S_IFREG;\nexport const S_IFDIR = m.S_IFDIR;\nexport const COPYFILE_EXCL = m.COPYFILE_EXCL;\nexport const SSL_OP_ALL = m.SSL_OP_ALL;\n\nexport const COPYFILE_FICLONE = m.COPYFILE_FICLONE;\nexport const COPYFILE_FICLONE_FORCE = m.COPYFILE_FICLONE_FORCE;\nexport const DH_CHECK_P_NOT_PRIME = m.DH_CHECK_P_NOT_PRIME;\nexport const DH_CHECK_P_NOT_SAFE_PRIME = m.DH_CHECK_P_NOT_SAFE_PRIME;\nexport const DH_NOT_SUITABLE_GENERATOR = m.DH_NOT_SUITABLE_GENERATOR;\nexport const DH_UNABLE_TO_CHECK_GENERATOR = m.DH_UNABLE_TO_CHECK_GENERATOR;\nexport const E2BIG = m.E2BIG;\nexport const EACCES = m.EACCES;\nexport const EADDRINUSE = m.EADDRINUSE;\nexport const EADDRNOTAVAIL = m.EADDRNOTAVAIL;\nexport const EAFNOSUPPORT = m.EAFNOSUPPORT;\nexport const EAGAIN = m.EAGAIN;\nexport const EALREADY = m.EALREADY;\nexport const EBADF = m.EBADF;\nexport const EBADMSG = m.EBADMSG;\nexport const EBUSY = m.EBUSY;\nexport const ECANCELED = m.ECANCELED;\nexport const ECHILD = m.ECHILD;\nexport const ECONNABORTED = m.ECONNABORTED;\nexport const ECONNREFUSED = m.ECONNREFUSED;\nexport const ECONNRESET = m.ECONNRESET;\nexport const EDEADLK = m.EDEADLK;\nexport const EDESTADDRREQ = m.EDESTADDRREQ;\nexport const EDOM = m.EDOM;\nexport const EEXIST = m.EEXIST;\nexport const EFAULT = m.EFAULT;\nexport const EFBIG = m.EFBIG;\nexport const EHOSTUNREACH = m.EHOSTUNREACH;\nexport const EIDRM = m.EIDRM;\nexport const EILSEQ = m.EILSEQ;\nexport const EINPROGRESS = m.EINPROGRESS;\nexport const EINTR = m.EINTR;\nexport const EINVAL = m.EINVAL;\nexport const EIO = m.EIO;\nexport const EISCONN = m.EISCONN;\nexport const EISDIR = m.EISDIR;\nexport const ELOOP = m.ELOOP;\nexport const EMFILE = m.EMFILE;\nexport const EMLINK = m.EMLINK;\nexport const EMSGSIZE = m.EMSGSIZE;\nexport const ENAMETOOLONG = m.ENAMETOOLONG;\nexport const ENETDOWN = m.ENETDOWN;\nexport const ENETRESET = m.ENETRESET;\nexport const ENETUNREACH = m.ENETUNREACH;\nexport const ENFILE = m.ENFILE;\nexport const ENGINE_METHOD_ALL = m.ENGINE_METHOD_ALL;\nexport const ENGINE_METHOD_CIPHERS = m.ENGINE_METHOD_CIPHERS;\nexport const ENGINE_METHOD_DH = m.ENGINE_METHOD_DH;\nexport const ENGINE_METHOD_DIGESTS = m.ENGINE_METHOD_DIGESTS;\nexport const ENGINE_METHOD_DSA = m.ENGINE_METHOD_DSA;\nexport const ENGINE_METHOD_EC = m.ENGINE_METHOD_EC;\nexport const ENGINE_METHOD_NONE = m.ENGINE_METHOD_NONE;\nexport const ENGINE_METHOD_PKEY_ASN1_METHS = m.ENGINE_METHOD_PKEY_ASN1_METHS;\nexport const ENGINE_METHOD_PKEY_METHS = m.ENGINE_METHOD_PKEY_METHS;\nexport const ENGINE_METHOD_RAND = m.ENGINE_METHOD_RAND;\nexport const ENGINE_METHOD_RSA = m.ENGINE_METHOD_RSA;\nexport const ENOBUFS = m.ENOBUFS;\nexport const ENODATA = m.ENODATA;\nexport const ENODEV = m.ENODEV;\nexport const ENOENT = m.ENOENT;\nexport const ENOEXEC = m.ENOEXEC;\nexport const ENOLCK = m.ENOLCK;\nexport const ENOLINK = m.ENOLINK;\nexport const ENOMEM = m.ENOMEM;\nexport const ENOMSG = m.ENOMSG;\nexport const ENOPROTOOPT = m.ENOPROTOOPT;\nexport const ENOSPC = m.ENOSPC;\nexport const ENOSR = m.ENOSR;\nexport const ENOSTR = m.ENOSTR;\nexport const ENOSYS = m.ENOSYS;\nexport const ENOTCONN = m.ENOTCONN;\nexport const ENOTDIR = m.ENOTDIR;\nexport const ENOTEMPTY = m.ENOTEMPTY;\nexport const ENOTSOCK = m.ENOTSOCK;\nexport const ENOTSUP = m.ENOTSUP;\nexport const ENOTTY = m.ENOTTY;\nexport const ENXIO = m.ENXIO;\nexport const EOPNOTSUPP = m.EOPNOTSUPP;\nexport const EOVERFLOW = m.EOVERFLOW;\nexport const EPERM = m.EPERM;\nexport const EPIPE = m.EPIPE;\nexport const EPROTO = m.EPROTO;\nexport const EPROTONOSUPPORT = m.EPROTONOSUPPORT;\nexport const EPROTOTYPE = m.EPROTOTYPE;\nexport const ERANGE = m.ERANGE;\nexport const EROFS = m.EROFS;\nexport const ESPIPE = m.ESPIPE;\nexport const ESRCH = m.ESRCH;\nexport const ETIME = m.ETIME;\nexport const ETIMEDOUT = m.ETIMEDOUT;\nexport const ETXTBSY = m.ETXTBSY;\nexport const EWOULDBLOCK = m.EWOULDBLOCK;\nexport const EXDEV = m.EXDEV;\nexport const OPENSSL_VERSION_NUMBER = m.OPENSSL_VERSION_NUMBER;\nexport const POINT_CONVERSION_COMPRESSED = m.POINT_CONVERSION_COMPRESSED;\nexport const POINT_CONVERSION_HYBRID = m.POINT_CONVERSION_HYBRID;\nexport const POINT_CONVERSION_UNCOMPRESSED = m.POINT_CONVERSION_UNCOMPRESSED;\nexport const PRIORITY_ABOVE_NORMAL = m.PRIORITY_ABOVE_NORMAL;\nexport const PRIORITY_BELOW_NORMAL = m.PRIORITY_BELOW_NORMAL;\nexport const PRIORITY_HIGH = m.PRIORITY_HIGH;\nexport const PRIORITY_HIGHEST = m.PRIORITY_HIGHEST;\nexport const PRIORITY_LOW = m.PRIORITY_LOW;\nexport const PRIORITY_NORMAL = m.PRIORITY_NORMAL;\nexport const RSA_NO_PADDING = m.RSA_NO_PADDING;\nexport const RSA_PKCS1_OAEP_PADDING = m.RSA_PKCS1_OAEP_PADDING;\nexport const RSA_PKCS1_PADDING = m.RSA_PKCS1_PADDING;\nexport const RSA_PKCS1_PSS_PADDING = m.RSA_PKCS1_PSS_PADDING;\nexport const RSA_PSS_SALTLEN_AUTO = m.RSA_PSS_SALTLEN_AUTO;\nexport const RSA_PSS_SALTLEN_DIGEST = m.RSA_PSS_SALTLEN_DIGEST;\nexport const RSA_PSS_SALTLEN_MAX_SIGN = m.RSA_PSS_SALTLEN_MAX_SIGN;\nexport const RSA_X931_PADDING = m.RSA_X931_PADDING;\nexport const SIGABRT = m.SIGABRT;\nexport const SIGBREAK = m.SIGBREAK;\nexport const SIGFPE = m.SIGFPE;\nexport const SIGHUP = m.SIGHUP;\nexport const SIGILL = m.SIGILL;\nexport const SIGINT = m.SIGINT;\nexport const SIGKILL = m.SIGKILL;\nexport const SIGQUIT = m.SIGQUIT;\nexport const SIGSEGV = m.SIGSEGV;\nexport const SIGTERM = m.SIGTERM;\nexport const SIGWINCH = m.SIGWINCH;\nexport const SSL_OP_ALLOW_NO_DHE_KEX = m.SSL_OP_ALLOW_NO_DHE_KEX;\nexport const SSL_OP_ALLOW_UNSAFE_LEGACY_RENEGOTIATION = m.SSL_OP_ALLOW_UNSAFE_LEGACY_RENEGOTIATION;\nexport const SSL_OP_CIPHER_SERVER_PREFERENCE = m.SSL_OP_CIPHER_SERVER_PREFERENCE;\nexport const SSL_OP_CISCO_ANYCONNECT = m.SSL_OP_CISCO_ANYCONNECT;\nexport const SSL_OP_COOKIE_EXCHANGE = m.SSL_OP_COOKIE_EXCHANGE;\nexport const SSL_OP_CRYPTOPRO_TLSEXT_BUG = m.SSL_OP_CRYPTOPRO_TLSEXT_BUG;\nexport const SSL_OP_DONT_INSERT_EMPTY_FRAGMENTS = m.SSL_OP_DONT_INSERT_EMPTY_FRAGMENTS;\nexport const SSL_OP_LEGACY_SERVER_CONNECT = m.SSL_OP_LEGACY_SERVER_CONNECT;\nexport const SSL_OP_NO_COMPRESSION = m.SSL_OP_NO_COMPRESSION;\nexport const SSL_OP_NO_ENCRYPT_THEN_MAC = m.SSL_OP_NO_ENCRYPT_THEN_MAC;\nexport const SSL_OP_NO_QUERY_MTU = m.SSL_OP_NO_QUERY_MTU;\nexport const SSL_OP_NO_RENEGOTIATION = m.SSL_OP_NO_RENEGOTIATION;\nexport const SSL_OP_NO_SESSION_RESUMPTION_ON_RENEGOTIATION = m.SSL_OP_NO_SESSION_RESUMPTION_ON_RENEGOTIATION;\nexport const SSL_OP_NO_SSLv2 = m.SSL_OP_NO_SSLv2;\nexport const SSL_OP_NO_SSLv3 = m.SSL_OP_NO_SSLv3;\nexport const SSL_OP_NO_TICKET = m.SSL_OP_NO_TICKET;\nexport const SSL_OP_NO_TLSv1 = m.SSL_OP_NO_TLSv1;\nexport const SSL_OP_NO_TLSv1_1 = m.SSL_OP_NO_TLSv1_1;\nexport const SSL_OP_NO_TLSv1_2 = m.SSL_OP_NO_TLSv1_2;\nexport const SSL_OP_NO_TLSv1_3 = m.SSL_OP_NO_TLSv1_3;\nexport const SSL_OP_PRIORITIZE_CHACHA = m.SSL_OP_PRIORITIZE_CHACHA;\nexport const SSL_OP_TLS_ROLLBACK_BUG = m.SSL_OP_TLS_ROLLBACK_BUG;\nexport const S_IFCHR = m.S_IFCHR;\nexport const S_IFIFO = m.S_IFIFO;\nexport const S_IFLNK = m.S_IFLNK;\nexport const S_IRUSR = m.S_IRUSR;\nexport const S_IWUSR = m.S_IWUSR;\nexport const TLS1_1_VERSION = m.TLS1_1_VERSION;\nexport const TLS1_2_VERSION = m.TLS1_2_VERSION;\nexport const TLS1_3_VERSION = m.TLS1_3_VERSION;\nexport const TLS1_VERSION = m.TLS1_VERSION;\nexport const UV_DIRENT_BLOCK = m.UV_DIRENT_BLOCK;\nexport const UV_DIRENT_CHAR = m.UV_DIRENT_CHAR;\nexport const UV_DIRENT_DIR = m.UV_DIRENT_DIR;\nexport const UV_DIRENT_FIFO = m.UV_DIRENT_FIFO;\nexport const UV_DIRENT_FILE = m.UV_DIRENT_FILE;\nexport const UV_DIRENT_LINK = m.UV_DIRENT_LINK;\nexport const UV_DIRENT_SOCKET = m.UV_DIRENT_SOCKET;\nexport const UV_DIRENT_UNKNOWN = m.UV_DIRENT_UNKNOWN;\nexport const UV_FS_COPYFILE_EXCL = m.UV_FS_COPYFILE_EXCL;\nexport const UV_FS_COPYFILE_FICLONE = m.UV_FS_COPYFILE_FICLONE;\nexport const UV_FS_COPYFILE_FICLONE_FORCE = m.UV_FS_COPYFILE_FICLONE_FORCE;\nexport const UV_FS_O_FILEMAP = m.UV_FS_O_FILEMAP;\nexport const UV_FS_SYMLINK_DIR = m.UV_FS_SYMLINK_DIR;\nexport const UV_FS_SYMLINK_JUNCTION = m.UV_FS_SYMLINK_JUNCTION;\nexport const WSAEACCES = m.WSAEACCES;\nexport const WSAEADDRINUSE = m.WSAEADDRINUSE;\nexport const WSAEADDRNOTAVAIL = m.WSAEADDRNOTAVAIL;\nexport const WSAEAFNOSUPPORT = m.WSAEAFNOSUPPORT;\nexport const WSAEALREADY = m.WSAEALREADY;\nexport const WSAEBADF = m.WSAEBADF;\nexport const WSAECANCELLED = m.WSAECANCELLED;\nexport const WSAECONNABORTED = m.WSAECONNABORTED;\nexport const WSAECONNREFUSED = m.WSAECONNREFUSED;\nexport const WSAECONNRESET = m.WSAECONNRESET;\nexport const WSAEDESTADDRREQ = m.WSAEDESTADDRREQ;\nexport const WSAEDISCON = m.WSAEDISCON;\nexport const WSAEDQUOT = m.WSAEDQUOT;\nexport const WSAEFAULT = m.WSAEFAULT;\nexport const WSAEHOSTDOWN = m.WSAEHOSTDOWN;\nexport const WSAEHOSTUNREACH = m.WSAEHOSTUNREACH;\nexport const WSAEINPROGRESS = m.WSAEINPROGRESS;\nexport const WSAEINTR = m.WSAEINTR;\nexport const WSAEINVAL = m.WSAEINVAL;\nexport const WSAEINVALIDPROCTABLE = m.WSAEINVALIDPROCTABLE;\nexport const WSAEINVALIDPROVIDER = m.WSAEINVALIDPROVIDER;\nexport const WSAEISCONN = m.WSAEISCONN;\nexport const WSAELOOP = m.WSAELOOP;\nexport const WSAEMFILE = m.WSAEMFILE;\nexport const WSAEMSGSIZE = m.WSAEMSGSIZE;\nexport const WSAENAMETOOLONG = m.WSAENAMETOOLONG;\nexport const WSAENETDOWN = m.WSAENETDOWN;\nexport const WSAENETRESET = m.WSAENETRESET;\nexport const WSAENETUNREACH = m.WSAENETUNREACH;\nexport const WSAENOBUFS = m.WSAENOBUFS;\nexport const WSAENOMORE = m.WSAENOMORE;\nexport const WSAENOPROTOOPT = m.WSAENOPROTOOPT;\nexport const WSAENOTCONN = m.WSAENOTCONN;\nexport const WSAENOTEMPTY = m.WSAENOTEMPTY;\nexport const WSAENOTSOCK = m.WSAENOTSOCK;\nexport const WSAEOPNOTSUPP = m.WSAEOPNOTSUPP;\nexport const WSAEPFNOSUPPORT = m.WSAEPFNOSUPPORT;\nexport const WSAEPROCLIM = m.WSAEPROCLIM;\nexport const WSAEPROTONOSUPPORT = m.WSAEPROTONOSUPPORT;\nexport const WSAEPROTOTYPE = m.WSAEPROTOTYPE;\nexport const WSAEPROVIDERFAILEDINIT = m.WSAEPROVIDERFAILEDINIT;\nexport const WSAEREFUSED = m.WSAEREFUSED;\nexport const WSAEREMOTE = m.WSAEREMOTE;\nexport const WSAESHUTDOWN = m.WSAESHUTDOWN;\nexport const WSAESOCKTNOSUPPORT = m.WSAESOCKTNOSUPPORT;\nexport const WSAESTALE = m.WSAESTALE;\nexport const WSAETIMEDOUT = m.WSAETIMEDOUT;\nexport const WSAETOOMANYREFS = m.WSAETOOMANYREFS;\nexport const WSAEUSERS = m.WSAEUSERS;\nexport const WSAEWOULDBLOCK = m.WSAEWOULDBLOCK;\nexport const WSANOTINITIALISED = m.WSANOTINITIALISED;\nexport const WSASERVICE_NOT_FOUND = m.WSASERVICE_NOT_FOUND;\nexport const WSASYSCALLFAILURE = m.WSASYSCALLFAILURE;\nexport const WSASYSNOTREADY = m.WSASYSNOTREADY;\nexport const WSATYPE_NOT_FOUND = m.WSATYPE_NOT_FOUND;\nexport const WSAVERNOTSUPPORTED = m.WSAVERNOTSUPPORTED;\nexport const WSA_E_CANCELLED = m.WSA_E_CANCELLED;\nexport const WSA_E_NO_MORE = m.WSA_E_NO_MORE;\nexport const defaultCoreCipherList = m.defaultCoreCipherList;",
        "punycode" => "const m = globalThis.__aetoxBuiltins.punycode;\nexport default m;\nexport const version = m.version;\nexport const ucs2 = m.ucs2;\nexport const decode = m.decode;\nexport const encode = m.encode;\nexport const toASCII = m.toASCII;\nexport const toUnicode = m.toUnicode;\n",
        "domain" => "const m = globalThis.__aetoxBuiltins.domain;\nexport default m;\nexport const Domain = m.Domain;\nexport const create = m.create;\nexport const createDomain = m.createDomain;\nexport const active = m.active;\nexport const _stack = m._stack;\n",
        "assert/strict" => "const m = globalThis.__aetoxBuiltins['assert/strict'];\nexport default m;\nexport const ok = m.ok;\nexport const fail = m.fail;\nexport const equal = m.equal;\nexport const notEqual = m.notEqual;\nexport const strictEqual = m.strictEqual;\nexport const notStrictEqual = m.notStrictEqual;\nexport const deepEqual = m.deepEqual;\nexport const deepStrictEqual = m.deepStrictEqual;\nexport const notDeepStrictEqual = m.notDeepStrictEqual;\nexport const throws = m.throws;\nexport const doesNotThrow = m.doesNotThrow;\nexport const rejects = m.rejects;\nexport const match = m.match;\nexport const ifError = m.ifError;\nexport const AssertionError = m.AssertionError;\nexport const strict = m.strict;\n",
        "path/posix" => "const m = globalThis.__aetoxBuiltins['path/posix'];\nexport default m;\nexport const join = m.join;\nexport const resolve = m.resolve;\nexport const dirname = m.dirname;\nexport const basename = m.basename;\nexport const extname = m.extname;\nexport const sep = m.sep;\nexport const delimiter = m.delimiter;\nexport const posix = m.posix;\nexport const win32 = m.win32;\nexport const normalize = m.normalize;\nexport const isAbsolute = m.isAbsolute;\nexport const relative = m.relative;\nexport const parse = m.parse;\n",
        "path/win32" => "const m = globalThis.__aetoxBuiltins['path/win32'];\nexport default m;\nexport const join = m.join;\nexport const resolve = m.resolve;\nexport const dirname = m.dirname;\nexport const basename = m.basename;\nexport const extname = m.extname;\nexport const sep = m.sep;\nexport const delimiter = m.delimiter;\nexport const posix = m.posix;\nexport const win32 = m.win32;\nexport const normalize = m.normalize;\nexport const isAbsolute = m.isAbsolute;\nexport const relative = m.relative;\nexport const parse = m.parse;\n",
        "dns/promises" => "const m = globalThis.__aetoxBuiltins['dns/promises'];\nexport default m;\nexport const Resolver = m.Resolver;\nexport const lookup = m.lookup;\nexport const lookupService = m.lookupService;\nexport const resolve = m.resolve;\nexport const resolve4 = m.resolve4;\nexport const resolve6 = m.resolve6;\nexport const resolveAny = m.resolveAny;\nexport const resolveCaa = m.resolveCaa;\nexport const resolveCname = m.resolveCname;\nexport const resolveMx = m.resolveMx;\nexport const resolveNaptr = m.resolveNaptr;\nexport const resolveNs = m.resolveNs;\nexport const resolvePtr = m.resolvePtr;\nexport const resolveSoa = m.resolveSoa;\nexport const resolveSrv = m.resolveSrv;\nexport const resolveTlsa = m.resolveTlsa;\nexport const resolveTxt = m.resolveTxt;\nexport const reverse = m.reverse;\nexport const getServers = m.getServers;\nexport const setServers = m.setServers;\nexport const getDefaultResultOrder = m.getDefaultResultOrder;\nexport const setDefaultResultOrder = m.setDefaultResultOrder;\nexport const NODATA = m.NODATA;\nexport const NOTFOUND = m.NOTFOUND;\nexport const SERVFAIL = m.SERVFAIL;\nexport const TIMEOUT = m.TIMEOUT;\n",
        "readline/promises" => "const m = globalThis.__aetoxBuiltins['readline/promises'];\nexport default m;\nexport const Interface = m.Interface;\nexport const Readline = m.Readline;\nexport const createInterface = m.createInterface;\n",
        _ => "",
    }
}

fn load_one<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    abs: &Path,
    entry_spelling: Option<&str>,
) -> Option<v8::Local<'s, v8::Module>> {
    let j = job();
    if let Some(g) = j.modules.borrow().get(abs) {
        return Some(v8::Local::new(scope, g));
    }
    let builtin = abs
        .to_str()
        .and_then(|s| s.strip_prefix("builtin:"))
        .map(|s| s.to_string());
    let (display, source) = if let Some(name) = builtin {
        (format!("node:{}", name), builtin_source(&name).to_string())
    } else {
        let is_entry = entry_spelling.is_some();
        let display = loader::display_name(abs, &j.cwd, entry_spelling, is_entry);
        if let Some(bundled) = virtual_source(abs) {
            (display, bundled)
        } else if loader::format_of(abs) == loader::Format::Cjs {
            {
                let s = cjs_wrapper_source(scope, abs)?;
                (display, s)
            }
        } else {
        if !is_entry && !j.allow_module(abs) {
            let msg = j.denied("fs", &abs.display().to_string());
            throw_code(scope, &msg, &msg);
            return None;
        }
        let t_read = std::time::Instant::now();
        let read = std::fs::read_to_string(abs);
        j.read_ms
            .set(j.read_ms.get() + t_read.elapsed().as_secs_f64() * 1000.0);
        let raw = match read {
            Ok(s) => s,
            Err(e) => {
                throw_code(
                    scope,
                    "module:not-found",
                    &format!("Cannot read {}: {}", abs.display(), e),
                );
                return None;
            }
        };
        let ext = abs
            .extension()
            .map(|e| e.to_string_lossy().to_string())
            .unwrap_or_default();
        let stripped = if matches!(ext.as_str(), "ts" | "mts" | "tsx") {
            match transform::transform(&raw, abs, &display) {
                Ok(s) => s,
                Err(e) => {
                    throw_full(
                        scope,
                        &e.code(),
                        &e.detail,
                        Some((display.clone(), e.line, e.col)),
                    );
                    return None;
                }
            }
        } else {
            raw
        };
        (display, stripped)
        }
    };

    // `--coverage` measures offsets into this exact text, so it is this text
    // that has to be handed to the report: a .ts file's coverage is its
    // transform's, and re-reading the file would put every line elsewhere.
    crate::coverage::note_source(&display, &source);
    let sid = j.next_sid.get();
    j.next_sid.set(sid + 1);
    let src = v8::String::new(scope, &source)?;
    let name = v8::String::new(scope, &display)?;
    let origin = v8::ScriptOrigin::new(
        scope, name.into(), 0, 0, false, sid, None, false, false, true, None,
    );
    // The key is the text V8 is about to see: a `.ts` file's transform is part
    // of it, which is what makes the entry valid for the JavaScript this job
    // actually compiled.
    let cache_key = crate::codecache::enabled()
        .then(|| crate::codecache::key(&source, "esm", j.deterministic));
    let compiled = {
        v8::tc_scope!(let tc, scope);
        let cached = cache_key.as_deref().and_then(crate::codecache::load);
        let mut source_ = match &cached {
            Some(bytes) => v8::script_compiler::Source::new_with_cached_data(
                src,
                Some(&origin),
                v8::CachedData::new(bytes),
            ),
            None => v8::script_compiler::Source::new(src, Some(&origin)),
        };
        let opts = if cached.is_some() {
            v8::script_compiler::CompileOptions::ConsumeCodeCache
        } else {
            v8::script_compiler::CompileOptions::NoCompileOptions
        };
        let t_compile = std::time::Instant::now();
        match v8::script_compiler::compile_module2(
            tc,
            &mut source_,
            opts,
            v8::script_compiler::NoCacheReason::NoReason,
        ) {
            Some(m) => {
                j.compile_ms
                    .set(j.compile_ms.get() + t_compile.elapsed().as_secs_f64() * 1000.0);
                j.module_count.set(j.module_count.get() + 1);
                // Nothing cached, or V8 threw the entry away (`rejected`):
                // either way this module's bytecode is what the next job wants.
                let rejected = source_
                    .get_cached_data()
                    .map(|c| c.rejected())
                    .unwrap_or(false);
                if let Some(k) = &cache_key {
                    if cached.is_none() || rejected {
                        let u = m.get_unbound_module_script(tc);
                        if let Some(cc) = u.create_code_cache() {
                            crate::codecache::store(k.clone(), &cc);
                        }
                    }
                }
                Ok(m)
            }
            None => Err(caught(tc)),
        }
    };
    let module = match compiled {
        Ok(m) => m,
        Err(mut c) => {
            if c.file.is_none() {
                c.file = Some(display.clone());
            }
            throw_full(scope, &c.code, &c.message, c.file.map(|f| (f, c.line, c.col)));
            return None;
        }
    };
    j.mod_ids.borrow_mut().insert(sid, abs.to_path_buf());
    j.abs_by_display
        .borrow_mut()
        .insert(display, abs.to_path_buf());
    j.modules
        .borrow_mut()
        .insert(abs.to_path_buf(), v8::Global::new(scope, module));
    Some(module)
}

fn importer_of<'s>(
    scope: &v8::PinScope<'s, '_>,
    module: v8::Local<'s, v8::Module>,
) -> Option<PathBuf> {
    let j = job();
    let mods = j.modules.borrow();
    for (p, g) in mods.iter() {
        let m = v8::Local::new(scope, g);
        if m == module {
            return Some(p.clone());
        }
    }
    None
}

pub unsafe extern "C" fn import_meta_cb(
    context: v8::Local<v8::Context>,
    module: v8::Local<v8::Module>,
    meta: v8::Local<v8::Object>,
) {
    v8::callback_scope!(unsafe scope, context);
    v8::scope!(let scope, scope);
    let abs = importer_of(scope, module);
    let url = match abs {
        Some(p) => crate::host::file_url(&p),
        None => String::new(),
    };
    if let (Some(k), Some(v)) = (v8::String::new(scope, "url"), v8::String::new(scope, &url)) {
        let _ = meta.set(scope, k.into(), v.into());
    }
}

fn error_value<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    code: &str,
    msg: &str,
) -> v8::Local<'s, v8::Value> {
    let m = v8::String::new(scope, msg).unwrap();
    let err = v8::Exception::error(scope, m);
    if let Ok(o) = v8::Local::<v8::Object>::try_from(err) {
        if let (Some(k), Some(v)) = (
            v8::String::new(scope, "code"),
            v8::String::new(scope, code),
        ) {
            let _ = o.set(scope, k.into(), v.into());
        }
    }
    err
}

pub fn dyn_import_cb<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    _hdo: v8::Local<'s, v8::Data>,
    resource: v8::Local<'s, v8::Value>,
    specifier: v8::Local<'s, v8::String>,
    _attrs: v8::Local<'s, v8::FixedArray>,
) -> Option<v8::Local<'s, v8::Promise>> {
    let j = job();
    if crate::host::heap_stop_js(scope, j) {
        return None;
    }
    let name = js_str(scope, resource);
    let importer = j.abs_by_display.borrow().get(&name).cloned();
    let spec = specifier.to_rust_string_lossy(scope);
    let resolver = v8::PromiseResolver::new(scope)?;
    let promise = resolver.get_promise(scope);
    let abs = match loader::resolve(&spec, importer.as_deref(), &j.cwd, &j.store) {
        Ok(Resolved::Builtin(b)) => PathBuf::from(format!("builtin:{}", b)),
        Ok(Resolved::File(p)) => p,
        Err(_) => {
            let msg = loader::unimplemented(&spec)
                .unwrap_or_else(|| format!("Cannot find module '{}' imported from {}", spec, name));
            let e = error_value(scope, &resolve_code(&spec), &msg);
            resolver.reject(scope, e);
            return Some(promise);
        }
    };
    let mut rej: Option<v8::Local<'s, v8::Value>> = None;
    let module = {
        v8::tc_scope!(let tc, scope);
        match load_one(tc, &abs, None) {
            None => {
                rej = tc.exception();
                None
            }
            Some(m) => match m.instantiate_module(tc, resolve_cb) {
                Some(true) => Some(m),
                _ => {
                    rej = tc.exception();
                    None
                }
            },
        }
    };
    if let Some(e) = rej {
        resolver.reject(scope, e);
        return Some(promise);
    }
    let Some(module) = module else {
        let e = error_value(scope, "internal", "module could not be loaded");
        resolver.reject(scope, e);
        return Some(promise);
    };
    let mut rej2: Option<v8::Local<'s, v8::Value>> = None;
    let value = {
        v8::tc_scope!(let tc, scope);
        match module.evaluate(tc) {
            Some(v) => Some(v),
            None => {
                rej2 = tc.exception();
                None
            }
        }
    };
    if let Some(e) = rej2 {
        resolver.reject(scope, e);
        return Some(promise);
    }
    let Some(value) = value else {
        let e = error_value(scope, "internal", "module could not be evaluated");
        resolver.reject(scope, e);
        return Some(promise);
    };
    let ns = module.get_module_namespace();
    match v8::Local::<v8::Promise>::try_from(value) {
        Ok(p) => {
            j.pending.borrow_mut().push(crate::host::Pending {
                resolver: v8::Global::new(scope, resolver),
                ns: v8::Global::new(scope, ns),
                promise: v8::Global::new(scope, p),
            });
        }
        Err(_) => {
            resolver.resolve(scope, ns);
        }
    }
    Some(promise)
}

fn resolve_cb<'s>(
    context: v8::Local<'s, v8::Context>,
    specifier: v8::Local<'s, v8::String>,
    _attrs: v8::Local<'s, v8::FixedArray>,
    referrer: v8::Local<'s, v8::Module>,
) -> Option<v8::Local<'s, v8::Module>> {
    v8::callback_scope!(unsafe scope, context);
    let j = job();
    // Resolve and load are timed apart: the earlier timer wrapped both, so
    // "resolve per file" (RUN-02 T1) was reporting the module's read and
    // compile and could not see a resolve cache at all.
    let t_resolve = std::time::Instant::now();
    let spec = specifier.to_rust_string_lossy(scope);
    let importer_abs = importer_of(scope, referrer);
    let resolved = loader::resolve(&spec, importer_abs.as_deref(), &j.cwd, &j.store);
    j.resolve_ms
        .set(j.resolve_ms.get() + t_resolve.elapsed().as_secs_f64() * 1000.0);
    j.resolve_count.set(j.resolve_count.get() + 1);
    let t_load = std::time::Instant::now();
    let out = match resolved {
        Ok(Resolved::Builtin(b)) => load_one(scope, Path::new(&format!("builtin:{}", b)), None),
        Ok(Resolved::File(p)) => load_one(scope, &p, None),
        Err(_) => {
            // The display name costs a scan of every module seen so far, so it
            // is built only on the path that turns it into an error message.
            let importer_display = importer_abs
                .as_ref()
                .and_then(|p| {
                    j.abs_by_display
                        .borrow()
                        .iter()
                        .find(|(_, v)| *v == p)
                        .map(|(k, _)| k.clone())
                })
                .unwrap_or_else(|| "<entry>".into());
            let msg = loader::unimplemented(&spec).unwrap_or_else(|| {
                format!(
                    "Cannot find module '{}' imported from {}",
                    spec, importer_display
                )
            });
            throw_code(scope, &resolve_code(&spec), &msg);
            None
        }
    };
    j.load_ms
        .set(j.load_ms.get() + t_load.elapsed().as_secs_f64() * 1000.0);
    out
}

/// The code a resolver failure carries. A `node:` module this runtime does not
/// ship is its own class: "not found" points at fetching a package, which
/// cannot fix it, and the caller needs to tell the two apart.
fn resolve_code(spec: &str) -> String {
    if loader::unimplemented(spec).is_some() {
        format!("unimplemented:{}", spec)
    } else {
        "module:not-found".into()
    }
}

/// The machine code for "this module lacks that export": the one failure a UI
/// turns into a "run with node" button without reading English. V8's message
/// names the module and the export, and both are already in it — the code is
/// that pair, in a shape a caller can branch on:
/// `unimplemented:export:node:fs#copyFileSync`.
fn missing_export_code(text: &str) -> Option<String> {
    let i = text.find("The requested module '")?;
    let rest = &text[i + "The requested module '".len()..];
    let j = rest.find('\'')?;
    let spec = &rest[..j];
    let bare = spec.strip_prefix("node:").unwrap_or(spec);
    if !loader::BUILTINS.contains(&bare) {
        return None;
    }
    let after = &rest[j..];
    let k = after.find("does not provide an export named '")?;
    let tail = &after[k + "does not provide an export named '".len()..];
    let m = tail.find('\'')?;
    Some(format!("unimplemented:export:{}#{}", spec, &tail[..m]))
}

/// V8 names the export a builtin does not carry but not the way out. When the
/// module it names is one of ours, the way out is Node, so the sentence is
/// added: `import { copyFileSync } from 'node:fs'` is the shape a caller meets
/// when the API is real in Node and absent here.
fn with_node_alternative(text: &str) -> String {
    let Some(i) = text.find("The requested module '") else {
        return text.to_string();
    };
    if !text.contains("does not provide an export named") {
        return text.to_string();
    }
    let rest = &text[i + "The requested module '".len()..];
    let Some(j) = rest.find('\'') else {
        return text.to_string();
    };
    let spec = &rest[..j];
    let bare = spec.strip_prefix("node:").unwrap_or(spec);
    if !loader::BUILTINS.contains(&bare) {
        return text.to_string();
    }
    format!("{} — run with node: node <entry>", text)
}

// ---- error description ---------------------------------------------------

pub fn caught(tc: &mut v8::PinnedRef<'_, v8::TryCatch<v8::HandleScope>>) -> Caught {
    let Some(exc) = tc.exception() else {
        return Caught::plain("unknown error".into());
    };
    let mut c = describe(tc, exc);
    if c.file.is_none() {
        if let Some(msg) = tc.message() {
            let file = msg
                .get_script_resource_name(tc)
                .and_then(|v| v.to_string(tc))
                .map(|s| s.to_rust_string_lossy(tc))
                .filter(|f| !f.is_empty() && f != "undefined");
            let line = msg.get_line_number(tc).unwrap_or(0) as u32;
            let col = msg.get_start_column() as u32 + 1;
            if let Some(f) = file {
                if !f.starts_with("<aetox") {
                    // A transformed `.ts` file: the line V8 counted is in the
                    // JavaScript this host compiled, not in the source.
                    let (line, col) = transform::remap(&f, line, col).unwrap_or((line, col));
                    c.file = Some(f);
                    c.line = line;
                    c.col = col;
                }
            }
        }
    }
    c
}

pub fn describe(scope: &v8::PinScope, exc: v8::Local<v8::Value>) -> Caught {
    let mut name = String::new();
    let mut message = String::new();
    let mut code = String::new();
    let mut loc: Option<(String, u32, u32)> = None;
    if let Ok(obj) = v8::Local::<v8::Object>::try_from(exc) {
        if let Some(n) = get_prop(scope, obj, "name") {
            if n.is_string() {
                name = js_str(scope, n);
            }
        }
        if let Some(m) = get_prop(scope, obj, "message") {
            if m.is_string() {
                message = js_str(scope, m);
            }
        }
        if let Some(c) = get_prop(scope, obj, "code") {
            if c.is_string() {
                code = js_str(scope, c);
            }
        }
        if let Some(l) = get_prop(scope, obj, "__aetoxLoc") {
            if let Ok(o) = v8::Local::<v8::Object>::try_from(l) {
                let f = get_prop(scope, o, "file")
                    .filter(|v: &v8::Local<v8::Value>| v.is_string())
                    .map(|v| js_str(scope, v))
                    .unwrap_or_default();
                let ln = get_prop(scope, o, "line")
                    .and_then(|v: v8::Local<v8::Value>| v.number_value(scope))
                    .unwrap_or(0.0) as u32;
                let cl = get_prop(scope, o, "col")
                    .and_then(|v: v8::Local<v8::Value>| v.number_value(scope))
                    .unwrap_or(0.0) as u32;
                if !f.is_empty() {
                    loc = Some((f, ln, cl));
                }
            }
        }
        if loc.is_none() {
            loc = loc_from_stack(scope, obj);
        }
    }
    // A frame says where it ran in the code V8 compiled. For a transformed
    // `.ts` file that is not where the person wrote it.
    if let Some((f, l, cl)) = loc.as_ref() {
        if let Some((l, cl)) = transform::remap(f, *l, *cl) {
            loc = Some((f.clone(), l, cl));
        }
    }
    if name.is_empty() && message.is_empty() {
        message = js_str(scope, exc);
    }
    let text = match (name.is_empty(), message.is_empty()) {
        (true, _) => message.clone(),
        (false, true) => name.clone(),
        (false, false) => format!("{}: {}", name, message),
    };
    let text = with_node_alternative(&text);
    let known = code.starts_with("denied: ")
        || code.starts_with("unimplemented:")
        || code.starts_with("unsupported-syntax:")
        || matches!(code.as_str(), "module:not-found" | "canceled" | "internal");
    let final_code = if known {
        code.clone()
    } else if message.starts_with("denied: ") {
        message.clone()
    } else if let Some(c) = missing_export_code(&text) {
        c
    } else {
        "error".to_string()
    };
    match loc {
        Some((f, l, c)) => Caught {
            code: final_code,
            message: text,
            file: Some(f),
            line: l,
            col: c,
        },
        None => Caught {
            code: final_code,
            message: text,
            file: None,
            line: 0,
            col: 0,
        },
    }
}

fn loc_from_stack(
    scope: &v8::PinScope,
    obj: v8::Local<v8::Object>,
) -> Option<(String, u32, u32)> {
    let st = get_prop(scope, obj, "stack")?;
    if !st.is_string() {
        return None;
    }
    let s = js_str(scope, st);
    for line in s.lines().skip(1) {
        let t = line.trim();
        let Some(rest) = t.strip_prefix("at ") else {
            continue;
        };
        let inner = match rest.find('(') {
            Some(i) => {
                let j = rest.rfind(')')?;
                &rest[i + 1..j]
            }
            None => rest,
        };
        if let Some(loc) = parse_pos(inner) {
            return Some(loc);
        }
    }
    None
}

fn parse_pos(s: &str) -> Option<(String, u32, u32)> {
    let mut it = s.rsplitn(3, ':');
    let col: u32 = it.next()?.trim().parse().ok()?;
    let line: u32 = it.next()?.trim().parse().ok()?;
    let file = it.next()?.to_string();
    if file.is_empty() || file.starts_with("<aetox") || file.starts_with("node:") {
        return None;
    }
    Some((file, line, col))
}

// ---- event loop ----------------------------------------------------------

/// What draining the socket queue produced. `Stop` is the event loop's answer:
/// either an outcome to hand back (Some) or "the job ended" (None).
enum NetDrain {
    Idle,
    Stop(Option<serde_json::Value>),
}

/// Hand every queued socket event to `globalThis.__aetoxNetEvent(id, kind,
/// data)`, on the JS thread, in the loop. The bytes cross as a latin1 string —
/// one byte per char — which is the same convention `latin1()` and
/// `raw_bytes()` already use for fs, so no encoding can be applied twice.
fn drain_net(scope: &mut v8::PinScope, j: &Job) -> NetDrain {
    while j.net.queued() {
        let Some(ev) = j.net.pop() else { break };
        let global = scope.get_current_context().global(scope);
        let Some(f) = get_prop(scope, global, "__aetoxNetEvent") else {
            continue;
        };
        let Ok(f) = v8::Local::<v8::Function>::try_from(f) else {
            continue;
        };
        let id = v8::Number::new(scope, ev.id as f64);
        let Some(kind) = v8::String::new(scope, ev.kind) else {
            continue;
        };
        // One byte is one character, and the string is made straight from the
        // bytes: `String::new` would decode UTF-8, which is wrong for binary
        // data and scans every byte to do it.
        let Some(data) = v8::String::new_from_one_byte(scope, &ev.data, v8::NewStringType::Normal)
        else {
            continue;
        };
        let res = {
            v8::tc_scope!(let tc, scope);
            match f.call(tc, global.into(), &[id.into(), kind.into(), data.into()]) {
                Some(_) => Ok(()),
                None => Err(caught(tc)),
            }
        };
        if let Err(c) = res {
            if j.exit_code.get().is_some() {
                return NetDrain::Stop(None);
            }
            if let Some(k) = killed_check(j) {
                return NetDrain::Stop(Some(k));
            }
            return NetDrain::Stop(Some(j.error_event(c)));
        }
    }
    NetDrain::Idle
}

/// The file-operation half of the same boundary: `globalThis.__aetoxIoEvent(id,
/// kind, data)`, called on the isolate thread in the loop. Same latin1
/// convention as `drain_net`, so bytes cross one for one.
fn drain_io(scope: &mut v8::PinScope, j: &Job) -> NetDrain {
    while j.io.queued() {
        let Some(ev) = j.io.pop() else { break };
        let global = scope.get_current_context().global(scope);
        let Some(f) = get_prop(scope, global, "__aetoxIoEvent") else {
            continue;
        };
        let Ok(f) = v8::Local::<v8::Function>::try_from(f) else {
            continue;
        };
        let id = v8::Number::new(scope, ev.id as f64);
        let Some(kind) = v8::String::new(scope, ev.kind) else {
            continue;
        };
        // One byte is one character here too, and made from the bytes directly
        // rather than decoded as UTF-8 and scanned.
        let Some(data) = v8::String::new_from_one_byte(scope, &ev.data, v8::NewStringType::Normal)
        else {
            continue;
        };
        let res = {
            v8::tc_scope!(let tc, scope);
            match f.call(tc, global.into(), &[id.into(), kind.into(), data.into()]) {
                Some(_) => Ok(()),
                None => Err(caught(tc)),
            }
        };
        if let Err(c) = res {
            if j.exit_code.get().is_some() {
                return NetDrain::Stop(None);
            }
            if let Some(k) = killed_check(j) {
                return NetDrain::Stop(Some(k));
            }
            return NetDrain::Stop(Some(j.error_event(c)));
        }
        j.pumped.set(j.pumped.get() + 1);
    }
    NetDrain::Idle
}

// ---- rejections nobody took ----------------------------------------------
//
// A promise rejected with no handler is a job that stops making progress with
// nothing to show for it: the `await` that was going to continue is gone, and
// in Node the process says so and exits. This runtime used to say nothing at
// all, which is the same picture as a promise nobody will ever settle. V8
// reports each one as it happens; a job keeps the first few whole (message and
// stack, which is the frame that rejected it) and the count of all of them.
//
// Not fatal, and not yet an unhandledRejection event: the report is the point,
// because the shape that cost the most was a build that waited 300 s on one
// that was already dead.

thread_local! {
    static REJECTS: std::cell::RefCell<(u64, Vec<String>)> =
        const { std::cell::RefCell::new((0, Vec::new())) };
}
/// How many of the rejections are kept whole. The rest only reach the count.
const REJECTS_KEPT: usize = 8;

pub fn clear_rejects() {
    REJECTS.with(|r| {
        let mut r = r.borrow_mut();
        r.0 = 0;
        r.1.clear();
    });
}

pub fn rejects_report() -> String {
    REJECTS.with(|r| {
        let r = r.borrow();
        if r.0 == 0 {
            return String::new();
        }
        let mut s = format!(
            "{} promise{} rejected with no handler:",
            r.0,
            if r.0 == 1 { "" } else { "s" }
        );
        for line in r.1.iter() {
            s.push_str("\n      ");
            s.push_str(line);
        }
        s
    })
}

/// V8's promise-reject hook. `PromiseRejectWithNoHandler` is the one that
/// matters here; the others (`handler added after reject`, `reject after
/// resolve`) are V8's own bookkeeping and say nothing about a stuck job.
pub unsafe extern "C" fn promise_reject_cb(msg: v8::PromiseRejectMessage) {
    if msg.get_event() != v8::PromiseRejectEvent::PromiseRejectWithNoHandler {
        return;
    }
    let keep = REJECTS.with(|r| {
        let mut r = r.borrow_mut();
        r.0 += 1;
        r.1.len() < REJECTS_KEPT
    });
    if !keep {
        return;
    }
    let Some(value) = msg.get_value() else {
        return;
    };
    // One line: what was rejected, then the top frames of the stack it carries.
    let text = crate::host::with_job_context(|scope| {
        let mut out = String::new();
        if let Ok(obj) = v8::Local::<v8::Object>::try_from(value) {
            let name = get_prop(scope, obj, "name").filter(|v| v.is_string());
            let m = get_prop(scope, obj, "message").filter(|v| v.is_string());
            let head = match (name, m) {
                (Some(n), Some(m)) => format!("{}: {}", js_str(scope, n), js_str(scope, m)),
                (None, Some(m)) => js_str(scope, m),
                (Some(n), None) => js_str(scope, n),
                (None, None) => String::new(),
            };
            out.push_str(if head.is_empty() { "<no message>" } else { &head });
            if let Some(s) = get_prop(scope, obj, "stack").filter(|v| v.is_string()) {
                let full = js_str(scope, s);
                for line in full.lines().skip(1).take(4) {
                    out.push_str("\n          ");
                    out.push_str(line.trim());
                }
            }
        } else {
            out.push_str(&js_str(scope, value));
        }
        out
    });
    if let Some(t) = text {
        REJECTS.with(|r| r.borrow_mut().1.push(t));
    }
}

/// What the job's file operations are still waiting for, one line each, as
/// `node:fs` named them when they started (`rust/src/js/node/fs.js`
/// `__aetoxIoPending`). The registry lives on the JS side because that is the
/// only place an operation and the path it was handed are both known: the host
/// passes a string to the native call and never sees the caller's name for it.
/// The wait report asks for it while a job waits, so a read that never comes
/// back names its file instead of leaving the count as the whole story.
fn js_io_pending(scope: &mut v8::PinScope) -> String {
    let global = scope.get_current_context().global(scope);
    let Some(f) = get_prop(scope, global, "__aetoxIoPending") else {
        return String::new();
    };
    let Ok(f) = v8::Local::<v8::Function>::try_from(f) else {
        return String::new();
    };
    v8::tc_scope!(let tc, scope);
    let Some(v) = f.call(tc, global.into(), &[]) else {
        return String::new();
    };
    let Some(s) = v.to_string(tc) else {
        return String::new();
    };
    s.to_rust_string_lossy(tc)
}

fn pump(
    scope: &mut v8::PinScope,
    promise: Option<v8::Local<v8::Promise>>,
) -> Option<serde_json::Value> {
    use std::sync::atomic::Ordering::SeqCst;
    let j = job();
    let id = j.id;
    // How long the loop has gone with nothing settling, and whether that wait
    // has been said out loud already. A job waiting on a promise nobody will
    // settle looks exactly like a job doing work: nothing printed, loop still
    // turning, and only the timeout at the end.
    let mut last_progress = j.now_ms();
    let mut waited_reported = false;
    loop {
        // A microtask checkpoint is where a chain of `await`s actually runs —
        // svelte compiling 200 components is one of them, 20 s long, with no
        // event and no dynamic import in sight. Measured, so that work is not
        // reported as a job that has nothing to do.
        let t_checkpoint = std::time::Instant::now();
        j.iso().perform_microtask_checkpoint();
        if t_checkpoint.elapsed().as_millis() >= 1 {
            last_progress = j.now_ms();
        }
        // Any answer delivered to JS is progress too: the clock below is about
        // the job having nothing left to do, not about the shape of the work.
        let pumped_before = j.pumped.get();
        j.sample_heap(scope);
        // Whatever the debugger sent since the last turn: dispatched here, on
        // the isolate thread, with the job's own scope.
        crate::inspector::drain(scope);
        if let NetDrain::Stop(v) = drain_net(scope, j) {
            return v;
        }
        // A file read or write that finished on its own thread. Delivered here,
        // in the job's scope, immediately after the socket events, because it is
        // the second half of the same queue boundary.
        if let NetDrain::Stop(v) = drain_io(scope, j) {
            return v;
        }
        // A worker's message, error or exit arrives from another thread; it
        // is delivered here, in the job's own scope, like a socket's event.
        if let crate::worker::WDrain::Stop(v) = crate::worker::drain(scope, j) {
            return v;
        }
        // An addon's async completion runs here, in the job's scope and on the
        // job thread — the only place a callback into V8 is allowed.
        if let Some(c) = crate::napi::async_work::drain(scope) {
            if j.exit_code.get().is_some() {
                return None;
            }
            if let Some(k) = killed_check(j) {
                return Some(k);
            }
            return Some(j.error_event(c));
        }
        if j.pumped.get() != pumped_before {
            last_progress = j.now_ms();
        }
        let mut settled = 0usize;
        // Take the ready entries out of the RefCell before touching them: a
        // resolve() runs the promise's reactions, and a reaction that starts
        // another dynamic import pushes onto this same list. Holding the borrow
        // across it panicked the host ("RefCell already borrowed",
        // rust/src/module.rs:683) on the first package graph that imported
        // while a pending import settled — and a panic here aborts the process,
        // taking every job with it.
        let mut ready: Vec<crate::host::Pending> = Vec::new();
        {
            let mut pend = j.pending.borrow_mut();
            let mut i = 0;
            while i < pend.len() {
                let p = v8::Local::new(scope, &pend[i].promise);
                match p.state() {
                    v8::PromiseState::Fulfilled | v8::PromiseState::Rejected => {
                        ready.push(pend.remove(i));
                    }
                    v8::PromiseState::Pending => i += 1,
                }
            }
        }
        for e in ready {
            let p = v8::Local::new(scope, &e.promise);
            let r = v8::Local::new(scope, &e.resolver);
            if p.state() == v8::PromiseState::Fulfilled {
                let ns = v8::Local::new(scope, &e.ns);
                r.resolve(scope, ns);
            } else {
                let err = p.result(scope);
                r.reject(scope, err);
            }
            settled += 1;
        }
        if settled > 0 {
            last_progress = j.now_ms();
            continue;
        }
        // Ten seconds with nothing settling is not slowness, it is a wait, and
        // which wait is the whole diagnosis: a dynamic import that never
        // resolves, a socket nobody closes, a timer still minutes away. Said
        // once, on stderr, while there is still time to read it.
        if !waited_reported {
            let waited = j.now_ms() - last_progress;
            if waited > 10_000.0 {
                waited_reported = true;
                let (open_timers, next_in) = {
                    let t = j.timers.borrow();
                    let first = t.iter().map(|x| x.deadline).fold(f64::INFINITY, f64::min);
                    (
                        t.len(),
                        if first.is_finite() { first - last_progress - waited } else { -1.0 },
                    )
                };
                let mut open = String::new();
                for (hid, label) in j.net.labels() {
                    open.push_str(&format!(
                        "\n      #{hid} {}",
                        if label.is_empty() {
                            "(no label)"
                        } else {
                            label.as_str()
                        }
                    ));
                }
                eprintln!(
                    "aetox-rt: job has waited {:.1} s with nothing settling\n    timers open: {} (first due in {:.0} ms)\n    dynamic imports pending: {}\n    sockets and children open: {}{}\n    file operations in flight: {} {}\n    addon async work: {}",
                    waited / 1000.0,
                    open_timers,
                    next_in,
                    j.pending.borrow().len(),
                    j.net_live(),
                    open,
                    j.io.live(),
                    js_io_pending(scope),
                    crate::napi::async_work::live()
                );
                let rejected = rejects_report();
                if !rejected.is_empty() {
                    eprintln!("    {}", rejected);
                }
            }
        }
        if j.cancel.timed_out.load(SeqCst) {
            j.iso().cancel_terminate_execution();
            return Some(killed_event(j, "timeout"));
        }
        if heap_check(j) {
            return Some(killed_event(j, "heap"));
        }
        if j.cancel.cancelled.load(SeqCst) {
            j.iso().cancel_terminate_execution();
            return Some(json!({"v":0,"ev":"job.error","id":id,"code":"canceled",
                "message":"job canceled","loc":null,"ms":j.ms()}));
        }
        // `worker.terminate()` on a worker that is asleep in this loop rather
        // than running JS: the interrupt alone never reaches it.
        if crate::worker::stop_requested(j) {
            j.iso().cancel_terminate_execution();
            return Some(killed_event(j, "terminated"));
        }
        if j.exit_code.get().is_some() {
            return None;
        }
        if let Some(k) = killed_check(j) {
            return Some(k);
        }
        if let Some(p) = promise {
            match p.state() {
                v8::PromiseState::Fulfilled => {}
                v8::PromiseState::Rejected => {
                    let r = p.result(scope);
                    let c = describe(scope, r);
                    return Some(j.error_event(c));
                }
                v8::PromiseState::Pending => {}
            }
        }
        let next = {
            let mut timers = j.timers.borrow_mut();
            if timers.is_empty() {
                None
            } else {
                timers.sort_by(|a, b| {
                    a.deadline
                        .partial_cmp(&b.deadline)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then(a.seq.cmp(&b.seq))
                });
                Some((timers[0].deadline, timers[0].id, timers[0].repeat, timers[0].interval))
            }
        };
        // A live socket keeps the loop alive the way an open handle does in
        // Node: no timer left is not the end of the job while one is open.
        let net_busy = j.net_live() > 0;
        // A file operation in flight is an open handle in Node's terms: the
        // loop is not finished while one is outstanding, whatever the timers
        // say. An open descriptor on its own is not (`Job.io` counts the
        // operations, not the fds).
        let io_busy = j.io.live() > 0;
        // Async work an addon queued keeps the loop alive the way a socket
        // does: `napi_queue_async_work` is an open handle in Node's terms.
        let napi_busy = crate::napi::async_work::live() > 0;
        // An open worker is an open handle in Node's terms: no timer left is
        // not the end of the job while one is running.
        let worker_busy = crate::worker::live(j) > 0;
        let (deadline, tid, _repeat, interval) = match next {
            Some(t) => t,
            None => {
                if napi_busy {
                    crate::napi::async_work::wait(2);
                    continue;
                }
                if net_busy {
                    j.net.wait(2);
                    continue;
                }
                if io_busy {
                    j.io.wait(2);
                    continue;
                }
                if worker_busy {
                    crate::worker::wait(2);
                    continue;
                }
                return None;
            }
        };
        let now = j.now_ms();
        if deadline > now {
            if j.deterministic {
                j.advance_to(deadline);
            } else {
                let wait = deadline - now;
                if napi_busy && wait > 2.0 {
                    // A completion can arrive long before this timer is due;
                    // the queue's condvar is the waker, as for sockets.
                    crate::napi::async_work::wait(2);
                    continue;
                }
                if net_busy && wait > 2.0 {
                    // A socket can become readable long before this timer is
                    // due. Sleeping the whole way would hold the data until the
                    // timer fired; 2 ms, woken early by the queue's condvar, is
                    // the waker. No busy spin: this call blocks.
                    j.net.wait(2);
                    continue;
                }
                if io_busy && wait > 2.0 {
                    // Same for a read: the condvar wakes this the moment the
                    // answer is queued.
                    j.io.wait(2);
                    continue;
                }
                if worker_busy && wait > 2.0 {
                    // A worker can answer long before this timer is due; its
                    // queue's condvar is the waker.
                    crate::worker::wait(2);
                    continue;
                }
                if wait > 1.0 {
                    j.sleep_real(wait);
                    // sleep_real caps one sleep at 250 ms so a cancel is
                    // noticed promptly. The timer is not due until `deadline`,
                    // so wait again instead of firing — before this,
                    // setTimeout(1000) fired at 250 ms, every time.
                    if deadline > j.now_ms() {
                        continue;
                    }
                }
            }
        }
        let mut repeating = false;
        {
            let mut timers = j.timers.borrow_mut();
            if let Some(t) = timers.iter_mut().find(|t| t.id == tid) {
                if t.repeat {
                    // A heartbeat is not progress. A repeating timer that fires
                    // on its own must not reset the wait clock: the build that
                    // stalled here had exactly one such timer, and counting it
                    // as work kept the wait report silent.
                    repeating = true;
                    t.deadline = j.now_ms() + interval;
                    t.seq = j.timer_seq.get();
                    let s = j.timer_seq.get();
                    j.timer_seq.set(s + 1);
                } else {
                    timers.retain(|t| t.id != tid);
                }
            }
        }
        let global = scope.get_current_context().global(scope);
        let f = get_prop(scope, global, "__aetoxTimerFire")?;
        let Ok(f) = v8::Local::<v8::Function>::try_from(f) else {
            return None;
        };
        let arg = v8::Number::new(scope, tid as f64);
        let res = {
            v8::tc_scope!(let tc, scope);
            match f.call(tc, global.into(), &[arg.into()]) {
                Some(_) => Ok(()),
                None => Err(caught(tc)),
            }
        };
        if let Err(c) = res {
            if j.cancel.timed_out.load(SeqCst) {
                continue;
            }
            if j.exit_code.get().is_some() {
                return None;
            }
            return Some(j.error_event(c));
        }
        if !repeating {
            last_progress = j.now_ms();
        }
    }
}
