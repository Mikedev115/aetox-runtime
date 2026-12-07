//! Module graph, TS strip at load time, and the event loop.

use crate::host::*;
use crate::loader::{self, Resolved};
use crate::proto::JobSpec;
use crate::strip;
use serde_json::json;
use std::path::{Path, PathBuf};

pub fn execute(scope: &mut v8::PinScope, spec: &JobSpec, _id: u64) -> Option<serde_json::Value> {
    let t_exec = std::time::Instant::now();
    let j = job();
    let ctx = scope.get_current_context();
    crate::native::install_bridge(scope, ctx);
    crate::host::timing("bridge", t_exec);

    if let Some(e) = run_prelude(scope) {
        return Some(j.error_event(Caught::internal(format!("prelude: {}", e))));
    }
    crate::host::timing("prelude", t_exec);

    let entry_abs = match loader::resolve(&spec.entry, None, &j.cwd, &j.store) {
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
    };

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
            "timing modules        {:7.2} ms compile, {:7.2} ms read, {:7.2} ms resolve over {} modules",
            j.compile_ms.get(),
            j.read_ms.get(),
            j.resolve_ms.get(),
            j.module_count.get()
        );
    }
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
        return Some(json!({"v":0,"ev":"job.killed","id":j.id,"reason":"timeout","ms":j.ms()}));
    }
    if j.cancel.heap_out.load(std::sync::atomic::Ordering::SeqCst) {
        return Some(json!({"v":0,"ev":"job.killed","id":j.id,"reason":"heap","ms":j.ms()}));
    }
    if j.cancel.cancelled.load(std::sync::atomic::Ordering::SeqCst) {
        return Some(json!({"v":0,"ev":"job.error","id":j.id,"code":"canceled",
            "message":"job canceled","loc":null,"ms":j.ms()}));
    }
    Some(json!({"v":0,"ev":"job.result","id":j.id,"ok":true,
        "ms":j.ms(),"peak_heap_mb":j.peak_mb()}))
}

pub fn killed_check(j: &Job) -> Option<serde_json::Value> {
    use std::sync::atomic::Ordering::SeqCst;
    if j.cancel.timed_out.load(SeqCst) {
        j.iso().cancel_terminate_execution();
        return Some(json!({"v":0,"ev":"job.killed","id":j.id,"reason":"timeout","ms":j.ms()}));
    }
    if j.cancel.heap_out.load(SeqCst) {
        j.iso().cancel_terminate_execution();
        return Some(json!({"v":0,"ev":"job.killed","id":j.id,"reason":"heap","ms":j.ms()}));
    }
    if j.cancel.cancelled.load(SeqCst) {
        return Some(json!({"v":0,"ev":"job.error","id":j.id,"code":"canceled",
            "message":"job canceled","loc":null,"ms":j.ms()}));
    }
    None
}

fn run_prelude(scope: &mut v8::PinScope) -> Option<String> {
    let src = v8::String::new(scope, PRELUDE)?;
    let name = v8::String::new(scope, "<aetox:prelude>")?;
    let origin = v8::ScriptOrigin::new(
        scope, name.into(), 0, 0, false, 0, None, false, false, false, None,
    );
    v8::tc_scope!(let tc, scope);
    let script = v8::Script::compile(tc, src, Some(&origin));
    let Some(script) = script else {
        return Some("compile failed".into());
    };
    if script.run(tc).is_none() {
        return Some("run failed".into());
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
    let filename = v8::String::new(scope, &abs.display().to_string())?;
    let wrapped = format!(
        "(function (exports, require, module, __filename, __dirname) {{\n{}\n}})",
        raw
    );
    let src = v8::String::new(scope, &wrapped)?;
    let fail = {
        v8::tc_scope!(let tc, scope);
        match v8::Script::compile(tc, src, None) {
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

fn cb_cjs_require(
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
    if let Some(v) = load_cjs(scope, &p) {
        rv.set(v);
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
        "fs" => "const m = globalThis.__aetoxBuiltins.fs;\nexport default m;\nexport const readFileSync = m.readFileSync;\nexport const writeFileSync = m.writeFileSync;\nexport const appendFileSync = m.appendFileSync;\nexport const existsSync = m.existsSync;\nexport const readdirSync = m.readdirSync;\nexport const statSync = m.statSync;\nexport const lstatSync = m.lstatSync;\nexport const mkdirSync = m.mkdirSync;\nexport const rmSync = m.rmSync;\nexport const unlinkSync = m.unlinkSync;\nexport const renameSync = m.renameSync;\nexport const realpathSync = m.realpathSync;\nexport const constants = m.constants;\n",
        "path" => "const m = globalThis.__aetoxBuiltins.path;\nexport default m;\nexport const join = m.join;\nexport const resolve = m.resolve;\nexport const dirname = m.dirname;\nexport const basename = m.basename;\nexport const extname = m.extname;\nexport const sep = m.sep;\nexport const delimiter = m.delimiter;\nexport const posix = m.posix;\nexport const normalize = m.normalize;\nexport const isAbsolute = m.isAbsolute;\nexport const relative = m.relative;\nexport const parse = m.parse;\n",
        "url" => "const m = globalThis.__aetoxBuiltins.url;\nexport default m;\nexport const URL = m.URL;\nexport const URLSearchParams = m.URLSearchParams;\nexport const fileURLToPath = m.fileURLToPath;\nexport const pathToFileURL = m.pathToFileURL;\nexport const format = m.format;\n",
        "process" => "const m = globalThis.__aetoxBuiltins.process;\nexport default m;\nexport const argv = m.argv;\nexport const env = m.env;\nexport const exit = m.exit;\nexport const cwd = m.cwd;\nexport const platform = m.platform;\nexport const versions = m.versions;\nexport const nextTick = m.nextTick;\n",
        "buffer" => "const m = globalThis.__aetoxBuiltins.buffer;\nexport default m;\nexport const Buffer = m.Buffer;\nexport const constants = m.constants;\n",
        // The test API the runtime answers itself: a test file's `from 'vitest'`
        // must not reach the real vitest, which needs the Node process this
        // runtime exists to replace.
        "vitest" => include_str!("js/vitest.js"),
        "crypto" => "const m = globalThis.__aetoxBuiltins.crypto;\nexport default m;\nexport const randomUUID = m.randomUUID;\nexport const getRandomValues = m.getRandomValues;\nexport const randomBytes = m.randomBytes;\nexport const randomInt = m.randomInt;\n",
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
        if loader::format_of(abs) == loader::Format::Cjs {
            match cjs_wrapper_source(scope, abs) {
                Some(s) => (display, s),
                None => return None,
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
        let stripped = if ext == "ts" || ext == "mts" {
            match strip::strip_ts(&raw) {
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

    let sid = j.next_sid.get();
    j.next_sid.set(sid + 1);
    let src = v8::String::new(scope, &source)?;
    let name = v8::String::new(scope, &display)?;
    let origin = v8::ScriptOrigin::new(
        scope, name.into(), 0, 0, false, sid, None, false, false, true, None,
    );
    let compiled = {
        v8::tc_scope!(let tc, scope);
        let mut source_ = v8::script_compiler::Source::new(src, Some(&origin));
        let t_compile = std::time::Instant::now();
        match v8::script_compiler::compile_module(tc, &mut source_) {
            Some(m) => {
                j.compile_ms
                    .set(j.compile_ms.get() + t_compile.elapsed().as_secs_f64() * 1000.0);
                j.module_count.set(j.module_count.get() + 1);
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
    let t_resolve = std::time::Instant::now();
    let spec = specifier.to_rust_string_lossy(scope);
    let importer_abs = importer_of(scope, referrer);
    let out = match loader::resolve(&spec, importer_abs.as_deref(), &j.cwd, &j.store) {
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
    j.resolve_ms
        .set(j.resolve_ms.get() + t_resolve.elapsed().as_secs_f64() * 1000.0);
    j.resolve_count.set(j.resolve_count.get() + 1);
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

fn pump(
    scope: &mut v8::PinScope,
    promise: Option<v8::Local<v8::Promise>>,
) -> Option<serde_json::Value> {
    use std::sync::atomic::Ordering::SeqCst;
    let j = job();
    let id = j.id;
    loop {
        j.iso().perform_microtask_checkpoint();
        j.sample_heap(scope);
        let mut settled = 0usize;
        {
            let mut pend = j.pending.borrow_mut();
            let mut i = 0;
            while i < pend.len() {
                let p = v8::Local::new(scope, &pend[i].promise);
                match p.state() {
                    v8::PromiseState::Fulfilled => {
                        let r = v8::Local::new(scope, &pend[i].resolver);
                        let ns = v8::Local::new(scope, &pend[i].ns);
                        r.resolve(scope, ns);
                        pend.remove(i);
                        settled += 1;
                    }
                    v8::PromiseState::Rejected => {
                        let r = v8::Local::new(scope, &pend[i].resolver);
                        let e = p.result(scope);
                        r.reject(scope, e);
                        pend.remove(i);
                        settled += 1;
                    }
                    v8::PromiseState::Pending => i += 1,
                }
            }
        }
        if settled > 0 {
            continue;
        }
        if j.cancel.timed_out.load(SeqCst) {
            j.iso().cancel_terminate_execution();
            return Some(json!({"v":0,"ev":"job.killed","id":id,"reason":"timeout","ms":j.ms()}));
        }
        if j.cancel.heap_out.load(SeqCst) {
            j.iso().cancel_terminate_execution();
            return Some(json!({"v":0,"ev":"job.killed","id":id,"reason":"heap","ms":j.ms()}));
        }
        if j.cancel.cancelled.load(SeqCst) {
            j.iso().cancel_terminate_execution();
            return Some(json!({"v":0,"ev":"job.error","id":id,"code":"canceled",
                "message":"job canceled","loc":null,"ms":j.ms()}));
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
        let (deadline, tid, _repeat, interval) = next?;
        let now = j.now_ms();
        if deadline > now {
            if j.deterministic {
                j.advance_to(deadline);
            } else if deadline - now > 1.0 {
                j.sleep_real(deadline - now);
            }
        }
        {
            let mut timers = j.timers.borrow_mut();
            if let Some(t) = timers.iter_mut().find(|t| t.id == tid) {
                if t.repeat {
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
    }
}
