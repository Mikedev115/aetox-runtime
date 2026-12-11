//! `node:vm`: a second realm over a second V8 context.
//!
//! A context is a real V8 context, registered by id and kept alive for the
//! job. The sandbox is the object the caller passed: its own properties are
//! copied into the new global when the context is created, and copied back
//! after every run, so a value the script changed is the value the caller
//! reads. What this is not: a live binding between the sandbox and the global
//! (Node contextifies the sandbox itself as a proxy), so a property *added* to
//! the sandbox after `createContext` is not a global of that realm until the
//! next run copies it in — and `globalThis` inside the realm is the V8 global,
//! not the sandbox. docs/COMPAT.md names both.
//!
//! The timeout is the job's, not a script's: `host::run_job` already kills a
//! job that runs past its wall limit. `vm` accepts the option and COMPAT says
//! what it does, rather than pretending a 5 ms cap on a 3 s job means anything.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

struct Entry {
    ctx: v8::Global<v8::Context>,
    /// `None` for a raw context (`DONT_CONTEXTIFY`): the caller works on the
    /// real global object, so there is no sandbox to copy back into.
    sandbox: Option<v8::Global<v8::Object>>,
    /// Each key with the value it was given at creation. A run copies back
    /// only keys whose value is no longer that one: writing every key back
    /// turns jsdom's window accessors into plain undefined properties.
    keys: Vec<(v8::Global<v8::Value>, v8::Global<v8::Value>)>,
}

thread_local! {
    static CONTEXTS: RefCell<HashMap<u64, Entry>> = RefCell::new(HashMap::new());
    static NEXT_ID: Cell<u64> = const { Cell::new(1) };
}

/// One job's contexts die with the job; a later job must not reach a realm the
/// one before it left behind.
pub fn clear() {
    CONTEXTS.with(|c| c.borrow_mut().clear());
    NEXT_ID.with(|c| c.set(1));
}

/// The realm a `vm` context starts from: index 1 of the startup blob, which
/// `snapshot::create_with` fills with an empty context (no prelude).
///
/// `Context::new` here would restore the blob's *default* context instead — the
/// prelude's — and every realm would carry `process`, `Buffer`, `__aetox` and
/// the whole node:* table with it. `from_snapshot` answers `None` when the blob
/// has no second context (an older snapshot), and a full realm is wrong in the
/// way this module documents but better than no realm at all.
fn bare_context<'s>(scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Context> {
    // Index 0 is the first context `add_context` added — the bare one. The
    // blob's *default* context (the prelude's) is not reachable this way at all;
    // `Context::new` is what restores it, which is why the fallback below is the
    // old behaviour rather than a different realm.
    match v8::Context::from_snapshot(scope, 0, Default::default()) {
        Some(ctx) => ctx,
        None => v8::Context::new(scope, Default::default()),
    }
}

/// Create a context and answer its id. The sandbox's own property names are
/// read once and kept: they are also the list a run copies back.
pub fn create(scope: &mut v8::PinScope, sandbox: v8::Local<v8::Value>) -> Option<u64> {
    let obj = if sandbox.is_object() {
        sandbox.to_object(scope)?
    } else {
        v8::Object::new(scope)
    };
    let ctx = bare_context(scope);
    // A fresh context gets a security token of its own, and a global property
    // written from the caller's realm then reads as "no access" inside it.
    // Sharing the caller's token is what makes the sandbox reachable; the
    // isolate's "default" is a different object.
    let token = scope.get_current_context().get_security_token(scope);
    ctx.set_security_token(token);
    let mut keys: Vec<(v8::Global<v8::Value>, v8::Global<v8::Value>)> = Vec::new();
    {
        let cs = v8::ContextScope::new(scope, ctx);
        let global = ctx.global(&cs);
        let names = obj.get_own_property_names(&cs, v8::GetPropertyNamesArgs::default())?;
        for i in 0..names.length() {
            let Some(key) = names.get_index(&cs, i) else {
                continue;
            };
            let Ok(key_str) = key.to_string(&cs).ok_or(()) else {
                continue;
            };
            // A key whose getter throws (jsdom's window has a few that only
            // answer after a document exists) is skipped, not fatal: the
            // caller's realm is untouched either way.
            let Some(value) = obj.get(&cs, key_str.into()) else {
                continue;
            };
            let _ = global.set(&cs, key_str.into(), value);
            let kv: v8::Local<v8::Value> = key_str.into();
            keys.push((v8::Global::new(&cs, kv), v8::Global::new(&cs, value)));
        }
    }
    let id = NEXT_ID.with(|c| {
        let v = c.get();
        c.set(v + 1);
        v
    });
    CONTEXTS.with(|m| {
        m.borrow_mut().insert(
            id,
            Entry {
                ctx: v8::Global::new(scope, ctx),
                sandbox: Some(v8::Global::new(scope, obj)),
                keys,
            },
        );
    });
    Some(id)
}

/// `vm.createContext(vm.constants.DONT_CONTEXTIFY)`: a context whose real
/// global object is handed to the caller (jsdom 29 builds its window on it).
/// Answers the global and the id; the JS wrapper keys its WeakMap by object.
pub fn create_raw<'s>(scope: &mut v8::PinScope<'s, '_>) -> Option<(v8::Local<'s, v8::Object>, u64)> {
    let ctx = bare_context(scope);
    let token = scope.get_current_context().get_security_token(scope);
    ctx.set_security_token(token);
    let id = NEXT_ID.with(|c| {
        let v = c.get();
        c.set(v + 1);
        v
    });
    let cs = v8::ContextScope::new(scope, ctx);
    let global = ctx.global(&cs);
    CONTEXTS.with(|m| {
        m.borrow_mut().insert(
            id,
            Entry {
                ctx: v8::Global::new(&cs, ctx),
                sandbox: None,
                keys: Vec::new(),
            },
        );
    });
    Some((global, id))
}

/// Run `code` in the realm `id` and answer what it evaluated to.
pub fn run<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    id: u64,
    code: &str,
    filename: &str,
) -> Result<v8::Local<'s, v8::Value>, String> {
    let ctx = CONTEXTS.with(|m| {
        let b = m.borrow();
        b.get(&id)
            .map(|e| v8::Local::new(&*scope, &e.ctx))
            .ok_or_else(|| format!("vm: no context with id {}", id))
    })?;
    let result = {
        let mut cs = v8::ContextScope::new(scope, ctx);
        let Some(src) = v8::String::new(&cs, code) else {
            return Err("vm: source too large".to_string());
        };
        let name = v8::String::new(&cs, filename).unwrap_or_else(|| v8::String::empty(&cs));
        let origin = v8::ScriptOrigin::new(
            &cs, name.into(), 0, 0, false, 0, None, false, false, false, None,
        );
        v8::tc_scope!(let tc, &mut cs);
        let Some(script) = v8::Script::compile(tc, src, Some(&origin)) else {
            let why = tc
                .exception()
                .map(|e| e.to_rust_string_lossy(tc))
                .unwrap_or_else(|| "compile failed".into());
            return Err(why);
        };
        match script.run(tc) {
            Some(v) => v,
            None => {
                let why = tc
                    .exception()
                    .map(|e| e.to_rust_string_lossy(tc))
                    .unwrap_or_else(|| "script threw".into());
                return Err(why);
            }
        }
    };
    // Copy the values the script changed back onto the sandbox, so the caller
    // sees them from its own realm.
    CONTEXTS.with(|m| {
        let b = m.borrow();
        let Some(e) = b.get(&id) else { return };
        let Some(sandbox_global) = e.sandbox.as_ref() else {
            return;
        };
        {
            let sandbox = v8::Local::new(&*scope, sandbox_global);
            let c = v8::Local::new(&*scope, &e.ctx);
            let global = c.global(&*scope);
            for (k, initial) in &e.keys {
                let key = v8::Local::new(&*scope, k);
                let init = v8::Local::new(&*scope, initial);
                if let Some(v) = global.get(&*scope, key) {
                    if !v.strict_equals(init) {
                        let _ = sandbox.set(&*scope, key, v);
                    }
                }
            }
        }
    });
    Ok(result)
}

/// Run `code` in the realm the caller is already in — `runInThisContext`.
pub fn run_here<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    code: &str,
    filename: &str,
) -> Result<v8::Local<'s, v8::Value>, String> {
    let Some(src) = v8::String::new(scope, code) else {
        return Err("vm: source too large".to_string());
    };
    let name = v8::String::new(scope, filename).unwrap_or_else(|| v8::String::empty(scope));
    let origin = v8::ScriptOrigin::new(
        scope, name.into(), 0, 0, false, 0, None, false, false, false, None,
    );
    v8::tc_scope!(let tc, scope);
    let Some(script) = v8::Script::compile(tc, src, Some(&origin)) else {
        let why = tc
            .exception()
            .map(|e| e.to_rust_string_lossy(tc))
            .unwrap_or_else(|| "compile failed".into());
        return Err(why);
    };
    match script.run(tc) {
        Some(v) => Ok(v),
        None => {
            let why = tc
                .exception()
                .map(|e| e.to_rust_string_lossy(tc))
                .unwrap_or_else(|| "script threw".into());
            Err(why)
        }
    }
}
