//! Objects: properties and elements, arrays, classes, wraps, refs, promises
//! and the calls an addon makes back into JavaScript.
//!
//! A JS object is where an addon's own shape lives, so most of these are one
//! V8 call and a status. The two that are not are `napi_define_class` (a
//! FunctionTemplate whose prototype carries the addon's methods) and the
//! accessor half of `napi_define_properties` (V8 has no per-accessor data on a
//! template, so the descriptor goes through the real `Object.defineProperty`).

use super::*;
use std::cell::Cell;
use std::ffi::c_void;

/// `napi_property_descriptor`, in the order the header declares it.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PropertyDescriptor {
    pub utf8name: *const u8,
    pub name: napi_value,
    pub method: Option<napi_callback>,
    pub getter: Option<napi_callback>,
    pub setter: Option<napi_callback>,
    pub value: napi_value,
    pub attributes: u32,
    pub data: *mut c_void,
}

const ATTR_WRITABLE: u32 = 1;
const ATTR_ENUMERABLE: u32 = 2;
const ATTR_CONFIGURABLE: u32 = 4;
const ATTR_STATIC: u32 = 1 << 10;

fn v8_attr(a: u32) -> v8::PropertyAttribute {
    let mut out = v8::PropertyAttribute::NONE;
    if a & ATTR_WRITABLE == 0 {
        out = out | v8::PropertyAttribute::READ_ONLY;
    }
    if a & ATTR_ENUMERABLE == 0 {
        out = out | v8::PropertyAttribute::DONT_ENUM;
    }
    if a & ATTR_CONFIGURABLE == 0 {
        out = out | v8::PropertyAttribute::DONT_DELETE;
    }
    out
}

/// A JS function backed by an addon callback, with its data carried in the V8
/// function's data slot.
pub fn make_function<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    env: napi_env,
    cb: napi_callback,
    data: *mut c_void,
    name: Option<&str>,
    length: i32,
) -> Option<v8::Local<'s, v8::Function>> {
    let id = func_new(env, cb, data);
    let tag = v8::Integer::new(scope, id);
    let f = v8::Function::builder(trampoline)
        .data(tag.into())
        .length(length)
        .build(scope)?;
    // V8 has no name on the builder; setting it after the fact is what the
    // builder does internally anyway.
    if let Some(n) = name {
        if let Some(s) = v8::String::new(scope, n) {
            f.set_name(s);
        }
    }
    Some(f)
}

#[no_mangle]
pub unsafe extern "C" fn napi_create_function(
    _env: napi_env,
    name: *const u8,
    len: usize,
    cb: Option<napi_callback>,
    data: *mut c_void,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(cb) = cb else {
        return NAPI_INVALID_ARG;
    };
    // `len` is the length of the *name*; the function's own `length` is 0 until
    // the addon says otherwise, exactly as Node leaves it.
    let name = text(name, len).unwrap_or_default();
    let label = if name.is_empty() { None } else { Some(name.as_str()) };
    match make_function(scope, current_env(), cb, data, label, 0) {
        Some(f) => {
            unsafe { *result = as_raw(f.into()) };
            NAPI_OK
        }
        None => NAPI_PENDING_EXCEPTION,
    }
}

/// `Object.defineProperty(target, key, descriptor)`, for the accessors V8's
/// template API cannot carry data for. Going through the real builtin also
/// means the descriptor obeys the same rules as one written in JavaScript.
fn js_define_property(
    scope: &mut v8::PinScope,
    target: v8::Local<v8::Object>,
    key: v8::Local<v8::Name>,
    desc: v8::Local<v8::Object>,
) -> bool {
    let global = scope.get_current_context().global(scope);
    let Some(ctor) = crate::host::get_prop(scope, global, "Object") else {
        return false;
    };
    let Ok(ctor) = v8::Local::<v8::Object>::try_from(ctor) else {
        return false;
    };
    let Some(dp) = crate::host::get_prop(scope, ctor, "defineProperty") else {
        return false;
    };
    let Ok(dp) = v8::Local::<v8::Function>::try_from(dp) else {
        return false;
    };
    let undef = v8::undefined(scope);
    dp.call(scope, undef.into(), &[target.into(), key.into(), desc.into()])
        .is_some()
}

fn set_key(scope: &mut v8::PinScope, obj: v8::Local<v8::Object>, k: &str, v: v8::Local<v8::Value>) {
    if let Some(key) = v8::String::new(scope, k) {
        let _ = obj.set(scope, key.into(), v);
    }
}

fn set_key_bool(scope: &mut v8::PinScope, obj: v8::Local<v8::Object>, k: &str, b: bool) {
    set_key(scope, obj, k, v8::Boolean::new(scope, b).into());
}

/// One descriptor, applied to `target` (a prototype for instance members, the
/// constructor for static ones).
fn apply_descriptor(
    scope: &mut v8::PinScope,
    env: napi_env,
    target: v8::Local<v8::Object>,
    d: &PropertyDescriptor,
) -> bool {
    let Some(key) = prop_key(scope, d.utf8name, d.name) else {
        return false;
    };
    let attr = d.attributes & !ATTR_STATIC;
    match (d.method, d.getter, d.setter) {
        (Some(cb), _, _) => {
            let Some(f) = make_function(scope, env, cb, d.data, None, 0) else {
                return false;
            };
            target
                .define_own_property(scope, key, f.into(), v8_attr(attr))
                .unwrap_or(false)
        }
        (None, g, s) if g.is_some() || s.is_some() => {
            let desc = v8::Object::new(scope);
            if let Some(g) = g {
                match make_function(scope, env, g, d.data, Some("get"), 0) {
                    Some(f) => set_key(scope, desc, "get", f.into()),
                    None => return false,
                }
            }
            if let Some(s) = s {
                match make_function(scope, env, s, d.data, Some("set"), 1) {
                    Some(f) => set_key(scope, desc, "set", f.into()),
                    None => return false,
                }
            }
            set_key_bool(scope, desc, "enumerable", attr & ATTR_ENUMERABLE != 0);
            set_key_bool(scope, desc, "configurable", attr & ATTR_CONFIGURABLE != 0);
            js_define_property(scope, target, key, desc)
        }
        _ => {
            let v = if d.value.is_null() {
                v8::undefined(scope).into()
            } else {
                unsafe { as_value(d.value) }
            };
            target
                .define_own_property(scope, key, v, v8_attr(attr))
                .unwrap_or(false)
        }
    }
}

// ---- objects and arrays --------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_create_object(
    _env: napi_env,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = as_raw(v8::Object::new(scope).into()) };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_set_named_property(
    _env: napi_env,
    object: napi_value,
    name: *const u8,
    value: napi_value,
) -> napi_status {
    let scope = sc!();
    if value.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(name) = text(name, NAPI_AUTO_LENGTH) else {
        return NAPI_INVALID_ARG;
    };
    let Some(obj) = (unsafe { as_obj(object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    let Some(key) = v8::String::new(scope, &name) else {
        return NAPI_GENERIC_FAILURE;
    };
    match obj.set(scope, key.into(), unsafe { as_value(value) }) {
        Some(_) => NAPI_OK,
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_create_array(
    _env: napi_env,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = as_raw(v8::Array::new(scope, 0).into()) };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_create_array_with_length(
    _env: napi_env,
    length: usize,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let n = i32::try_from(length).unwrap_or(i32::MAX);
    unsafe { *result = as_raw(v8::Array::new(scope, n).into()) };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_is_array(
    _env: napi_env,
    value: napi_value,
    result: *mut bool,
) -> napi_status {
    let _scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = as_value(value).is_array() };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_array_length(
    _env: napi_env,
    value: napi_value,
    result: *mut u32,
) -> napi_status {
    let _scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Ok(a) = v8::Local::<v8::Array>::try_from(unsafe { as_value(value) }) else {
        return NAPI_ARRAY_EXPECTED;
    };
    unsafe { *result = a.length() };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_global(
    _env: napi_env,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let g = scope.get_current_context().global(scope);
    unsafe { *result = as_raw(g.into()) };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_prototype(
    _env: napi_env,
    object: napi_value,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if object.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(obj) = (unsafe { as_obj(object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    match obj.get_prototype(scope) {
        Some(p) => {
            unsafe { *result = as_raw(p) };
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

// ---- properties ----------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_set_property(
    _env: napi_env,
    object: napi_value,
    key: napi_value,
    value: napi_value,
) -> napi_status {
    let scope = sc!();
    if object.is_null() || key.is_null() || value.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(obj) = (unsafe { as_obj(object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    match obj.set(scope, unsafe { as_value(key) }, unsafe { as_value(value) }) {
        Some(_) => NAPI_OK,
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_property(
    _env: napi_env,
    object: napi_value,
    key: napi_value,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if object.is_null() || key.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(obj) = (unsafe { as_obj(object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    match obj.get(scope, unsafe { as_value(key) }) {
        Some(v) => {
            unsafe { *result = as_raw(v) };
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_has_property(
    _env: napi_env,
    object: napi_value,
    key: napi_value,
    result: *mut bool,
) -> napi_status {
    let scope = sc!();
    if object.is_null() || key.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(obj) = (unsafe { as_obj(object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    // Node's napi_has_property asks the whole prototype chain; only
    // napi_has_own_property stops at the object.
    match obj.has(scope, unsafe { as_value(key) }) {
        Some(has) => {
            unsafe { *result = has };
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_has_own_property(
    _env: napi_env,
    object: napi_value,
    key: napi_value,
    result: *mut bool,
) -> napi_status {
    let scope = sc!();
    if object.is_null() || key.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(obj) = (unsafe { as_obj(object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    let Some(name) = v8::Local::<v8::Name>::try_from(unsafe { as_value(key) }).ok() else {
        return NAPI_NAME_EXPECTED;
    };
    match obj.has_own_property(scope, name) {
        Some(has) => {
            unsafe { *result = has };
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_delete_property(
    _env: napi_env,
    object: napi_value,
    key: napi_value,
    result: *mut bool,
) -> napi_status {
    let scope = sc!();
    if object.is_null() || key.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(obj) = (unsafe { as_obj(object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    match obj.delete(scope, unsafe { as_value(key) }) {
        Some(ok) => {
            if !result.is_null() {
                unsafe { *result = ok };
            }
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_named_property(
    _env: napi_env,
    object: napi_value,
    name: *const u8,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if object.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(key) = text(name, NAPI_AUTO_LENGTH) else {
        return NAPI_INVALID_ARG;
    };
    let Some(obj) = (unsafe { as_obj(object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    match crate::host::get_prop(scope, obj, &key) {
        Some(v) => {
            unsafe { *result = as_raw(v) };
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_has_named_property(
    _env: napi_env,
    object: napi_value,
    name: *const u8,
    result: *mut bool,
) -> napi_status {
    let scope = sc!();
    if object.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(t) = text(name, NAPI_AUTO_LENGTH) else {
        return NAPI_INVALID_ARG;
    };
    let Some(obj) = (unsafe { as_obj(object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    let Some(key) = v8::String::new(scope, &t) else {
        return NAPI_GENERIC_FAILURE;
    };
    match obj.has(scope, key.into()) {
        Some(has) => {
            unsafe { *result = has };
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_set_element(
    _env: napi_env,
    object: napi_value,
    index: u32,
    value: napi_value,
) -> napi_status {
    let scope = sc!();
    if object.is_null() || value.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(obj) = (unsafe { as_obj(object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    match obj.set_index(scope, index, unsafe { as_value(value) }) {
        Some(_) => NAPI_OK,
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_element(
    _env: napi_env,
    object: napi_value,
    index: u32,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if object.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(obj) = (unsafe { as_obj(object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    match obj.get_index(scope, index) {
        Some(v) => {
            unsafe { *result = as_raw(v) };
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_has_element(
    _env: napi_env,
    object: napi_value,
    index: u32,
    result: *mut bool,
) -> napi_status {
    let scope = sc!();
    if object.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(obj) = (unsafe { as_obj(object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    match obj.has_index(scope, index) {
        Some(has) => {
            unsafe { *result = has };
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_delete_element(
    _env: napi_env,
    object: napi_value,
    index: u32,
    result: *mut bool,
) -> napi_status {
    let scope = sc!();
    if object.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(obj) = (unsafe { as_obj(object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    match obj.delete_index(scope, index) {
        Some(ok) => {
            if !result.is_null() {
                unsafe { *result = ok };
            }
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

// ---- defining ------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_define_properties(
    env: napi_env,
    object: napi_value,
    property_count: usize,
    properties: *const PropertyDescriptor,
) -> napi_status {
    let scope = sc!();
    if object.is_null() || (properties.is_null() && property_count > 0) {
        return NAPI_INVALID_ARG;
    }
    let Some(obj) = (unsafe { as_obj(object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    let target: v8::Local<v8::Object> = obj;
    let list = unsafe { std::slice::from_raw_parts(properties, property_count) };
    for d in list {
        if !apply_descriptor(scope, env, target, d) {
            return NAPI_GENERIC_FAILURE;
        }
    }
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_define_class(
    env: napi_env,
    name: *const u8,
    name_len: usize,
    constructor: Option<napi_callback>,
    data: *mut c_void,
    property_count: usize,
    properties: *const PropertyDescriptor,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() || (properties.is_null() && property_count > 0) {
        return NAPI_INVALID_ARG;
    }
    let class_name = text(name, name_len).unwrap_or_default();
    // The addon's constructor keeps its own registry slot so a subclass that
    // forwards `new` (the JS `class X extends Y` shape) reports the right new
    // target; V8's FunctionTemplate callback is the same one either way.
    let id = match constructor {
        Some(cb) => func_new(env, cb, data),
        // A class with no constructor still constructs: Node makes the empty
        // function for it.
        None => -1,
    };
    let tag = v8::Integer::new(scope, id);
    let template = v8::FunctionTemplate::builder(class_trampoline)
        .data(tag.into())
        .build(scope);
    if let Some(n) = v8::String::new(scope, &class_name) {
        template.set_class_name(n);
    }
    let Some(func) = template.get_function(scope) else {
        return NAPI_GENERIC_FAILURE;
    };
    if let Some(n) = v8::String::new(scope, &class_name) {
        func.set_name(n);
    }
    // The instance members live on `Class.prototype`, which for a
    // FunctionTemplate is the prototype the instances are built with.
    let Some(proto_v) = crate::host::get_prop(scope, func.into(), "prototype") else {
        return NAPI_GENERIC_FAILURE;
    };
    let proto: v8::Local<v8::Object> = match v8::Local::<v8::Object>::try_from(proto_v) {
        Ok(o) => o,
        Err(_) => {
            let o = v8::Object::new(scope);
            let _ = func.set(scope, {
                let k = v8::String::new(scope, "prototype").expect("static key");
                k.into()
            }, o.into());
            o
        }
    };
    let list = unsafe { std::slice::from_raw_parts(properties, property_count) };
    for d in list {
        let target = if d.attributes & ATTR_STATIC != 0 {
            // A static member hangs off the constructor itself.
            match v8::Local::<v8::Object>::try_from(v8::Local::<v8::Value>::from(func)) {
                Ok(o) => o,
                Err(_) => return NAPI_GENERIC_FAILURE,
            }
        } else {
            proto
        };
        if !apply_descriptor(scope, env, target, d) {
            return NAPI_GENERIC_FAILURE;
        }
    }
    unsafe { *result = as_raw(func.into()) };
    NAPI_OK
}

// ---- names ---------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_get_property_names(
    _env: napi_env,
    object: napi_value,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if object.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(obj) = (unsafe { as_obj(object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    let args = v8::GetPropertyNamesArgs {
        mode: v8::KeyCollectionMode::IncludePrototypes,
        property_filter: v8::PropertyFilter::ONLY_ENUMERABLE | v8::PropertyFilter::SKIP_SYMBOLS,
        index_filter: v8::IndexFilter::IncludeIndices,
        key_conversion: v8::KeyConversionMode::ConvertToString,
    };
    match obj.get_property_names(scope, args) {
        Some(a) => {
            unsafe { *result = as_raw(a.into()) };
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_all_property_names(
    _env: napi_env,
    object: napi_value,
    key_mode: i32,
    key_filter: i32,
    key_conversion: i32,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if object.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(obj) = (unsafe { as_obj(object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    // napi_key_filter bits: writable 1, enumerable 2, configurable 4,
    // skip_strings 8, skip_symbols 16 — the same bits V8's own filter uses.
    let mut filter = v8::PropertyFilter::ALL_PROPERTIES;
    if key_filter & 1 != 0 {
        filter = filter | v8::PropertyFilter::ONLY_WRITABLE;
    }
    if key_filter & 2 != 0 {
        filter = filter | v8::PropertyFilter::ONLY_ENUMERABLE;
    }
    if key_filter & 4 != 0 {
        filter = filter | v8::PropertyFilter::ONLY_CONFIGURABLE;
    }
    if key_filter & 8 != 0 {
        filter = filter | v8::PropertyFilter::SKIP_STRINGS;
    }
    if key_filter & 16 != 0 {
        filter = filter | v8::PropertyFilter::SKIP_SYMBOLS;
    }
    let args = v8::GetPropertyNamesArgs {
        mode: if key_mode == 1 {
            v8::KeyCollectionMode::OwnOnly
        } else {
            v8::KeyCollectionMode::IncludePrototypes
        },
        property_filter: filter,
        index_filter: v8::IndexFilter::IncludeIndices,
        key_conversion: if key_conversion == 1 {
            v8::KeyConversionMode::ConvertToString
        } else {
            v8::KeyConversionMode::KeepNumbers
        },
    };
    match obj.get_property_names(scope, args) {
        Some(a) => {
            unsafe { *result = as_raw(a.into()) };
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

// ---- integrity -----------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_object_freeze(
    _env: napi_env,
    object: napi_value,
) -> napi_status {
    let scope = sc!();
    let Some(obj) = (unsafe { as_obj(object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    match obj.set_integrity_level(scope, v8::IntegrityLevel::Frozen) {
        Some(_) => NAPI_OK,
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_object_seal(
    _env: napi_env,
    object: napi_value,
) -> napi_status {
    let scope = sc!();
    let Some(obj) = (unsafe { as_obj(object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    match obj.set_integrity_level(scope, v8::IntegrityLevel::Sealed) {
        Some(_) => NAPI_OK,
        None => NAPI_GENERIC_FAILURE,
    }
}

// ---- calls ---------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_instanceof(
    _env: napi_env,
    object: napi_value,
    constructor: napi_value,
    result: *mut bool,
) -> napi_status {
    let scope = sc!();
    if object.is_null() || constructor.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let v = unsafe { as_value(object) };
    let Ok(c) = v8::Local::<v8::Function>::try_from(unsafe { as_value(constructor) }) else {
        return NAPI_FUNCTION_EXPECTED;
    };
    let Ok(cobj) = v8::Local::<v8::Object>::try_from(v8::Local::<v8::Value>::from(c)) else {
        return NAPI_FUNCTION_EXPECTED;
    };
    match v.instance_of(scope, cobj) {
        Some(b) => {
            unsafe { *result = b };
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_call_function(
    _env: napi_env,
    recv: napi_value,
    func: napi_value,
    argc: usize,
    argv: *const napi_value,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if func.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Ok(f) = v8::Local::<v8::Function>::try_from(unsafe { as_value(func) }) else {
        return NAPI_FUNCTION_EXPECTED;
    };
    let recv = if recv.is_null() {
        v8::undefined(scope).into()
    } else {
        unsafe { as_value(recv) }
    };
    let args: Vec<v8::Local<v8::Value>> = if argc == 0 || argv.is_null() {
        Vec::new()
    } else {
        let raw = unsafe { std::slice::from_raw_parts(argv, argc) };
        raw.iter().map(|v| unsafe { as_value(*v) }).collect()
    };
    let mut out = None;
    let mut failed = false;
    let prev_scope = SCOPE.with(|c| c.get());
    {
        v8::tc_scope!(let tc, scope);
        install_scope(tc);
        match f.call(tc, recv, &args) {
            Some(v) => out = Some(v),
            None => failed = true,
        }
        if failed {
            if let Some(e) = tc.exception() {
                values::remember_exception(e);
            }
        }
    }
    SCOPE.with(|c| c.set(prev_scope));
    if failed {
        return NAPI_PENDING_EXCEPTION;
    }
    if !result.is_null() {
        let undef: v8::Local<v8::Value> = v8::undefined(scope).into();
        unsafe {
            *result = out
                .map(|v| as_raw(v))
                .unwrap_or_else(|| as_raw(undef))
        };
    }
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_new_instance(
    _env: napi_env,
    constructor: napi_value,
    argc: usize,
    argv: *const napi_value,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if constructor.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Ok(f) = v8::Local::<v8::Function>::try_from(unsafe { as_value(constructor) }) else {
        return NAPI_FUNCTION_EXPECTED;
    };
    let args: Vec<v8::Local<v8::Value>> = if argc == 0 || argv.is_null() {
        Vec::new()
    } else {
        let raw = unsafe { std::slice::from_raw_parts(argv, argc) };
        raw.iter().map(|v| unsafe { as_value(*v) }).collect()
    };
    let mut out = None;
    let mut failed = false;
    let prev_scope = SCOPE.with(|c| c.get());
    {
        v8::tc_scope!(let tc, scope);
        install_scope(tc);
        match f.new_instance(tc, &args) {
            Some(v) => out = Some(v),
            None => failed = true,
        }
        if failed {
            if let Some(e) = tc.exception() {
                values::remember_exception(e);
            }
        }
    }
    SCOPE.with(|c| c.set(prev_scope));
    if failed {
        return NAPI_PENDING_EXCEPTION;
    }
    if let Some(o) = out {
        unsafe { *result = as_raw(o.into()) };
    }
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_new_target(
    _env: napi_env,
    info: napi_callback_info,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if info.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let info = unsafe { &*(info as *const CallbackInfo) };
    unsafe {
        *result = if info.new_target.is_null() {
            as_raw(v8::null(scope).into())
        } else {
            info.new_target
        }
    };
    NAPI_OK
}

// ---- wraps and type tags -------------------------------------------------

fn identity(obj: v8::Local<v8::Object>) -> i32 {
    obj.get_identity_hash().get()
}

#[no_mangle]
pub unsafe extern "C" fn napi_wrap(
    _env: napi_env,
    js_object: napi_value,
    native_object: *mut c_void,
    finalize_cb: Option<napi_finalize>,
    finalize_hint: *mut c_void,
    result: *mut napi_ref,
) -> napi_status {
    let scope = sc!();
    let Some(obj) = (unsafe { as_obj(js_object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    let Some(env) = (unsafe { env() }) else {
        return NAPI_GENERIC_FAILURE;
    };
    let key = identity(obj);
    // Wrapping twice is an addon bug, and Node answers it with a refusal
    // rather than replacing the pointer the first wrap gave it.
    if env.wraps.borrow().contains_key(&key) {
        return NAPI_INVALID_ARG;
    }
    env.wraps.borrow_mut().insert(
        key,
        WrapEntry {
            obj: v8::Global::new(scope, obj),
            ptr: native_object,
            fin: finalize_cb,
            hint: finalize_hint,
        },
    );
    if !result.is_null() {
        let r = Box::into_raw(ref_new(scope, obj.into(), 1));
        unsafe { *result = r as napi_ref };
    }
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_unwrap(
    _env: napi_env,
    js_object: napi_value,
    result: *mut *mut c_void,
) -> napi_status {
    let _scope = sc!();
    if js_object.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(obj) = (unsafe { as_obj(js_object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    let Some(env) = (unsafe { env() }) else {
        return NAPI_GENERIC_FAILURE;
    };
    match env.wraps.borrow().get(&identity(obj)) {
        Some(w) => {
            unsafe { *result = w.ptr };
            NAPI_OK
        }
        None => NAPI_INVALID_ARG,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_remove_wrap(
    _env: napi_env,
    js_object: napi_value,
    result: *mut *mut c_void,
) -> napi_status {
    let _scope = sc!();
    let Some(obj) = (unsafe { as_obj(js_object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    let Some(env) = (unsafe { env() }) else {
        return NAPI_GENERIC_FAILURE;
    };
    // The addon has taken the pointer back, so its finalizer is not ours to
    // run: the entry goes and the addon frees whatever it owns.
    match env.wraps.borrow_mut().remove(&identity(obj)) {
        Some(w) => {
            if !result.is_null() {
                unsafe { *result = w.ptr };
            }
            NAPI_OK
        }
        None => NAPI_INVALID_ARG,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_add_finalizer(
    _env: napi_env,
    js_object: napi_value,
    finalize_data: *mut c_void,
    finalize_cb: Option<napi_finalize>,
    finalize_hint: *mut c_void,
    result: *mut napi_ref,
) -> napi_status {
    // A finalizer without a wrap is the same bookkeeping: the entry is keyed by
    // the object so `job_end` runs it exactly once, and the pointer is the
    // addon's own data rather than a wrapped native object.
    unsafe { napi_wrap(_env, js_object, finalize_data, finalize_cb, finalize_hint, result) }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TypeTag {
    pub lower: u64,
    pub upper: u64,
}

#[no_mangle]
pub unsafe extern "C" fn napi_type_tag_object(
    _env: napi_env,
    object: napi_value,
    type_tag: *const TypeTag,
) -> napi_status {
    let _scope = sc!();
    if type_tag.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(obj) = (unsafe { as_obj(object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    let Some(env) = (unsafe { env() }) else {
        return NAPI_GENERIC_FAILURE;
    };
    let t = unsafe { *type_tag };
    env.tags.borrow_mut().insert(identity(obj), (t.lower, t.upper));
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_check_object_type_tag(
    _env: napi_env,
    object: napi_value,
    type_tag: *const TypeTag,
    result: *mut bool,
) -> napi_status {
    let _scope = sc!();
    if type_tag.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(obj) = (unsafe { as_obj(object) }) else {
        return NAPI_OBJECT_EXPECTED;
    };
    let Some(env) = (unsafe { env() }) else {
        return NAPI_GENERIC_FAILURE;
    };
    let want = unsafe { *type_tag };
    let tags = env.tags.borrow();
    unsafe {
        *result = tags
            .get(&identity(obj))
            .is_some_and(|&(l, u)| l == want.lower && u == want.upper)
    };
    NAPI_OK
}

// ---- references ----------------------------------------------------------

pub struct RefEntry {
    pub value: v8::Global<v8::Value>,
    pub count: Cell<u32>,
}

pub fn ref_new<'s>(
    scope: &v8::PinScope<'s, '_>,
    value: v8::Local<'s, v8::Value>,
    count: u32,
) -> Box<RefEntry> {
    Box::new(RefEntry {
        value: v8::Global::new(scope, value),
        count: Cell::new(count),
    })
}

#[no_mangle]
pub unsafe extern "C" fn napi_create_reference(
    _env: napi_env,
    value: napi_value,
    initial_refcount: u32,
    result: *mut napi_ref,
) -> napi_status {
    let scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let r = ref_new(scope, unsafe { as_value(value) }, initial_refcount);
    unsafe { *result = Box::into_raw(r) as napi_ref };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_delete_reference(_env: napi_env, r: napi_ref) -> napi_status {
    if r.is_null() {
        return NAPI_INVALID_ARG;
    }
    drop(unsafe { Box::from_raw(r as *mut RefEntry) });
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_reference_ref(
    _env: napi_env,
    r: napi_ref,
    result: *mut u32,
) -> napi_status {
    if r.is_null() {
        return NAPI_INVALID_ARG;
    }
    let e = unsafe { &*(r as *const RefEntry) };
    let n = e.count.get() + 1;
    e.count.set(n);
    if !result.is_null() {
        unsafe { *result = n };
    }
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_reference_unref(
    _env: napi_env,
    r: napi_ref,
    result: *mut u32,
) -> napi_status {
    if r.is_null() {
        return NAPI_INVALID_ARG;
    }
    let e = unsafe { &*(r as *const RefEntry) };
    if e.count.get() == 0 {
        return NAPI_GENERIC_FAILURE;
    }
    let n = e.count.get() - 1;
    e.count.set(n);
    if !result.is_null() {
        unsafe { *result = n };
    }
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_reference_value(
    _env: napi_env,
    r: napi_ref,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if r.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let e = unsafe { &*(r as *const RefEntry) };
    let v = v8::Local::new(scope, &e.value);
    unsafe { *result = as_raw(v) };
    NAPI_OK
}

// ---- promises ------------------------------------------------------------

pub struct Deferred {
    pub resolver: v8::Global<v8::PromiseResolver>,
}

thread_local! {
    /// The deferreds this job handed out and has not freed yet. Settling one
    /// twice is an addon bug; Node answers the second call with an error, and a
    /// second `Box::from_raw` here would be a double free.
    static LIVE_DEFERREDS: RefCell<std::collections::HashSet<usize>> =
        RefCell::new(std::collections::HashSet::new());
}

fn take_deferred(p: napi_deferred) -> Option<Box<Deferred>> {
    let key = p as usize;
    let live = LIVE_DEFERREDS.with(|s| s.borrow_mut().remove(&key));
    if !live {
        return None;
    }
    Some(unsafe { Box::from_raw(p as *mut Deferred) })
}

#[no_mangle]
pub unsafe extern "C" fn napi_create_promise(
    _env: napi_env,
    deferred: *mut napi_deferred,
    promise: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if deferred.is_null() || promise.is_null() {
        return NAPI_INVALID_ARG;
    }
    // The resolver and the promise come out together: V8's resolver owns the
    // promise it settles, so one box holds both.
    let resolver = match v8::PromiseResolver::new(scope) {
        Some(r) => r,
        None => return NAPI_GENERIC_FAILURE,
    };
    let p = resolver.get_promise(scope);
    let boxed = Box::new(Deferred {
        resolver: v8::Global::new(scope, resolver),
    });
    let raw = Box::into_raw(boxed);
    LIVE_DEFERREDS.with(|s| s.borrow_mut().insert(raw as usize));
    unsafe {
        *deferred = raw as napi_deferred;
        *promise = as_raw(p.into());
    }
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_resolve_deferred(
    _env: napi_env,
    deferred: napi_deferred,
    resolution: napi_value,
) -> napi_status {
    let scope = sc!();
    if deferred.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(d) = take_deferred(deferred) else {
        return NAPI_INVALID_ARG;
    };
    let r = v8::Local::new(scope, &d.resolver);
    let v = if resolution.is_null() {
        v8::undefined(scope).into()
    } else {
        unsafe { as_value(resolution) }
    };
    r.resolve(scope, v);
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_reject_deferred(
    _env: napi_env,
    deferred: napi_deferred,
    rejection: napi_value,
) -> napi_status {
    let scope = sc!();
    if deferred.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(d) = take_deferred(deferred) else {
        return NAPI_INVALID_ARG;
    };
    let r = v8::Local::new(scope, &d.resolver);
    let v = if rejection.is_null() {
        v8::undefined(scope).into()
    } else {
        unsafe { as_value(rejection) }
    };
    r.reject(scope, v);
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_is_promise(
    _env: napi_env,
    value: napi_value,
    result: *mut bool,
) -> napi_status {
    let _scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = as_value(value).is_promise() };
    NAPI_OK
}
