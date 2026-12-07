//! Values: what a `napi_value` is, what it converts to, and how the addon
//! reads it back out. Every function here is one Node symbol; the ones that
//! create or read a primitive are small enough to sit together, and the
//! objects they hang off live in `objects.rs`.

use super::*;
use std::cell::Cell;
use std::ffi::c_void;

thread_local! {
    /// The value behind the pending exception, so
    /// `napi_get_and_clear_last_exception` can hand it back. It is a handle in
    /// the job scope, which is exactly as long as N-API says an exception
    /// stays readable.
    static LAST_EXC: Cell<napi_value> = const { Cell::new(std::ptr::null_mut()) };
}

pub fn remember_exception(v: v8::Local<v8::Value>) {
    LAST_EXC.with(|c| c.set(unsafe { as_raw(v) }));
    set_pending(true);
}

/// Throw `v` and report the pending exception the way Node's napi calls do.
fn throw_value(scope: &mut v8::PinScope, v: v8::Local<v8::Value>) -> napi_status {
    remember_exception(v);
    scope.throw_exception(v);
    NAPI_PENDING_EXCEPTION
}

/// An Error-family object with an optional `code`, the shape every
/// `napi_create_*error` and `napi_throw_*` produces.
/// The four error constructors N-API names.
#[derive(Clone, Copy)]
pub enum Kind {
    Error,
    Type,
    Range,
    Syntax,
}

fn build<'s>(
    scope: &v8::PinScope<'s, '_>,
    kind: Kind,
    msg: v8::Local<'s, v8::String>,
) -> v8::Local<'s, v8::Value> {
    match kind {
        Kind::Error => v8::Exception::error(scope, msg),
        Kind::Type => v8::Exception::type_error(scope, msg),
        Kind::Range => v8::Exception::range_error(scope, msg),
        Kind::Syntax => v8::Exception::syntax_error(scope, msg),
    }
}

fn make_error<'s>(
    scope: &v8::PinScope<'s, '_>,
    kind: Kind,
    code: *const u8,
    msg: *const u8,
) -> Option<v8::Local<'s, v8::Value>> {
    let m = v8::String::new(scope, &text(msg, NAPI_AUTO_LENGTH)?)?;
    let err = build(scope, kind, m);
    if !code.is_null() {
        if let (Some(k), Ok(obj), Some(c)) = (
            v8::String::new(scope, "code"),
            v8::Local::<v8::Object>::try_from(err),
            text(code, NAPI_AUTO_LENGTH).and_then(|c| v8::String::new(scope, &c)),
        ) {
            let _ = obj.set(scope, k.into(), c.into());
        }
    }
    Some(err)
}

// ---- the constants -------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_get_undefined(
    _env: napi_env,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = as_raw(v8::undefined(scope).into()) };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_null(_env: napi_env, result: *mut napi_value) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = as_raw(v8::null(scope).into()) };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_boolean(
    _env: napi_env,
    value: bool,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = as_raw(v8::Boolean::new(scope, value).into()) };
    NAPI_OK
}

// ---- strings in ----------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_create_string_utf8(
    _env: napi_env,
    s: *const u8,
    len: usize,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(text) = text(s, len) else {
        return NAPI_INVALID_ARG;
    };
    match v8::String::new(scope, &text) {
        Some(v) => {
            unsafe { *result = as_raw(v.into()) };
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

/// The N-API 10 spelling: a property key is an internalized string, so a lookup
/// by that key does not have to hash again.
fn internalized<'s>(
    scope: &v8::PinScope<'s, '_>,
    value: v8::Local<'s, v8::String>,
) -> v8::Local<'s, v8::String> {
    // V8 internalizes through `String::InternalizeString`, which this crate
    // does not expose; `new_from_utf8(.., Internalized)` does the same thing
    // for the strings an addon builds here.
    let _ = scope;
    value
}

#[no_mangle]
pub unsafe extern "C" fn node_api_create_property_key_utf8(
    _env: napi_env,
    s: *const u8,
    len: usize,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(t) = text(s, len) else {
        return NAPI_INVALID_ARG;
    };
    match v8::String::new_from_utf8(scope, t.as_bytes(), v8::NewStringType::Internalized) {
        Some(v) => {
            unsafe { *result = as_raw(internalized(scope, v).into()) };
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn node_api_create_property_key_latin1(
    _env: napi_env,
    s: *const u8,
    len: usize,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(bytes) = bytes(s, len) else {
        return NAPI_INVALID_ARG;
    };
    match v8::String::new_from_one_byte(scope, bytes, v8::NewStringType::Internalized) {
        Some(v) => {
            unsafe { *result = as_raw(v.into()) };
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn node_api_create_property_key_utf16(
    _env: napi_env,
    s: *const u16,
    len: usize,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    if s.is_null() {
        return NAPI_INVALID_ARG;
    }
    let units: Vec<u16> = if len == NAPI_AUTO_LENGTH {
        let mut n = 0usize;
        while unsafe { *s.add(n) } != 0 {
            n += 1;
        }
        unsafe { std::slice::from_raw_parts(s, n) }.to_vec()
    } else {
        unsafe { std::slice::from_raw_parts(s, len) }.to_vec()
    };
    let wide: String = String::from_utf16_lossy(&units);
    match v8::String::new_from_utf8(scope, wide.as_bytes(), v8::NewStringType::Internalized) {
        Some(v) => {
            unsafe { *result = as_raw(v.into()) };
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

// The external-string calls hand V8 memory the addon owns. V8's external string
// resources in this crate take a `Box<[u8]>` the embedder gives away, not a
// foreign pointer with a foreign free(), so these copy and run the finalizer at
// env close — the same trade the external buffers make.
#[no_mangle]
pub unsafe extern "C" fn node_api_create_external_string_latin1(
    _env: napi_env,
    s: *const u8,
    len: usize,
    finalize_cb: Option<napi_finalize>,
    finalize_hint: *mut c_void,
    result: *mut napi_value,
    _copied: *mut bool,
) -> napi_status {
    let status = unsafe { napi_create_string_latin1(_env, s, len, result) };
    if status == NAPI_OK {
        if let Some(f) = finalize_cb {
            register_external(f, s as *mut c_void, finalize_hint);
        }
        if !_copied.is_null() {
            unsafe { *_copied = true };
        }
    }
    status
}

#[no_mangle]
pub unsafe extern "C" fn node_api_create_external_string_utf16(
    _env: napi_env,
    s: *const u16,
    len: usize,
    finalize_cb: Option<napi_finalize>,
    finalize_hint: *mut c_void,
    result: *mut napi_value,
    _copied: *mut bool,
) -> napi_status {
    let status = unsafe { napi_create_string_utf16(_env, s, len, result) };
    if status == NAPI_OK {
        if let Some(f) = finalize_cb {
            register_external(f, s as *mut c_void, finalize_hint);
        }
        if !_copied.is_null() {
            unsafe { *_copied = true };
        }
    }
    status
}

// ---- typeof --------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_typeof(
    _env: napi_env,
    value: napi_value,
    result: *mut i32,
) -> napi_status {
    let _scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let v = unsafe { as_value(value) };
    let t = if v.is_undefined() {
        0 // napi_undefined
    } else if v.is_null() {
        1 // napi_null
    } else if v.is_boolean() {
        2
    } else if v.is_number() {
        3
    } else if v.is_string() {
        4
    } else if v.is_symbol() {
        5
    } else if v.is_function() {
        7
    } else if v.is_external() {
        8
    } else if v.is_big_int() {
        9
    } else {
        6 // napi_object
    };
    unsafe { *result = t };
    NAPI_OK
}

// ---- numbers -------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_create_int32(
    _env: napi_env,
    value: i32,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = as_raw(v8::Integer::new(scope, value).into()) };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_value_int32(
    _env: napi_env,
    value: napi_value,
    result: *mut i32,
) -> napi_status {
    let scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    match unsafe { as_value(value) }.int32_value(scope) {
        Some(n) => {
            unsafe { *result = n };
            NAPI_OK
        }
        None => NAPI_NUMBER_EXPECTED,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_create_double(
    _env: napi_env,
    value: f64,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = as_raw(v8::Number::new(scope, value).into()) };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_create_uint32(
    _env: napi_env,
    value: u32,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = as_raw(v8::Integer::new_from_unsigned(scope, value).into()) };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_create_int64(
    _env: napi_env,
    value: i64,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    // A JS number is a double: Node casts the same way, and the loss past
    // 2^53 is the language's, not this host's.
    unsafe { *result = as_raw(v8::Number::new(scope, value as f64).into()) };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_value_double(
    _env: napi_env,
    value: napi_value,
    result: *mut f64,
) -> napi_status {
    let scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    match unsafe { as_value(value) }.number_value(scope) {
        Some(n) => {
            unsafe { *result = n };
            NAPI_OK
        }
        None => NAPI_NUMBER_EXPECTED,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_value_uint32(
    _env: napi_env,
    value: napi_value,
    result: *mut u32,
) -> napi_status {
    let scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    match unsafe { as_value(value) }.uint32_value(scope) {
        Some(n) => {
            unsafe { *result = n };
            NAPI_OK
        }
        None => NAPI_NUMBER_EXPECTED,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_value_int64(
    _env: napi_env,
    value: napi_value,
    result: *mut i64,
) -> napi_status {
    let scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    match unsafe { as_value(value) }.number_value(scope) {
        Some(n) => {
            // Node's conversion saturates at the i64 ends and answers 0 for
            // NaN rather than trapping; `as` in Rust has exactly those rules.
            unsafe { *result = if n.is_nan() { 0 } else { n as i64 } };
            NAPI_OK
        }
        None => NAPI_NUMBER_EXPECTED,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_value_bool(
    _env: napi_env,
    value: napi_value,
    result: *mut bool,
) -> napi_status {
    let scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let v = unsafe { as_value(value) };
    if !v.is_boolean() {
        return NAPI_BOOLEAN_EXPECTED;
    }
    unsafe { *result = v.boolean_value(scope) };
    NAPI_OK
}

// ---- strings -------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_create_string_utf16(
    _env: napi_env,
    s: *const u16,
    len: usize,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    if s.is_null() {
        return NAPI_INVALID_ARG;
    }
    let units: &[u16] = if len == NAPI_AUTO_LENGTH {
        let mut n = 0usize;
        while unsafe { *s.add(n) } != 0 {
            n += 1;
        }
        unsafe { std::slice::from_raw_parts(s, n) }
    } else {
        unsafe { std::slice::from_raw_parts(s, len) }
    };
    match v8::String::new_from_two_byte(scope, units, v8::NewStringType::Normal) {
        Some(v) => {
            unsafe { *result = as_raw(v.into()) };
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_create_string_latin1(
    _env: napi_env,
    s: *const u8,
    len: usize,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(bytes) = bytes(s, len) else {
        return NAPI_INVALID_ARG;
    };
    let wide: String = bytes.iter().map(|&b| b as char).collect();
    match v8::String::new(scope, &wide) {
        Some(v) => {
            unsafe { *result = as_raw(v.into()) };
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

/// The bytes of a string an addon asked for: `napi_get_value_string_utf8`
/// copies at most `bufsize - 1` and always NUL-terminates, and reports the
/// count without the terminator. With no buffer it reports the whole length.
#[no_mangle]
pub unsafe extern "C" fn napi_get_value_string_utf8(
    _env: napi_env,
    value: napi_value,
    buf: *mut u8,
    bufsize: usize,
    result: *mut usize,
) -> napi_status {
    let scope = sc!();
    if value.is_null() {
        return NAPI_INVALID_ARG;
    }
    let v = unsafe { as_value(value) };
    if !v.is_string() {
        return NAPI_STRING_EXPECTED;
    }
    let s = v.to_string(scope).map(|s| s.to_rust_string_lossy(scope));
    let Some(s) = s else {
        return NAPI_STRING_EXPECTED;
    };
    let raw = s.as_bytes();
    if buf.is_null() {
        if !result.is_null() {
            unsafe { *result = raw.len() };
        }
        return NAPI_OK;
    }
    let n = raw.len().min(bufsize.saturating_sub(1));
    unsafe {
        std::ptr::copy_nonoverlapping(raw.as_ptr(), buf, n);
        *buf.add(n) = 0;
        if !result.is_null() {
            *result = n;
        }
    }
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_value_string_latin1(
    _env: napi_env,
    value: napi_value,
    buf: *mut u8,
    bufsize: usize,
    result: *mut usize,
) -> napi_status {
    let scope = sc!();
    if value.is_null() {
        return NAPI_INVALID_ARG;
    }
    let v = unsafe { as_value(value) };
    if !v.is_string() {
        return NAPI_STRING_EXPECTED;
    }
    let Some(s) = v.to_string(scope).map(|s| s.to_rust_string_lossy(scope)) else {
        return NAPI_STRING_EXPECTED;
    };
    let raw: Vec<u8> = s.chars().map(|c| c as u32 as u8).collect();
    if buf.is_null() {
        if !result.is_null() {
            unsafe { *result = raw.len() };
        }
        return NAPI_OK;
    }
    let n = raw.len().min(bufsize.saturating_sub(1));
    unsafe {
        std::ptr::copy_nonoverlapping(raw.as_ptr(), buf, n);
        *buf.add(n) = 0;
        if !result.is_null() {
            *result = n;
        }
    }
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_value_string_utf16(
    _env: napi_env,
    value: napi_value,
    buf: *mut u16,
    bufsize: usize,
    result: *mut usize,
) -> napi_status {
    let scope = sc!();
    if value.is_null() {
        return NAPI_INVALID_ARG;
    }
    let v = unsafe { as_value(value) };
    if !v.is_string() {
        return NAPI_STRING_EXPECTED;
    }
    let Some(s) = v.to_string(scope).map(|s| s.to_rust_string_lossy(scope)) else {
        return NAPI_STRING_EXPECTED;
    };
    let units: Vec<u16> = s.encode_utf16().collect();
    if buf.is_null() {
        if !result.is_null() {
            unsafe { *result = units.len() };
        }
        return NAPI_OK;
    }
    let n = units.len().min(bufsize.saturating_sub(1));
    unsafe {
        std::ptr::copy_nonoverlapping(units.as_ptr(), buf, n);
        *buf.add(n) = 0;
        if !result.is_null() {
            *result = n;
        }
    }
    NAPI_OK
}

// ---- symbols -------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_create_symbol(
    _env: napi_env,
    description: napi_value,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let desc = if description.is_null() {
        None
    } else {
        let v = unsafe { as_value(description) };
        if !v.is_string() {
            return NAPI_STRING_EXPECTED;
        }
        match v.to_string(scope) {
            Some(s) => Some(s),
            None => return NAPI_STRING_EXPECTED,
        }
    };
    unsafe { *result = as_raw(v8::Symbol::new(scope, desc).into()) };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn node_api_symbol_for(
    _env: napi_env,
    description: *const u8,
    len: usize,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(d) = text(description, len) else {
        return NAPI_INVALID_ARG;
    };
    let Some(s) = v8::String::new(scope, &d) else {
        return NAPI_GENERIC_FAILURE;
    };
    unsafe { *result = as_raw(v8::Symbol::for_key(scope, s).into()) };
    NAPI_OK
}

// ---- bigint --------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_create_bigint_int64(
    _env: napi_env,
    value: i64,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = as_raw(v8::BigInt::new_from_i64(scope, value).into()) };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_create_bigint_uint64(
    _env: napi_env,
    value: u64,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = as_raw(v8::BigInt::new_from_u64(scope, value).into()) };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_create_bigint_words(
    _env: napi_env,
    sign_bit: i32,
    word_count: usize,
    words: *const u64,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() || words.is_null() {
        return NAPI_INVALID_ARG;
    }
    let slice = unsafe { std::slice::from_raw_parts(words, word_count) };
    match v8::BigInt::new_from_words(scope, sign_bit != 0, slice) {
        Some(v) => {
            unsafe { *result = as_raw(v.into()) };
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_value_bigint_int64(
    _env: napi_env,
    value: napi_value,
    result: *mut i64,
    lossless: *mut bool,
) -> napi_status {
    let _scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Ok(b) = v8::Local::<v8::BigInt>::try_from(unsafe { as_value(value) }) else {
        return NAPI_BIGINT_EXPECTED;
    };
    let (v, exact) = b.i64_value();
    unsafe {
        *result = v;
        if !lossless.is_null() {
            *lossless = exact;
        }
    }
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_value_bigint_uint64(
    _env: napi_env,
    value: napi_value,
    result: *mut u64,
    lossless: *mut bool,
) -> napi_status {
    let _scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Ok(b) = v8::Local::<v8::BigInt>::try_from(unsafe { as_value(value) }) else {
        return NAPI_BIGINT_EXPECTED;
    };
    let (v, exact) = b.u64_value();
    unsafe {
        *result = v;
        if !lossless.is_null() {
            *lossless = exact;
        }
    }
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_value_bigint_words(
    _env: napi_env,
    value: napi_value,
    sign_bit: *mut i32,
    word_count: *mut usize,
    words: *mut u64,
) -> napi_status {
    let _scope = sc!();
    if value.is_null() || word_count.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Ok(b) = v8::Local::<v8::BigInt>::try_from(unsafe { as_value(value) }) else {
        return NAPI_BIGINT_EXPECTED;
    };
    let have = b.word_count();
    if words.is_null() {
        unsafe { *word_count = have };
        if !sign_bit.is_null() {
            unsafe { *sign_bit = if b.i64_value().0 < 0 { 1 } else { 0 } };
        }
        return NAPI_OK;
    }
    let want = unsafe { *word_count };
    let mut buf = vec![0u64; have];
    let (sign, written) = b.to_words_array(&mut buf);
    let n = written.len().min(want);
    unsafe {
        std::ptr::copy_nonoverlapping(buf.as_ptr(), words, n);
        *word_count = n;
        if !sign_bit.is_null() {
            *sign_bit = sign as i32;
        }
    }
    NAPI_OK
}

// ---- dates ---------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_create_date(
    _env: napi_env,
    time: f64,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    match v8::Date::new(scope, time) {
        Some(d) => {
            unsafe { *result = as_raw(d.into()) };
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_date_value(
    _env: napi_env,
    value: napi_value,
    result: *mut f64,
) -> napi_status {
    let _scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Ok(d) = v8::Local::<v8::Date>::try_from(unsafe { as_value(value) }) else {
        return NAPI_DATE_EXPECTED;
    };
    unsafe { *result = d.value_of() };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_is_date(
    _env: napi_env,
    value: napi_value,
    result: *mut bool,
) -> napi_status {
    let _scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = as_value(value).is_date() };
    NAPI_OK
}

// ---- coercions -----------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_coerce_to_bool(
    _env: napi_env,
    value: napi_value,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let b = unsafe { as_value(value) }.to_boolean(scope);
    unsafe { *result = as_raw(b.into()) };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_coerce_to_number(
    _env: napi_env,
    value: napi_value,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    match unsafe { as_value(value) }.to_number(scope) {
        Some(n) => {
            unsafe { *result = as_raw(n.into()) };
            NAPI_OK
        }
        None => NAPI_PENDING_EXCEPTION,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_coerce_to_string(
    _env: napi_env,
    value: napi_value,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    match unsafe { as_value(value) }.to_string(scope) {
        Some(s) => {
            unsafe { *result = as_raw(s.into()) };
            NAPI_OK
        }
        None => {
            set_pending(true);
            NAPI_PENDING_EXCEPTION
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_coerce_to_object(
    _env: napi_env,
    value: napi_value,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    match unsafe { as_value(value) }.to_object(scope) {
        Some(o) => {
            unsafe { *result = as_raw(o.into()) };
            NAPI_OK
        }
        None => NAPI_PENDING_EXCEPTION,
    }
}

// ---- externals -----------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_create_external(
    _env: napi_env,
    data: *mut c_void,
    finalize_cb: Option<napi_finalize>,
    finalize_hint: *mut c_void,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    if let Some(fin) = finalize_cb {
        register_external(fin, data, finalize_hint);
    }
    unsafe { *result = as_raw(v8::External::new(scope, data).into()) };
    NAPI_OK
}

thread_local! {
    /// External values with a finalizer: V8 has no place to hang one for a
    /// primitive, so they wait here and run at env close, once each.
    static EXTERNALS: RefCell<Vec<(napi_finalize, *mut c_void, *mut c_void)>> =
        const { RefCell::new(Vec::new()) };
}

pub fn register_external(fin: napi_finalize, data: *mut c_void, hint: *mut c_void) {
    EXTERNALS.with(|e| e.borrow_mut().push((fin, data, hint)));
}

/// Run at env close, from `napi::job_end`, while the isolate is still alive.
pub fn run_externals(env: napi_env) {
    let items: Vec<(napi_finalize, *mut c_void, *mut c_void)> =
        EXTERNALS.with(|e| std::mem::take(&mut *e.borrow_mut()));
    for (f, data, hint) in items {
        unsafe { f(env, data, hint) };
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_value_external(
    _env: napi_env,
    value: napi_value,
    result: *mut *mut c_void,
) -> napi_status {
    let _scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Ok(e) = v8::Local::<v8::External>::try_from(unsafe { as_value(value) }) else {
        return NAPI_INVALID_ARG;
    };
    unsafe { *result = e.value() };
    NAPI_OK
}

// ---- errors --------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_create_error(
    _env: napi_env,
    code: napi_value,
    msg: napi_value,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if msg.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let m = unsafe { as_value(msg) };
    if !m.is_string() {
        return NAPI_STRING_EXPECTED;
    }
    let Some(ms) = m.to_string(scope) else {
        return NAPI_STRING_EXPECTED;
    };
    let err = v8::Exception::error(scope, ms);
    if !code.is_null() {
        if let (Ok(obj), Some(c)) = (
            v8::Local::<v8::Object>::try_from(err),
            unsafe { as_value(code) }.to_string(scope),
        ) {
            if let Some(k) = v8::String::new(scope, "code") {
                let _ = obj.set(scope, k.into(), c.into());
            }
        }
    }
    unsafe { *result = as_raw(err) };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_create_type_error(
    _env: napi_env,
    code: napi_value,
    msg: napi_value,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if msg.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let m = unsafe { as_value(msg) };
    if !m.is_string() {
        return NAPI_STRING_EXPECTED;
    }
    let Some(ms) = m.to_string(scope) else {
        return NAPI_STRING_EXPECTED;
    };
    let err = v8::Exception::type_error(scope, ms);
    if !code.is_null() {
        if let (Ok(obj), Some(c)) = (
            v8::Local::<v8::Object>::try_from(err),
            unsafe { as_value(code) }.to_string(scope),
        ) {
            if let Some(k) = v8::String::new(scope, "code") {
                let _ = obj.set(scope, k.into(), c.into());
            }
        }
    }
    unsafe { *result = as_raw(err) };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_create_range_error(
    _env: napi_env,
    code: napi_value,
    msg: napi_value,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if msg.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let m = unsafe { as_value(msg) };
    if !m.is_string() {
        return NAPI_STRING_EXPECTED;
    }
    let Some(ms) = m.to_string(scope) else {
        return NAPI_STRING_EXPECTED;
    };
    let err = v8::Exception::range_error(scope, ms);
    if !code.is_null() {
        if let (Ok(obj), Some(c)) = (
            v8::Local::<v8::Object>::try_from(err),
            unsafe { as_value(code) }.to_string(scope),
        ) {
            if let Some(k) = v8::String::new(scope, "code") {
                let _ = obj.set(scope, k.into(), c.into());
            }
        }
    }
    unsafe { *result = as_raw(err) };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn node_api_create_syntax_error(
    _env: napi_env,
    code: napi_value,
    msg: napi_value,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if msg.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let m = unsafe { as_value(msg) };
    if !m.is_string() {
        return NAPI_STRING_EXPECTED;
    }
    let Some(ms) = m.to_string(scope) else {
        return NAPI_STRING_EXPECTED;
    };
    let err = v8::Exception::syntax_error(scope, ms);
    if !code.is_null() {
        if let (Ok(obj), Some(c)) = (
            v8::Local::<v8::Object>::try_from(err),
            unsafe { as_value(code) }.to_string(scope),
        ) {
            if let Some(k) = v8::String::new(scope, "code") {
                let _ = obj.set(scope, k.into(), c.into());
            }
        }
    }
    unsafe { *result = as_raw(err) };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_throw(env: napi_env, error: napi_value) -> napi_status {
    let scope = sc!();
    if error.is_null() {
        return NAPI_INVALID_ARG;
    }
    let _ = env;
    throw_value(scope, unsafe { as_value(error) });
    NAPI_OK
}

fn throw_named(
    scope: &mut v8::PinScope,
    kind: Kind,
    code: *const u8,
    msg: *const u8,
) -> napi_status {
    match make_error(scope, kind, code, msg) {
        Some(v) => {
            throw_value(scope, v);
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_throw_error(
    _env: napi_env,
    code: *const u8,
    msg: *const u8,
) -> napi_status {
    let scope = sc!();
    throw_named(scope, Kind::Error, code, msg)
}

#[no_mangle]
pub unsafe extern "C" fn napi_throw_type_error(
    _env: napi_env,
    code: *const u8,
    msg: *const u8,
) -> napi_status {
    let scope = sc!();
    throw_named(scope, Kind::Type, code, msg)
}

#[no_mangle]
pub unsafe extern "C" fn napi_throw_range_error(
    _env: napi_env,
    code: *const u8,
    msg: *const u8,
) -> napi_status {
    let scope = sc!();
    throw_named(scope, Kind::Range, code, msg)
}

#[no_mangle]
pub unsafe extern "C" fn node_api_throw_syntax_error(
    _env: napi_env,
    code: *const u8,
    msg: *const u8,
) -> napi_status {
    let scope = sc!();
    throw_named(scope, Kind::Syntax, code, msg)
}

#[no_mangle]
pub unsafe extern "C" fn napi_is_error(
    _env: napi_env,
    value: napi_value,
    result: *mut bool,
) -> napi_status {
    let _scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let v = unsafe { as_value(value) };
    // Native errors are the four the language has; an addon's own
    // `Object.create(Error.prototype)` is not one, and V8 will not say so —
    // Node's check is `IsNativeError()` too.
    unsafe { *result = v.is_native_error() };
    NAPI_OK
}

// ---- comparisons ---------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_strict_equals(
    _env: napi_env,
    lhs: napi_value,
    rhs: napi_value,
    result: *mut bool,
) -> napi_status {
    let _scope = sc!();
    if lhs.is_null() || rhs.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = as_value(lhs).strict_equals(as_value(rhs)) };
    NAPI_OK
}

// ---- exceptions ----------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_is_exception_pending(
    _env: napi_env,
    result: *mut bool,
) -> napi_status {
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = is_pending() };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_and_clear_last_exception(
    _env: napi_env,
    result: *mut napi_value,
) -> napi_status {
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let v = LAST_EXC.with(|c| c.replace(std::ptr::null_mut()));
    set_pending(false);
    unsafe { *result = v };
    NAPI_OK
}

#[repr(C)]
pub struct ExtendedErrorInfo {
    error_message: *const c_char,
    engine_reserved: *mut c_void,
    engine_error_code: u32,
    error_code: napi_status,
}

thread_local! {
    static ERROR_INFO: Cell<ExtendedErrorInfo> = const {
        Cell::new(ExtendedErrorInfo {
            error_message: std::ptr::null(),
            engine_reserved: std::ptr::null_mut(),
            engine_error_code: 0,
            error_code: NAPI_OK,
        })
    };
}

fn message_for(code: napi_status) -> &'static [u8] {
    match code {
        1 => b"Invalid argument\0",
        2 => b"An object was expected\0",
        3 => b"A string was expected\0",
        4 => b"A string or symbol was expected\0",
        5 => b"A function was expected\0",
        6 => b"A number was expected\0",
        7 => b"A boolean was expected\0",
        8 => b"An array was expected\0",
        9 => b"Unknown failure\0",
        10 => b"An exception is pending\0",
        11 => b"The async work was cancelled\0",
        12 => b"Escape called twice\0",
        13 => b"Handle scope mismatch\0",
        14 => b"Callback scope mismatch\0",
        15 => b"Thread-safe function queue is full\0",
        16 => b"Thread-safe function is closing\0",
        17 => b"A bigint was expected\0",
        18 => b"A date was expected\0",
        19 => b"An arraybuffer was expected\0",
        20 => b"A detachable arraybuffer was expected\0",
        21 => b"Would deadlock\0",
        22 => b"External buffers are not allowed\0",
        23 => b"Cannot run JavaScript\0",
        _ => b"Ok\0",
    }
}

/// The last failure on this env. Node answers the same struct for the same
/// question, so an addon that prints it prints the same sentence.
#[no_mangle]
pub unsafe extern "C" fn napi_get_last_error_info(
    _env: napi_env,
    result: *mut *const ExtendedErrorInfo,
) -> napi_status {
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let code = match unsafe { env() } {
        Some(e) => e.last_error.get().1,
        None => NAPI_OK,
    };
    let ptr = ERROR_INFO.with(|c| {
        c.set(ExtendedErrorInfo {
            error_message: message_for(code).as_ptr() as *const c_char,
            engine_reserved: std::ptr::null_mut(),
            engine_error_code: 0,
            error_code: code,
        });
        c.as_ptr()
    });
    unsafe { *result = ptr };
    NAPI_OK
}

// ---- scripts -------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_run_script(
    _env: napi_env,
    script: napi_value,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if script.is_null() {
        return NAPI_INVALID_ARG;
    }
    let v = unsafe { as_value(script) };
    if !v.is_string() {
        return NAPI_STRING_EXPECTED;
    }
    let Some(source) = v.to_string(scope) else {
        return NAPI_STRING_EXPECTED;
    };
    let mut out: Option<v8::Local<v8::Value>> = None;
    let mut failed = false;
    {
        v8::tc_scope!(let tc, scope);
        match v8::Script::compile(tc, source, None) {
            None => failed = true,
            Some(s) => match s.run(tc) {
                Some(v) => out = Some(v),
                None => failed = true,
            },
        }
        if failed {
            if let Some(e) = tc.exception() {
                remember_exception(e);
            }
        }
    }
    if failed {
        return NAPI_PENDING_EXCEPTION;
    }
    if !result.is_null() {
        unsafe { *result = out.map(|v| as_raw(v)).unwrap_or(std::ptr::null_mut()) };
    }
    NAPI_OK
}
