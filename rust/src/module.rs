//! Module graph, TS strip at load time, and the event loop.

use crate::host::*;
use crate::loader::{self, Resolved};
use crate::proto::JobSpec;
use crate::transform;
use serde_json::json;
use std::path::{Component, Path, PathBuf};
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

/// Per-file read times for `AETOX_TIMING`: module sources (from `load_one`) and
/// code-cache entries (from `codecache::load`), merged so the slowest reads of
/// either kind print together. Cleared after each job's report.
static SLOW_READS: OnceLock<std::sync::Mutex<Vec<(f64, String)>>> = OnceLock::new();

pub fn record_slow_read(ms: f64, path: &str) {
    if let Ok(mut v) = SLOW_READS.get_or_init(|| std::sync::Mutex::new(Vec::new())).lock() {
        v.push((ms, path.to_string()));
    }
}

fn print_slow_reads() {
    let mut all = SLOW_READS
        .get()
        .map(|m| match m.lock() {
            Ok(mut v) => std::mem::take(&mut *v),
            Err(e) => std::mem::take(&mut *e.into_inner()),
        })
        .unwrap_or_default();
    all.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let count = all.len();
    let shown = count.min(20);
    let mut sum = 0.0;
    for (ms, path) in all.iter().take(shown) {
        sum += ms;
        eprintln!("timing slow-read {:.2} {}", ms, path);
    }
    eprintln!("timing slow-read-total {:.2} count {} shown {}", sum, count, shown);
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

/// A file a kept realm may answer from memory: the runtime's own modules and a
/// package's. Everything else is the project, which the caller is editing.
fn is_package(p: &Path, store: &Path) -> bool {
    p.iter().any(|c| c == "node_modules") || under(p, store)
}

/// `…/node_modules/name` or `…/node_modules/@scope/name` of a file inside it.
fn package_root(abs: &Path) -> Option<PathBuf> {
    let parts: Vec<Component> = abs.components().collect();
    let at = parts.iter().rposition(|c| c.as_os_str() == "node_modules")?;
    let scoped = parts.get(at + 1)?.as_os_str().to_string_lossy().starts_with('@');
    let end = at + if scoped { 3 } else { 2 };
    (end < parts.len()).then(|| parts[..end].iter().collect())
}

/// Whether every file still looks as it did when it was read. A few hundred
/// queries is where splitting them pays for the threads.
pub fn unchanged(stamps: &std::collections::HashMap<PathBuf, FileStamp>) -> bool {
    let same = |(p, s): &(&PathBuf, &FileStamp)| file_stamp(p).as_ref() == Some(*s);
    if stamps.len() < 256 {
        return stamps.iter().all(|e| same(&e));
    }
    let all: Vec<_> = stamps.iter().collect();
    std::thread::scope(|t| {
        let parts: Vec<_> = all.chunks(all.len().div_ceil(4)).map(|c| t.spawn(move || c.iter().all(same))).collect();
        parts.into_iter().all(|p| p.join().unwrap_or(false))
    })
}

/// Record what a package file looks like, before it is read: a write that lands
/// between the two then reads as a change, never as the version that was kept.
/// Answers the stamps of a package file, for the pack it may be in.
fn note_stamp(j: &Job, abs: &Path) -> Option<crate::modcache::Stamps> {
    if !is_package(abs, &j.store) {
        return None;
    }
    let stamps = stamps_of(j, abs);
    if stamps.is_none() {
        // Nothing would tell the next call that this one changed.
        j.tainted.set(true);
    }
    stamps.filter(|_| !j.deterministic && crate::modcache::enabled())
}

fn stamps_of(j: &Job, abs: &Path) -> Option<crate::modcache::Stamps> {
    let mut stamps = j.stamps.borrow_mut();
    // The directory's own time moves when an entry in it is replaced, which
    // is how an installer writes: a file with the old one's length and time
    // is still seen to be another file.
    let dir = abs.parent()?;
    let of_dir = match stamps.get(dir) {
        Some(s) => *s,
        None => {
            let s = file_stamp(dir)?;
            stamps.insert(dir.to_path_buf(), s);
            // Where a package's imports lead is its package.json's to say,
            // and a dependency of its own arrives as an entry in its root.
            if let Some(root) = package_root(abs) {
                for p in [root.join("package.json"), root] {
                    if let (false, Some(s)) = (stamps.contains_key(&p), file_stamp(&p)) {
                        stamps.insert(p, s);
                    }
                }
            }
            s
        }
    };
    let of_file = match stamps.get(abs) {
        Some(s) => *s,
        None => {
            let s = plain_stamp(abs)?;
            stamps.insert(abs.to_path_buf(), s);
            s
        }
    };
    Some((of_file, of_dir))
}

/// A package that imports a project file holds that file's module by reference,
/// so it is only as fresh as the call that linked it.
fn note_edge(j: &Job, importer: &Path, imported: Option<&str>, target: &Path) {
    if !j.keeps_realm.get() {
        return;
    }
    match (is_package(importer, &j.store), is_package(target, &j.store)) {
        (true, false) => j.tainted.set(true),
        (false, true) => {
            if let Some(spec) = imported {
                j.imports.borrow_mut().push(crate::ahead::Import(importer.to_path_buf(), spec.to_string()))
            }
        }
        _ => {}
    }
}

/// Decide what a kept realm's tables may answer for the call about to run.
///
/// Project files never: they are forgotten and loaded again from disk, so the
/// entry runs on every call and an edit is seen by the next one. Packages do,
/// as long as every one of them is still the file that was read — one that is
/// not empties the table, because the modules beside it were linked against it.
/// A module that did not finish, or whose graph awaits, is not kept either: its
/// importers share that state, so what stays is always closed under `import`.
fn settle_realm(scope: &mut v8::PinScope, entry: &Path) {
    let j = job();
    let stale = j.tainted.get()
        || is_package(entry, &j.store)
        || !unchanged(&j.stamps.borrow());
    j.tainted.set(false);
    let builtin = |p: &Path| p.to_string_lossy().starts_with("builtin:");
    j.modules.borrow_mut().retain(|p, g| {
        if builtin(p) {
            return true;
        }
        if stale || !is_package(p, &j.store) {
            return false;
        }
        let m = v8::Local::new(scope, &*g);
        m.get_status() == v8::ModuleStatus::Evaluated && !m.is_graph_async()
    });
    // A native addon stays: its library is mapped into the process and V8 has
    // no second copy of it to give.
    j.cjs.borrow_mut().retain(|p, _| {
        p.extension().is_some_and(|e| e == "node") || (!stale && is_package(p, &j.store))
    });
    let modules = j.modules.borrow();
    j.cjs_by_sid.borrow_mut().retain(|_, (p, _)| modules.contains_key(p));
    j.mod_ids.borrow_mut().retain(|_, p| modules.contains_key(p));
    if stale {
        j.stamps.borrow_mut().clear();
    }
}

/// Take in the graph a rehearsal linked this package file into, now that a call
/// imports it; the others stay aside, and cost the call nothing. All of the graph
/// or none, because its modules hold each other by reference, and none when one
/// of them changed since, or is in the table already as another instance.
fn adopt_linked(scope: &mut v8::PinScope, abs: &Path) {
    let j = job();
    let Some(i) = j.linked.borrow().iter().position(|l| l.modules.contains_key(abs)) else { return };
    let l = j.linked.borrow_mut().swap_remove(i);
    let mut modules = j.modules.borrow_mut();
    if !crate::ahead::linked_still_true(j.id, &l.stamps) || l.modules.keys().any(|p| modules.contains_key(p)) {
        return;
    }
    let mut hashes = j.by_hash.borrow_mut();
    for (p, g) in l.modules {
        hashes.insert(v8::Local::new(scope, &g).get_identity_hash().get(), p.clone());
        modules.insert(p, g);
    }
    j.stamps.borrow_mut().extend(l.stamps.iter().map(|(p, s)| (p.clone(), *s)));
    j.mod_ids.borrow_mut().extend(l.mod_ids);
}

/// The other way: the graph a rehearsal has linked leaves the table, whose rule
/// is that what stays in it has run (`settle_realm`). One that shares a module
/// with an earlier graph has taken that one in, and the two are one from here.
fn set_linked_aside() {
    let j = job();
    let store = &j.store;
    let modules: std::collections::HashMap<_, _> =
        j.modules.borrow_mut().extract_if(|p, _| is_package(p, store)).collect();
    let mod_ids = j.mod_ids.borrow_mut().extract_if(|_, p| modules.contains_key(p)).collect();
    let stamps = std::sync::Arc::new(std::mem::take(&mut *j.stamps.borrow_mut()));
    // Tainted: one of them leads into the project, or cannot be told changed.
    if !j.tainted.replace(false) && !modules.is_empty() {
        crate::ahead::linked(stamps.clone());
        j.linked.borrow_mut().push(Linked { modules, mod_ids, stamps });
    }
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
    if spec.entry == crate::ahead::REHEARSAL {
        rehearse(scope);
        crate::host::timing("rehearse", t_exec);
        return None;
    }

    // A compiled program's entry is a path that may not exist: its source is
    // the bundle this process carries, not a file to resolve.
    let entry_abs = match virtual_entry(&spec.entry) {
        Some(p) => p,
        None => match crate::ahead::entry_path(&spec.entry)
            .map(|p| Ok(Resolved::File(p)))
            .unwrap_or_else(|| loader::resolve(&spec.entry, None, &j.cwd, &j.store))
        {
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

    // The entry's module is the one file `vi.resetModules` must keep: it is
    // evaluating while the call runs, and the realm's table is what the reset
    // empties (see `reset_project_modules`).
    *j.entry_file.borrow_mut() = Some(entry_abs.clone());

    // A session's realm brings the last call's modules with it. What may answer
    // this call from there is decided once, before anything is loaded.
    if j.keeps_realm.get() {
        settle_realm(scope, &entry_abs);
        crate::host::timing("settle", t_exec);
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
        print_slow_reads();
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
    // The loop is done and a promise is still rejected with nobody holding it:
    // Node says so and exits 1, and this did not — which is the same thing as a
    // `vitest` run that failed and printed status 0. After the branch above on
    // purpose: `process.exit(n)` is the program asking for a status, and an
    // answer it asked for outranks one it did not.
    if let Some(ev) = unhandled_rejection_event(scope, j) {
        return Some(ev);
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
    let src = v8::String::new_from_onebyte_const(scope, prelude_resource())?;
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

/// A leading `#!` line, replaced by an empty one.
///
/// A hashbang is legal only as the first characters of a script or a module,
/// and the CommonJS wrapper makes the file's first line the second line of a
/// function body. Node blanks the line for CommonJS for the same reason; an ES
/// module keeps its own, because there V8 really does compile it first, which
/// is why `.mjs` never needed this.
fn strip_hashbang(src: String) -> String {
    if !src.starts_with("#!") {
        return src;
    }
    match src.find('\n') {
        // The newline stays, so what follows keeps the line it was written on.
        Some(i) => {
            let mut out = String::with_capacity(src.len());
            out.push('\n');
            out.push_str(&src[i + 1..]);
            out
        }
        // A file that is nothing but a hashbang runs as an empty body.
        None => String::new(),
    }
}

/// `require.cache`, made when first asked for from what is loaded already.
fn cjs_seen<'s>(scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Object> {
    let j = job();
    if let Some(g) = j.cjs_seen.borrow().as_ref() {
        return v8::Local::new(scope, g);
    }
    let null = v8::null(scope).into();
    let seen = v8::Object::with_prototype_and_properties(scope, null, &[], &[]);
    for (p, m) in j.cjs.borrow().iter() {
        let m = v8::Local::new(scope, m);
        if let Some(k) = v8::String::new(scope, &p.display().to_string()) {
            let _ = seen.set(scope, k.into(), m.into());
        }
    }
    *j.cjs_seen.borrow_mut() = Some(v8::Global::new(scope, seen));
    seen
}

/// What hangs on a `require`: `resolve`, `cache`, and `main`.
pub(crate) fn dress_require(scope: &mut v8::PinScope, require: v8::Local<v8::Function>, dir: &str) {
    let j = job();
    // `require.resolve(spec)` — the path a require would load, without loading
    // it. esbuild's entry asks for it before it can start (`downloadedBinPath`),
    // and it is the ordinary way a CommonJS package finds a file it means to
    // hand to something else.
    if let Some(d) = v8::String::new(scope, dir) {
        if let Some(rf) = v8::Function::builder(cb_cjs_resolve).data(d.into()).build(scope) {
            if let Some(key) = v8::String::new(scope, "resolve") {
                let _ = require.set(scope, key.into(), rf.into());
            }
        }
    }
    let seen = cjs_seen(scope);
    if let Some(key) = v8::String::new(scope, "cache") {
        let _ = require.set(scope, key.into(), seen.into());
    }
    if let Some(key) = v8::String::new(scope, "main") {
        let main = match j.cjs_main.borrow().as_ref() {
            Some(g) => v8::Local::new(scope, g).into(),
            None => v8::undefined(scope).into(),
        };
        let _ = require.set(scope, key.into(), main);
    }
}

/// The `module` a CommonJS file sees.
fn cjs_module<'s>(scope: &mut v8::PinScope<'s, '_>, abs: &Path, exports: v8::Local<v8::Value>) -> Option<v8::Local<'s, v8::Object>> {
    let j = job();
    let module = v8::Object::new(scope);
    let first = j.entry_file.borrow().as_deref() == Some(abs);
    let name = v8::String::new(scope, &abs.display().to_string())?;
    let dir = v8::String::new(scope, &abs.parent().map(|p| p.display().to_string()).unwrap_or_default())?;
    let dot = v8::String::new(scope, ".")?;
    let paths: Vec<v8::Local<v8::Value>> = abs
        .ancestors()
        .skip(1)
        .filter(|d| d.file_name().is_none_or(|n| n != "node_modules"))
        .filter_map(|d| v8::String::new(scope, &d.join("node_modules").display().to_string()).map(Into::into))
        .collect();
    let paths = v8::Array::new_with_elements(scope, &paths);
    // Who asked for it: the file running now, or the program when none is.
    let parent = j.cjs_running.borrow().last().cloned().or_else(|| j.cjs_main.borrow().clone());
    let parent: v8::Local<v8::Value> = match (&parent, first) {
        (_, true) => v8::null(scope).into(),
        (Some(g), _) => v8::Local::new(scope, g).into(),
        (None, _) => v8::undefined(scope).into(),
    };
    let children = v8::Array::new(scope, 0);
    let no = v8::Boolean::new(scope, false);
    let id = if first { dot } else { name };
    for (key, v) in [
        ("id", id.into()),
        ("path", dir.into()),
        ("exports", exports),
        ("filename", name.into()),
        ("loaded", no.into()),
        ("children", children.into()),
        ("paths", paths.into()),
    ] {
        let k = v8::String::new(scope, key)?;
        module.set(scope, k.into(), v)?;
    }
    let k = v8::String::new(scope, "parent")?;
    module.define_own_property(scope, k.into(), parent, v8::PropertyAttribute::DONT_ENUM)?;
    if first {
        *j.cjs_main.borrow_mut() = Some(v8::Global::new(scope, module));
    }
    let seen = cjs_seen(scope);
    let _ = seen.set(scope, name.into(), module.into());
    Some(module)
}

/// `module.exports` of a CommonJS file, Node-style: a function wrapper called
/// with exports/require/module/__filename/__dirname, cached before it runs so
/// a require cycle sees the partial exports.
fn load_cjs<'s>(scope: &mut v8::PinScope<'s, '_>, abs: &Path) -> Option<v8::Local<'s, v8::Value>> {
    let j = job();
    let held = j.cjs.borrow().get(abs).cloned();
    if let Some(g) = held {
        // What the program took out of `require.cache` is loaded anew.
        let name = v8::String::new(scope, &abs.display().to_string())?;
        let seen = cjs_seen(scope);
        if seen.has_own_property(scope, name.into()).unwrap_or(true) {
            let m = v8::Local::new(scope, g);
            let k = v8::String::new(scope, "exports")?;
            return m.get(scope, k.into());
        }
        j.cjs.borrow_mut().remove(abs);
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
        let holder = cjs_module(scope, abs, exports)?;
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
    let stamps = note_stamp(j, abs);
    let packed = stamps.as_ref().and_then(|s| crate::modcache::get(abs, &j.store, crate::modcache::Kind::Cjs, s));
    let raw = if packed.is_some() { Ok(String::new()) } else { std::fs::read_to_string(abs) };
    let raw = match raw {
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
    // Node's own treatment of a hashbang in a CommonJS file: the line is
    // blanked, not deleted, so a line number the file's own stack traces print
    // is still the one the person sees. It has to happen here because the
    // wrapper below puts the file at line 2 of a function body, where `#!` is
    // not a hashbang comment but two operators in a row — `SyntaxError: Invalid
    // or unexpected token` at 2:1 — which is the first line of every npm bin
    // shim, so no CommonJS CLI started at all.
    let raw = strip_hashbang(raw);
    let exports = v8::Object::new(scope);
    let module = cjs_module(scope, abs, exports.into())?;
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
    dress_require(scope, require, &dir.display().to_string());
    if let Some(k) = v8::String::new(scope, "require") {
        let _ = module.define_own_property(scope, k.into(), require.into(), v8::PropertyAttribute::DONT_ENUM);
    }
    let filename = v8::String::new(scope, &abs.display().to_string())?;
    let made;
    let wrapped: &str = match &packed {
        Some(u) => &u.text,
        None => {
            made = format!(
                "(function (exports, require, module, __filename, __dirname) {{\n{}\n}})",
                raw
            );
            &made
        }
    };
    let src = v8::String::new(scope, wrapped)?;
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
    crate::coverage::note_source(&display, wrapped);
    job()
        .abs_by_display
        .borrow_mut()
        .insert(display, abs.to_path_buf());
    // The CommonJS half of the on-disk cache: the key is the wrapped source,
    // which is the text V8 compiles.
    let cache_key = (stamps.is_none() && crate::codecache::enabled() && crate::codecache::worth(wrapped.len()))
        .then(|| crate::codecache::key(wrapped, "cjs", job().deterministic));
    let mut thrown: Option<v8::Global<v8::Value>> = None;
    let fail = {
        v8::tc_scope!(let tc, scope);
        let from_file = cache_key.as_deref().and_then(crate::codecache::load);
        let cached = packed.as_ref().map(|u| &u.code[..]).or(from_file.as_deref());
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
        let script = v8::script_compiler::compile(
            tc,
            &mut source_,
            opts,
            v8::script_compiler::NoCacheReason::NoReason,
        );
        let rejected = source_
            .get_cached_data()
            .map(|c| c.rejected())
            .unwrap_or(false);
        if let (Some(stamps), Some(s), true) = (stamps, &script, packed.is_none() || rejected) {
            let u = s.get_unbound_script(tc);
            job().compiled.borrow_mut().push(Compiled {
                abs: abs.to_path_buf(),
                stamps,
                text: wrapped.to_string(),
                script: CompiledScript::Cjs(v8::Global::new(tc, u)),
            });
        }
        if let Some(k) = &cache_key {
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
                        let argv = [
                            exports.into(),
                            require.into(),
                            module.into(),
                            filename.into(),
                            dir_s.into(),
                        ];
                        // The program's own file is a turn of the loop: its ticks come
                        // before its promises.
                        let first = job().entry_file.borrow().as_deref() == Some(abs);
                        let f = if first { ticked(tc, f).unwrap_or(f) } else { f };
                        let held = v8::Global::new(tc, module);
                        job().cjs_running.borrow_mut().push(held);
                        let done = f.call(tc, exports.into(), &argv);
                        job().cjs_running.borrow_mut().pop();
                        match done {
                            Some(_) => {
                                let yes = v8::Boolean::new(tc, true).into();
                                if let Some(k) = v8::String::new(tc, "loaded") {
                                    let _ = module.set(tc, k.into(), yes);
                                }
                                None
                            }
                            None => {
                                thrown = tc.exception().filter(|e| e.is_object()).map(|e| v8::Global::new(tc, e));
                                Some(caught(tc))
                            }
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
        // A cycle may have handed those half-built exports to a module that
        // stayed in the table; a kept realm must not serve it to another call.
        j.tainted.set(true);
        if let Some(name) = v8::String::new(scope, &abs.display().to_string()) {
            let seen = cjs_seen(scope);
            let _ = seen.delete(scope, name.into());
        }
        // The error it threw is what the one who asked catches, the same object. Where
        // it came from goes with it, for a report that is all it comes to.
        if let Some(e) = thrown.map(|g| v8::Local::new(scope, g)) {
            if let (Ok(o), Some(file)) = (v8::Local::<v8::Object>::try_from(e), &c.file) {
                let key = v8::String::new(scope, "__aetoxLoc")?;
                if !o.has_own_property(scope, key.into()).unwrap_or(true) {
                    let loc = v8::Object::new(scope);
                    let f: v8::Local<v8::Value> = v8::String::new(scope, file)?.into();
                    let (line, col) = (v8::Number::new(scope, c.line as f64).into(), v8::Number::new(scope, c.col as f64).into());
                    for (n, v) in [("file", f), ("line", line), ("col", col)] {
                        let n = v8::String::new(scope, n)?;
                        let _ = loc.set(scope, n.into(), v);
                    }
                    let _ = o.define_own_property(scope, key.into(), loc.into(), v8::PropertyAttribute::DONT_ENUM);
                }
            }
            scope.throw_exception(e);
            return None;
        }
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
    note_edge(j, &from, None, &p);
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
        // Read once: whoever asks again gets the same object, changes and all.
        let held = j.cjs.borrow().get(&p).cloned();
        if let (Some(g), Some(name)) = (held, v8::String::new(scope, &p.display().to_string())) {
            let seen = cjs_seen(scope);
            if seen.has_own_property(scope, name.into()).unwrap_or(false) {
                let m = v8::Local::new(scope, g);
                if let Some(v) = v8::String::new(scope, "exports").and_then(|k| m.get(scope, k.into())) {
                    rv.set(v);
                    return;
                }
            }
        }
        note_stamp(j, &p);
        let text = match std::fs::read_to_string(&p) {
            Ok(t) => t,
            Err(e) => {
                throw_code(scope, "module:cjs", &format!("Cannot read {}: {}", p.display(), e));
                return;
            }
        };
        match (v8::String::new(scope, &text)).and_then(|s| v8::json::parse(scope, s)) {
            Some(v) => {
                if let Some(m) = cjs_module(scope, &p, v) {
                    j.cjs.borrow_mut().insert(p.clone(), v8::Global::new(scope, m));
                }
                rv.set(v)
            }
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
    let ns = module.get_module_namespace();
    let global = scope.get_current_context().global(scope);
    let face = get_prop(scope, global, "__aetoxRequired").and_then(|f| v8::Local::<v8::Function>::try_from(f).ok());
    match face {
        Some(f) => f.call(scope, global.into(), &[ns]),
        None => Some(ns),
    }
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
    if let Some((_, g)) = j.cjs_by_sid.borrow().get(&(sid as u32)) {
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
        .insert(sid as u32, (abs.to_path_buf(), v8::Global::new(scope, exports)));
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
///
/// Only `vitest` has a written-out source now. Every other builtin's ES module
/// is generated from the module's own keys, by `builtin_esm_source`: Node's
/// rule is that a builtin's named exports ARE the properties of its `exports`
/// object, and a default export is that object
/// (<https://nodejs.org/api/esm.html#built-in-modules>). A list written here by
/// hand is a second copy of that object's keys, and the copy is what goes
/// stale — the 40 hand-written lists this replaced were missing names `require`
/// already answered.
pub fn builtin_source(name: &str) -> &'static str {
    match name {
        // The test API the runtime answers itself: a test file's `from 'vitest'`
        // must not reach the real vitest, which needs the Node process this
        // runtime exists to replace.
        "vitest" => include_str!("js/vitest.js"),
        _ => "",
    }
}

/// The ES module that stands in for a builtin, generated from that module's own
/// enumerable keys: one named binding per key that can be an identifier, plus
/// `default`. This is Node's rule, and it is read at import time rather than
/// written down, so a name the module gains is importable without anyone
/// editing a list.
fn builtin_esm_source(scope: &mut v8::PinScope, name: &str) -> String {
    // `vitest` is not a CommonJS export object: the shim is a whole ES module
    // written out, so it is served as it is.
    if name == "vitest" {
        return builtin_source("vitest").to_string();
    }
    let mut src = format!(
        "const m = globalThis.__aetoxBuiltins[{}];\nexport default m;\n",
        js_string_literal(name)
    );
    for key in builtin_export_keys(scope, name) {
        if !is_ident(&key) {
            continue;
        }
        src.push_str("export const ");
        src.push_str(&key);
        src.push_str(" = m.");
        src.push_str(&key);
        src.push_str(";\n");
    }
    src
}

/// `Object.keys(globalThis.__aetoxBuiltins[name])`, read through the isolate so
/// it is the same object `require('node:<name>')` answers with. A name with no
/// module behind it answers no keys rather than failing the import: the module
/// then has only a `default`, which is what `undefined` deserves.
fn builtin_export_keys(scope: &mut v8::PinScope, name: &str) -> Vec<String> {
    let probe = format!(
        "(function(){{var b=globalThis.__aetoxBuiltins;if(!b)return [];\
         var m=b[{}];return (m===undefined||m===null)?[]:Object.keys(m);}})()",
        js_string_literal(name)
    );
    let Some(code) = v8::String::new(scope, &probe) else {
        return Vec::new();
    };
    let Some(script) = v8::Script::compile(scope, code, None) else {
        return Vec::new();
    };
    let Some(value) = script.run(scope) else {
        return Vec::new();
    };
    let Ok(keys) = v8::Local::<v8::Array>::try_from(value) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(keys.length() as usize);
    for i in 0..keys.length() {
        let Some(k) = keys.get_index(scope, i) else {
            continue;
        };
        let Some(ks) = k.to_string(scope) else {
            continue;
        };
        out.push(ks.to_rust_string_lossy(scope));
    }
    out
}

/// A Rust string as a JavaScript string literal. Builtin names are plain
/// identifiers (`fs/promises` has the one punctuation mark), but a literal
/// built by quoting is a literal that breaks the day a name has a quote in it.
fn js_string_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A file's text as V8 takes it: TypeScript without its types, anything else as
/// it is.
pub fn strip_types(raw: String, abs: &Path, display: &str) -> Result<String, transform::TransformError> {
    match abs.extension().and_then(|e| e.to_str()) {
        Some("ts" | "mts" | "tsx") => transform::transform(&raw, abs, display),
        // `import x from './x.json' with { type: 'json' }`. Parsed, not read as an
        // object literal, where a `__proto__` key means something else.
        Some("json") => {
            let text = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
            Ok(format!("export default JSON.parse({});", js_string_literal(text)))
        }
        _ => Ok(raw),
    }
}

/// Unwinds V8's walk of a graph that a rehearsal leaves where it is.
fn rehearsal_stops<'s>(scope: &mut v8::PinScope<'s, '_>) -> Option<v8::Local<'s, v8::Module>> {
    throw_code(scope, "rehearsal", "left for the call that imports it");
    None
}

/// What a session's first call would otherwise be the first to do: run a line of
/// JavaScript through the loader, the console and the event loop, and link the
/// packages the project's last calls imported. Nothing of the project's runs, no
/// package is evaluated, and what cannot be linked is left to the call.
fn rehearse(scope: &mut v8::PinScope) {
    let j = job();
    settle_realm(scope, Path::new(crate::ahead::REHEARSAL));
    let module = {
        v8::tc_scope!(let tc, scope);
        let line = "console.log(0.5, 'a', { a: [1, 'b'], c: null }); console.error('');";
        (|| {
            let src = v8::String::new(tc, line)?;
            let name = v8::String::new(tc, crate::ahead::REHEARSAL)?;
            let origin = v8::ScriptOrigin::new(tc, name.into(), 0, 0, false, 0, None, false, false, true, None);
            let m = v8::script_compiler::compile_module(
                tc,
                &mut v8::script_compiler::Source::new(src, Some(&origin)),
            )?;
            m.instantiate_module(tc, resolve_cb)?;
            m.evaluate(tc)
        })()
    };
    let promise = module.and_then(|v| v8::Local::<v8::Promise>::try_from(v).ok());
    let _ = pump(scope, promise);
    crate::host::timing("motions", j.started);

    j.rehearsed.set(Some(0));
    for crate::ahead::Import(importer, spec) in crate::ahead::recent(&j.cwd) {
        if somebody_waits() {
            break;
        }
        let Ok(Resolved::File(p)) = loader::resolve(&spec, Some(&importer), &j.cwd, &j.store) else { continue };
        if !is_package(&p, &j.store) || j.linked.borrow().iter().any(|l| l.modules.contains_key(&p)) {
            continue;
        }
        v8::tc_scope!(let tc, scope);
        if let Some(m) = load_one(tc, &p, None) {
            if m.get_status() == v8::ModuleStatus::Uninstantiated {
                let _ = m.instantiate_module(tc, resolve_cb);
            }
        }
        set_linked_aside();
    }
}

fn load_one<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    abs: &Path,
    entry_spelling: Option<&str>,
) -> Option<v8::Local<'s, v8::Module>> {
    let j = job();
    adopt_linked(scope, abs);
    if let Some(g) = j.modules.borrow().get(abs) {
        return Some(v8::Local::new(scope, g));
    }
    let builtin = abs
        .to_str()
        .and_then(|s| s.strip_prefix("builtin:"))
        .map(|s| s.to_string());
    // A package file's stamps, and its entry in the project's pack.
    let mut stamps = None;
    let mut packed = None;
    let (display, source) = if let Some(name) = builtin {
        (format!("node:{}", name), builtin_esm_source(scope, &name))
    } else {
        let is_entry = entry_spelling.is_some();
        let display = loader::display_name(abs, &j.cwd, entry_spelling, is_entry);
        if let Some(bundled) = virtual_source(abs) {
            (display, bundled)
        } else if loader::format_of(abs) == loader::Format::Cjs {
            {
                // Its names are known by running it.
                if j.rehearsed.get().is_some() {
                    return rehearsal_stops(scope);
                }
                let s = cjs_wrapper_source(scope, abs)?;
                (display, s)
            }
        } else {
        let t_read = std::time::Instant::now();
        stamps = note_stamp(j, abs);
        if !is_entry && !j.allow_module(abs) {
            let msg = j.denied("fs", &abs.display().to_string());
            throw_code(scope, &msg, &msg);
            return None;
        }
        packed = stamps.as_ref().and_then(|s| crate::modcache::get(abs, &j.store, crate::modcache::Kind::Esm, s));
        if let Some(sum) = j.rehearsed.get() {
            // Only what is packed: a file compiled here would be packed without
            // the functions a call is about to compile.
            let sum = sum + packed.as_ref().map_or(usize::MAX / 2, |u| u.text.len() + u.code.len());
            if somebody_waits() || sum > crate::ahead::MOST_BYTES || j.module_count.get() >= crate::ahead::MOST_MODULES {
                return rehearsal_stops(scope);
            }
            j.rehearsed.set(Some(sum));
        }
        let ready = if is_entry { crate::ahead::entry_text(abs) } else { None };
        let read = if packed.is_some() || ready.is_some() { Ok(String::new()) } else { std::fs::read_to_string(abs) };
        let read_elapsed = t_read.elapsed().as_secs_f64() * 1000.0;
        j.read_ms.set(j.read_ms.get() + read_elapsed);
        if std::env::var_os("AETOX_TIMING").is_some() {
            record_slow_read(read_elapsed, &abs.display().to_string());
        }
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
        let stripped = if let Some(text) = ready {
            text
        } else if packed.is_none() {
            match strip_types(raw, abs, &display) {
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
    let text: &str = packed.as_ref().map(|u| u.text.as_str()).unwrap_or(&source);
    crate::coverage::note_source(&display, text);
    let sid = j.next_sid.get();
    j.next_sid.set(sid + 1);
    let src = v8::String::new(scope, text)?;
    let name = v8::String::new(scope, &display)?;
    let origin = v8::ScriptOrigin::new(
        scope, name.into(), 0, 0, false, sid, None, false, false, true, None,
    );
    // The key is the text V8 is about to see: a `.ts` file's transform is part
    // of it, which is what makes the entry valid for the JavaScript this job
    // actually compiled.
    let cache_key = (stamps.is_none() && crate::codecache::enabled() && crate::codecache::worth(text.len()))
        .then(|| crate::codecache::key(text, "esm", j.deterministic));
    let compiled = {
        v8::tc_scope!(let tc, scope);
        let from_file = cache_key.as_deref().and_then(crate::codecache::load);
        let cached = packed.as_ref().map(|u| &u.code[..]).or(from_file.as_deref());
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
                if let (Some(stamps), true) = (stamps, packed.is_none() || rejected) {
                    let u = m.get_unbound_module_script(tc);
                    j.compiled.borrow_mut().push(Compiled {
                        abs: abs.to_path_buf(),
                        stamps,
                        text: text.to_string(),
                        script: CompiledScript::Esm(v8::Global::new(tc, u)),
                    });
                }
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
    j.by_hash
        .borrow_mut()
        .insert(module.get_identity_hash().get(), abs.to_path_buf());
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
    let hash = module.get_identity_hash().get();
    if let Some(p) = j.by_hash.borrow().get(&hash) {
        if mods.get(p).is_some_and(|g| v8::Local::new(scope, g) == module) {
            return Some(p.clone());
        }
    }
    for (p, g) in mods.iter() {
        let m = v8::Local::new(scope, g);
        if m == module {
            return Some(p.clone());
        }
    }
    None
}

/// What `vi.resetModules()` does at the host: forget every module this job's
/// project supplied, and answer how many were forgotten.
///
/// vitest does the same to its own table — `vitest/dist/chunks/utils.BX5Fg8C4.js`
/// `resetModules` sets `evaluated = false, exports = undefined, promise =
/// undefined` on every node of `idToModuleMap` except its own `dist/` chunks —
/// and the next `import()` of a specifier runs that file's top level again,
/// answering a new namespace object. Here the table that decides "run it once"
/// is this one (`load_one` answers from it before it reads a file), so
/// forgetting an entry is the whole of the behaviour: the next load compiles
/// and evaluates the file from disk.
///
/// What is kept, and why:
///   * `builtin:` — the loader's spelling for a `node:` module. That is the
///     runtime's own code, not the project's, and `import('node:fs')` has to
///     answer the same module object after a reset;
///   * the job's entry file — it is evaluating while the call runs, and a module
///     cannot be evaluated a second time from inside its own evaluation;
///   * a package from `node_modules` or the store — vitest's externalized
///     modules come from Node's own cache, which its reset never touches, so a
///     package keeps its state there; the same rule keeps it here;
///   * anything outside the job's cwd — a module the loader was granted from
///     elsewhere is not a file of the project.
///
/// `abs_by_display` is deliberately left whole: it is how `import()` learns the
/// path of the referring file, and the test file that calls this is a module the
/// table no longer names.
pub fn reset_project_modules() -> usize {
    let j = job();
    let entry = j.entry_file.borrow().clone();
    let mut dropped = 0usize;
    j.modules.borrow_mut().retain(|path, _| {
        let keep = keeps_module(path, &j.cwd, &j.cwd_real, &j.store, entry.as_deref());
        if !keep {
            dropped += 1;
        }
        keep
    });
    dropped
}

/// Whether a module in the realm's table survives `reset_project_modules`.
fn keeps_module(
    path: &Path,
    cwd: &Path,
    cwd_real: &Path,
    store: &Path,
    entry: Option<&Path>,
) -> bool {
    if path.to_string_lossy().starts_with("builtin:") {
        return true;
    }
    if entry == Some(path) {
        return true;
    }
    if path.iter().any(|c| c == "node_modules") || under(path, store) {
        return true;
    }
    !under(path, cwd) && !under(path, cwd_real)
}

/// `p` inside `root`. Two spellings of one directory meet here: a module's key in
/// the table is the loader's join of the cwd and a specifier, while the cwd the
/// job resolved is `fs::canonicalize`'s answer — `\\?\D:\…` on Windows, with the
/// letter's case as the filesystem gave it. `Path::starts_with` is a byte
/// comparison, so it matches neither. Components are compared instead (separators
/// never matter then), and on Windows case-insensitively.
fn under(p: &Path, root: &Path) -> bool {
    if p.starts_with(root) {
        return true;
    }
    components_under(p, root)
}

/// The component walk `under` falls back to when the two spellings differ.
/// A platform whose paths have one spelling has nothing to fall back to: the
/// byte comparison above is the whole answer there, and false says so.
#[cfg(windows)]
fn components_under(p: &Path, root: &Path) -> bool {
    let mut want = root.components();
    for have in p.components() {
        match want.next() {
            None => return true,
            Some(w) => {
                if !same_component(have, w) {
                    return false;
                }
            }
        }
    }
    false
}

#[cfg(not(windows))]
fn components_under(_p: &Path, _root: &Path) -> bool {
    false
}

/// Two spellings of one path component: `D:` and `\\?\D:`, `\\server\share` and
/// `\\?\UNC\server\share`, or one name in another case.
#[cfg(windows)]
fn same_component(a: Component, b: Component) -> bool {
    use std::path::{Prefix, PrefixComponent};
    fn key(p: PrefixComponent<'_>) -> String {
        match p.kind() {
            Prefix::Disk(d) | Prefix::VerbatimDisk(d) => format!("{}:", d as char),
            Prefix::UNC(s, t) | Prefix::VerbatimUNC(s, t) => {
                format!("\\\\{}\\{}", s.to_string_lossy(), t.to_string_lossy())
            }
            Prefix::Verbatim(s) | Prefix::DeviceNS(s) => s.to_string_lossy().into_owned(),
        }
    }
    let (a, b) = match (a, b) {
        (Component::Prefix(a), Component::Prefix(b)) => return key(a).eq_ignore_ascii_case(&key(b)),
        (a, b) => (a, b),
    };
    a.as_os_str()
        .to_string_lossy()
        .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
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
        Ok(Resolved::File(p)) => {
            if let Some(from) = importer.as_deref() {
                note_edge(j, from, Some(&spec), &p);
            }
            p
        }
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
        Ok(Resolved::File(p)) => {
            if let Some(from) = importer_abs.as_deref() {
                note_edge(j, from, Some(&spec), &p);
            }
            load_one(scope, &p, None)
        }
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
        // Node's own word, which packages look for before they try another name.
        "MODULE_NOT_FOUND".into()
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
            let col = (msg.get_start_column() as u32).wrapping_add(1);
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
                // In a report it has the name reports have always given it.
                if code == "MODULE_NOT_FOUND" || code == "ERR_MODULE_NOT_FOUND" {
                    code = "module:not-found".into();
                }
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
    } else if crate::cli::protocol::says_limit(&message) {
        crate::cli::protocol::LIMIT_CODE.to_string()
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
/// data)`, on the JS thread, in the loop. Every payload crosses as a one-byte
/// string — one byte per char — which is what `latin1()` and `raw_bytes()` use
/// for fs.
fn drain_net(scope: &mut v8::PinScope, j: &Job) -> NetDrain {
    while j.net.queued() {
        let Some(ev) = j.net.pop() else { break };
        // One nested scope per event: the handles made for this event (the
        // function lookup, `kind`, `data`) are released when the iteration
        // ends instead of piling up in the job-long scope of a long-lived
        // server.
        let pinned = std::pin::pin!(v8::HandleScope::new(scope));
        let scope = &mut pinned.init();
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
        let data: v8::Local<v8::Value> = {
            let Some(s) =
                v8::String::new_from_one_byte(scope, &ev.data, v8::NewStringType::Normal)
            else {
                continue;
            };
            s.into()
        };
        let res = {
            v8::tc_scope!(let tc, scope);
            match f.call(tc, global.into(), &[id.into(), kind.into(), data]) {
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
        // One nested scope per event, as in `drain_net`: this event's handles
        // go when the iteration ends, not at the end of the job.
        let pinned = std::pin::pin!(v8::HandleScope::new(scope));
        let scope = &mut pinned.init();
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
// in Node the process says so and exits 1. This runtime used to say nothing at
// all, which is the same picture as a promise nobody will ever settle — a
// failing `vitest` run printed its own startup error and left status 0, so a
// run that failed looked green.
//
// V8 reports each rejection as it happens and reports the handler that arrives
// afterwards, so a `.catch()` attached a turn late takes its promise back off
// the list. What is left when the job's loop has nothing more to do is what
// Node would have called unhandled, and `unhandled_rejection_event` is where
// the job says so, with Node's status.
//
// The promise is kept as a handle (that is what a later handler is matched
// against) and the reason as one (so the stack the job ends with is the stack
// the reason carries, not a line folded into a string here).

/// One promise rejected with no handler: the promise, to be taken back if a
/// handler arrives; the reason, to be printed with its stack if none does; and
/// one line of text for the wait report, which is written from a thread with no
/// scope to read a value in.
struct Reject {
    promise: v8::Global<v8::Promise>,
    reason: Option<v8::Global<v8::Value>>,
    text: String,
}

#[derive(Default)]
struct Rejects {
    /// Still with no handler, in the order V8 reported them.
    open: Vec<Reject>,
    /// How many a handler took back after the fact.
    taken: u64,
}

thread_local! {
    static REJECTS: std::cell::RefCell<Rejects> =
        std::cell::RefCell::new(Rejects::default());
}
/// How many rejections are kept whole. The rest only reach the count: a job
/// with a thousand of them has one problem, not a thousand.
const REJECTS_KEPT: usize = 8;

pub fn clear_rejects() {
    REJECTS.with(|r| {
        let mut r = r.borrow_mut();
        r.open.clear();
        r.taken = 0;
    });
}

/// The first one that is still open, or nothing: for a job that ends itself and
/// so never comes to `unhandled_rejection_event`.
pub fn first_reject() -> String {
    REJECTS.with(|r| r.borrow().open.first().map(|e| e.text.clone()).unwrap_or_default())
}

/// What the wait report says about them. Only the ones nobody has taken back:
/// a promise with a handler is not a job that has stopped.
pub fn rejects_report() -> String {
    REJECTS.with(|r| {
        let r = r.borrow();
        let n = r.open.len();
        if n == 0 {
            return String::new();
        }
        let mut s = format!(
            "{} promise{} rejected with no handler:",
            n,
            if n == 1 { "" } else { "s" }
        );
        for e in r.open.iter() {
            s.push_str("\n      ");
            s.push_str(&e.text);
        }
        if r.taken > 0 {
            s.push_str(&format!(
                "\n      and {} taken back by a handler attached later",
                r.taken
            ));
        }
        s
    })
}

/// V8's promise-reject hook. `PromiseRejectWithNoHandler` opens an entry and
/// `PromiseHandlerAddedAfterReject` closes the one it names; the other events
/// are V8's own bookkeeping and say nothing about a job's fate.
pub unsafe extern "C" fn promise_reject_cb(msg: v8::PromiseRejectMessage) {
    match msg.get_event() {
        v8::PromiseRejectEvent::PromiseRejectWithNoHandler => note_rejection(msg),
        v8::PromiseRejectEvent::PromiseHandlerAddedAfterReject => take_rejection_back(msg),
        _ => {}
    }
}

/// Remember one rejection: the line the wait report prints, and the handles the
/// job's last word needs. Both are made here because this hook is the one place
/// that is handed a promise and a reason without a caller's scope.
fn note_rejection(msg: v8::PromiseRejectMessage) {
    let _ = crate::host::with_job_context(|scope| {
        let promise = msg.get_promise();
        let value = msg.get_value();
        let text = match value {
            Some(v) => rejection_line(scope, v),
            None => "<no value>".to_string(),
        };
        REJECTS.with(|r| {
            let mut r = r.borrow_mut();
            if r.open.len() >= REJECTS_KEPT {
                return;
            }
            r.open.push(Reject {
                promise: v8::Global::new(scope, promise),
                reason: value.map(|v| v8::Global::new(scope, v)),
                text,
            });
        });
    });
}

/// A handler was attached after the rejection: the promise is not unhandled any
/// more, and Node does not report it either.
fn take_rejection_back(msg: v8::PromiseRejectMessage) {
    let _ = crate::host::with_job_context(|scope| {
        let taken: v8::Local<v8::Value> = msg.get_promise().into();
        REJECTS.with(|r| {
            let mut r = r.borrow_mut();
            let at = r.open.iter().position(|e| {
                let held: v8::Local<v8::Value> = v8::Local::new(scope, &e.promise).into();
                held.strict_equals(taken)
            });
            if let Some(i) = at {
                r.open.remove(i);
                r.taken += 1;
            }
        });
    });
}

/// One rejection as one line: what was rejected, then the top frames of the
/// stack it carries. This is the wait report's line; the job's last word is
/// built from the reason itself, below.
fn rejection_line(scope: &mut v8::PinScope, value: v8::Local<v8::Value>) -> String {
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
}

/// The job's last word on a promise nobody took, in Node's shape: one line
/// naming what it is, then the reason with its own stack, then how many others
/// there are. Node exits 1 here and so does this: the event is a `job.error`,
/// which is what makes a run that failed look failed.
///
/// Called once the loop has nothing left to do, and after the explicit exits, so
/// a `process.exit(n)` the program asked for still wins.
fn unhandled_rejection_event(
    scope: &mut v8::PinScope,
    j: &Job,
) -> Option<serde_json::Value> {
    let mut open: Vec<Reject> = REJECTS.with(|r| std::mem::take(&mut r.borrow_mut().open));
    if open.is_empty() {
        return None;
    }
    let first = open.remove(0);
    let reason = first.reason.as_ref().map(|g| v8::Local::new(&*scope, g));
    let mut msg = match reason {
        Some(v) => format!("UnhandledPromiseRejection: {}", describe(&*scope, v).message),
        None => "UnhandledPromiseRejection".to_string(),
    };
    if let Some(v) = reason {
        let stack = v8::Local::<v8::Object>::try_from(v)
            .ok()
            .and_then(|o| get_prop(&*scope, o, "stack"))
            .filter(|s| s.is_string())
            .map(|s| js_str(&*scope, s))
            .unwrap_or_default();
        for line in stack.lines().skip(1) {
            let t = line.trim();
            if t.is_empty() {
                continue;
            }
            msg.push_str("\n    ");
            msg.push_str(t);
        }
    }
    if !open.is_empty() {
        let n = open.len();
        msg.push_str(&format!(
            "\nand {} more promise{} rejected with no handler",
            n,
            if n == 1 { "" } else { "s" }
        ));
    }
    Some(j.error_event(Caught {
        code: "unhandled-rejection".to_string(),
        message: msg,
        file: None,
        line: 0,
        col: 0,
    }))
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

/// Nothing is left to do: `process.on("beforeExit")` and `process.on("exit")`.
/// True when the program was asked for more and the loop has to look again.
fn process_end(scope: &mut v8::PinScope, j: &Job, asked: bool) -> Result<bool, serde_json::Value> {
    let global = scope.get_current_context().global(scope);
    let f = get_prop(scope, global, "__aetoxProcessEnd").and_then(|f| v8::Local::<v8::Function>::try_from(f).ok());
    let Some(f) = f else { return Ok(false) };
    let arg = v8::Boolean::new(scope, asked);
    let res = {
        v8::tc_scope!(let tc, scope);
        match f.call(tc, global.into(), &[arg.into()]) {
            Some(v) => Ok(v.is_true()),
            None => Err(caught(tc)),
        }
    };
    match res {
        Ok(more) => Ok(more),
        // `process.exit()` in a listener: the loop ends on its code.
        Err(_) if j.exit_code.get().is_some() => Ok(false),
        Err(c) => Err(j.error_event(c)),
    }
}

/// A throw inside a `process.nextTick` callback, handed back to the loop.
///
/// The queue is node's: it runs when what the host called has returned and when the
/// promises have settled, so this runs what is waiting first, and says whether it did.
/// The prelude keeps it (`rust/src/js/prelude.js` `__aetoxTickError`) instead of
/// letting it become a rejected promise nobody holds, and this throws it here, in
/// the host's own `tc_scope` — so it takes the one path a throwing timer callback
/// already takes: `caught`, `job.error`, and the job's exit status (see the fire
/// at the bottom of `pump`). The value thrown is the caller's own error, so the
/// line and stack the report names are still the tick's.
fn tick_error(scope: &mut v8::PinScope, j: &Job) -> Result<bool, serde_json::Value> {
    let global = scope.get_current_context().global(scope);
    let Some(f) = get_prop(scope, global, "__aetoxTickError") else {
        // A context without the prelude's hook (a bare snapshot) has nothing to
        // report, which is not an error.
        return Ok(false);
    };
    let Ok(f) = v8::Local::<v8::Function>::try_from(f) else {
        return Ok(false);
    };
    let res = {
        v8::tc_scope!(let tc, scope);
        match f.call(tc, global.into(), &[]) {
            Some(v) => Ok(v.is_true()),
            None => Err(caught(tc)),
        }
    };
    match res {
        Ok(ran) => Ok(ran),
        Err(c) => {
            // `process.exit()` inside a tick leaves this scope with a
            // termination exception; the loop ends on the exit code, as it does
            // for a timer callback.
            if j.exit_code.get().is_some() {
                return Ok(false);
            }
            Err(j.error_event(c))
        }
    }
}

/// `f` with the tick queue run before it returns (`__aetoxTicked`, prelude.js).
fn ticked<'s>(scope: &mut v8::PinScope<'s, '_>, f: v8::Local<'s, v8::Function>) -> Option<v8::Local<'s, v8::Function>> {
    let global = scope.get_current_context().global(scope);
    let wrap = v8::Local::<v8::Function>::try_from(get_prop(scope, global, "__aetoxTicked")?).ok()?;
    let out = wrap.call(scope, global.into(), &[f.into()])?;
    v8::Local::<v8::Function>::try_from(out).ok()
}

/// Calls one of the prelude's questions, and whether the answer was yes.
fn asked_yes(scope: &mut v8::PinScope, name: &str, args: &[v8::Local<v8::Value>]) -> Result<bool, Caught> {
    let global = scope.get_current_context().global(scope);
    let Some(f) = get_prop(scope, global, name).and_then(|f| v8::Local::<v8::Function>::try_from(f).ok()) else {
        return Ok(false);
    };
    v8::tc_scope!(let tc, scope);
    match f.call(tc, global.into(), args) {
        Some(v) => Ok(v.is_true()),
        None => Err(caught(tc)),
    }
}

/// Hands the promises rejected with nobody to take them to the program, if it listens
/// for them (`process.on('unhandledRejection')`). Those it takes are no failure.
fn tell_rejections(scope: &mut v8::PinScope, j: &Job) -> Option<serde_json::Value> {
    if REJECTS.with(|r| r.borrow().open.is_empty()) {
        return None;
    }
    for e in REJECTS.with(|r| std::mem::take(&mut r.borrow_mut().open)) {
        let reason = match &e.reason {
            Some(g) => v8::Local::new(scope, g),
            None => v8::undefined(scope).into(),
        };
        let promise = v8::Local::new(scope, &e.promise);
        match asked_yes(scope, "__aetoxRejected", &[reason, promise.into()]) {
            Ok(true) => {}
            Ok(false) => REJECTS.with(|r| r.borrow_mut().open.push(e)),
            Err(_) if j.exit_code.get().is_some() => return None,
            Err(c) => return Some(j.error_event(c)),
        }
    }
    None
}

fn pump(
    scope: &mut v8::PinScope,
    mut promise: Option<v8::Local<v8::Promise>>,
) -> Option<serde_json::Value> {
    use std::sync::atomic::Ordering::SeqCst;
    let j = job();
    let id = j.id;
    // How long the loop has gone with nothing settling, and whether that wait
    // has been said out loud already. A job waiting on a promise nobody will
    // settle looks exactly like a job doing work: nothing printed, loop still
    // turning, and only the timeout at the end.
    let mut last_progress = j.real_now_ms();
    let mut waited_reported = false;
    // The program was asked for more work at its end, and none has come since.
    let mut asked = false;
    loop {
        // A microtask checkpoint is where a chain of `await`s actually runs —
        // svelte compiling 200 components is one of them, 20 s long, with no
        // event and no dynamic import in sight. Measured, so that work is not
        // reported as a job that has nothing to do.
        let t_checkpoint = std::time::Instant::now();
        j.iso().perform_microtask_checkpoint();
        // Then the ticks, and the promises those settled, until neither is left. One
        // that threw is the job's failure, reported as a throwing timer's is.
        loop {
            match tick_error(scope, j) {
                Err(ev) => return Some(ev),
                Ok(true) if j.exit_code.get().is_none() && !j.cancel.timed_out.load(SeqCst) => {}
                Ok(_) => break,
            }
        }
        if let Some(ev) = tell_rejections(scope, j) {
            return Some(ev);
        }
        if t_checkpoint.elapsed().as_millis() >= 1 {
            last_progress = j.real_now_ms();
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
            last_progress = j.real_now_ms();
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
            last_progress = j.real_now_ms();
            continue;
        }
        // Ten seconds with nothing settling is not slowness, it is a wait, and
        // which wait is the whole diagnosis: a dynamic import that never
        // resolves, a socket nobody closes, a timer still minutes away. Said
        // once, on stderr, while there is still time to read it.
        if !waited_reported {
            let waited = j.real_now_ms() - last_progress;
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
                    let origin = v8::String::new(scope, "uncaughtException")?.into();
                    let yes = v8::Boolean::new(scope, true).into();
                    match asked_yes(scope, "__aetoxUncaught", &[r, origin, yes]) {
                        Ok(true) => {
                            promise = None;
                            continue;
                        }
                        Err(_) if j.exit_code.get().is_some() => return None,
                        Err(c) => return Some(j.error_event(c)),
                        Ok(false) => {}
                    }
                    let c = describe(scope, r);
                    return Some(j.error_event(c));
                }
                v8::PromiseState::Pending => {}
            }
        }
        // A fake timer is not the loop's to run: only a tick moves that clock
        // and fires it (`native::cb_fake_tick`). Skipping them here is what
        // keeps a test that installs one from freezing or spinning the loop —
        // and what keeps every real timer in this same table running on real
        // time while it is installed.
        let next = {
            let mut timers = j.timers.borrow_mut();
            timers.sort_by(|a, b| {
                a.deadline
                    .partial_cmp(&b.deadline)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(a.seq.cmp(&b.seq))
            });
            timers
                .iter()
                .find(|t| !t.fake)
                .map(|t| (t.deadline, t.id, t.repeat, t.interval))
        };
        // Only timers that are unref'd: they are run while something else keeps
        // the job, and with nothing else it is over, as in node.
        let held = j.timers.borrow().iter().any(|t| !t.fake && !t.unref);
        // A live socket keeps the loop alive the way an open handle does in
        // Node: no timer left is not the end of the job while one is open.
        // (The last word of one that has just gone may still be in the queue.)
        let net_busy = j.net_live() > 0 || j.net.queued();
        // A file operation in flight is an open handle in Node's terms: the
        // loop is not finished while one is outstanding, whatever the timers
        // say. An open descriptor on its own is not (`Job.io` counts the
        // operations, not the fds). An answer that came in after this turn
        // emptied the queue counts too: its thread queues it and only then says
        // it is done, so the two are asked in that order.
        let io_busy = j.io.live() > 0 || j.io.queued();
        // Async work an addon queued keeps the loop alive the way a socket
        // does: `napi_queue_async_work` is an open handle in Node's terms.
        let napi_busy = crate::napi::async_work::live() > 0;
        // An open worker is an open handle in Node's terms: no timer left is
        // not the end of the job while one is running.
        let worker_busy = crate::worker::live(j) > 0;
        let busy = net_busy || io_busy || napi_busy || worker_busy;
        let (deadline, tid, _repeat, interval) = match next.filter(|_| held || busy) {
            Some(t) => t,
            None => {
                // A tick that threw in this turn's checkpoint (`await`
                // continuations, a socket callback) has to be reported before
                // the loop can call the job finished.
                match tick_error(scope, j) {
                    Err(ev) => return Some(ev),
                    Ok(true) => continue,
                    Ok(false) => {}
                }
                if busy {
                    asked = false;
                }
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
                match process_end(scope, j, asked) {
                    Ok(true) => {
                        asked = true;
                        continue;
                    }
                    Ok(false) => return None,
                    Err(ev) => return Some(ev),
                }
            }
        };
        let now = j.real_now_ms();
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
                    if deadline > j.real_now_ms() {
                        continue;
                    }
                }
            }
        }
        asked = false;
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
                    t.deadline = j.real_now_ms() + interval;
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
            last_progress = j.real_now_ms();
        }
    }
}
