//! `node:vm`: a second realm over a second V8 context.
//!
//! A context is a real V8 context, registered by id and kept alive for the
//! job. The sandbox is the object the caller passed: its own properties are
//! copied into the new global when the context is created and before every run,
//! and what a run changed or made is copied back after it. What this is not: a
//! live binding between the two (node contextifies the sandbox itself), so what a
//! function of the realm sets later, called from outside, is seen after the next
//! run. docs/COMPAT.md names it.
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
    /// Each name with the value both sides last had. Before a run what the caller
    /// changed goes in, after it what the script changed or made comes out, and
    /// nothing else: writing every key back turns jsdom's window accessors into
    /// plain undefined properties.
    keys: HashMap<String, v8::Global<v8::Value>>,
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
    let mut keys = HashMap::new();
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
            if key_str.to_rust_string_lossy(&cs) == "globalThis" {
                continue;
            }
            let Some(value) = obj.get(&cs, key_str.into()) else {
                continue;
            };
            let _ = global.set(&cs, key_str.into(), value);
            keys.insert(key_str.to_rust_string_lossy(&cs), v8::Global::new(&cs, value));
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
                keys: HashMap::new(),
            },
        );
    });
    Some((global, id))
}

/// Copies what differs from the last time from one side to the other.
fn carry(scope: &mut v8::PinScope, id: u64, code: &str, into: bool) {
    let Some((ctx, sandbox, mut keys)) = CONTEXTS.with(|m| {
        let mut b = m.borrow_mut();
        let e = b.get_mut(&id)?;
        let sandbox = e.sandbox.clone()?;
        Some((e.ctx.clone(), sandbox, std::mem::take(&mut e.keys)))
    }) else {
        return;
    };
    {
        let ctx = v8::Local::new(&*scope, &ctx);
        let cs = v8::ContextScope::new(scope, ctx);
        let global = ctx.global(&cs);
        let sandbox = v8::Local::new(&cs, &sandbox);
        let (from, to) = if into { (sandbox, global) } else { (global, sandbox) };
        let mut names: Vec<String> = Vec::new();
        if let Some(own) = from.get_own_property_names(&cs, v8::GetPropertyNamesArgs::default()) {
            for i in 0..own.length() {
                if let Some(k) = own.get_index(&cs, i) {
                    names.push(k.to_rust_string_lossy(&cs));
                }
            }
        }
        if !into {
            // `this.Error = Error` changes nothing here, and in node it gives the
            // sandbox a property: happy-dom gets its language that way.
            for c in THIS_SET.captures_iter(code) {
                if !keys.contains_key(&c[1]) && !names.iter().any(|n| *n == c[1]) {
                    names.push(c[1].to_string());
                }
            }
        }
        // The realm's own name for itself: a sandbox that has one as well (a
        // window's `globalThis`) would hide the language from the script.
        for n in names.into_iter().filter(|n| n != "globalThis") {
            let Some(k) = v8::String::new(&cs, &n) else { continue };
            let Some(v) = from.get(&cs, k.into()) else { continue };
            if keys.get(&n).is_some_and(|was| v8::Local::new(&cs, was).strict_equals(v)) {
                continue;
            }
            let _ = to.set(&cs, k.into(), v);
            keys.insert(n, v8::Global::new(&cs, v));
        }
    }
    CONTEXTS.with(|m| {
        if let Some(e) = m.borrow_mut().get_mut(&id) {
            e.keys = keys;
        }
    });
}

static THIS_SET: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"\b(?:this|globalThis)\.([A-Za-z_$][\w$]*)\s*=[^=]").unwrap());

/// What a script that did not end well leaves: its own exception, or words.
pub enum Failed<'s> {
    Threw(v8::Local<'s, v8::Value>),
    Says(String),
}

/// Run `code` in the realm `id` and answer what it evaluated to.
pub fn run<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    id: u64,
    code: &str,
    filename: &str,
) -> Result<v8::Local<'s, v8::Value>, Failed<'s>> {
    let ctx = CONTEXTS.with(|m| {
        let b = m.borrow();
        b.get(&id)
            .map(|e| v8::Local::new(&*scope, &e.ctx))
            .ok_or_else(|| Failed::Says(format!("vm: no context with id {}", id)))
    })?;
    carry(scope, id, code, true);
    let result = {
        let mut cs = v8::ContextScope::new(scope, ctx);
        let Some(src) = v8::String::new(&cs, code) else {
            return Err(Failed::Says("vm: source too large".to_string()));
        };
        let name = v8::String::new(&cs, filename).unwrap_or_else(|| v8::String::empty(&cs));
        let origin = v8::ScriptOrigin::new(
            &cs, name.into(), 0, 0, false, 0, None, false, false, false, None,
        );
        v8::tc_scope!(let tc, &mut cs);
        let Some(script) = v8::Script::compile(tc, src, Some(&origin)) else {
            let why = tc.exception().map_or(Failed::Says("compile failed".into()), Failed::Threw);
            return Err(why);
        };
        match script.run(tc) {
            Some(v) => v,
            None => {
                let why = tc.exception().map_or(Failed::Says("script threw".into()), Failed::Threw);
                return Err(why);
            }
        }
    };
    carry(scope, id, code, false);
    Ok(result)
}

/// Run `code` in the realm the caller is already in — `runInThisContext`.
pub fn run_here<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    code: &str,
    filename: &str,
) -> Result<v8::Local<'s, v8::Value>, Failed<'s>> {
    let Some(src) = v8::String::new(scope, code) else {
        return Err(Failed::Says("vm: source too large".to_string()));
    };
    let name = v8::String::new(scope, filename).unwrap_or_else(|| v8::String::empty(scope));
    let origin = v8::ScriptOrigin::new(
        scope, name.into(), 0, 0, false, 0, None, false, false, false, None,
    );
    v8::tc_scope!(let tc, scope);
    let Some(script) = v8::Script::compile(tc, src, Some(&origin)) else {
        let why = tc.exception().map_or(Failed::Says("compile failed".into()), Failed::Threw);
        return Err(why);
    };
    match script.run(tc) {
        Some(v) => Ok(v),
        None => {
            let why = tc.exception().map_or(Failed::Says("script threw".into()), Failed::Threw);
            Err(why)
        }
    }
}
