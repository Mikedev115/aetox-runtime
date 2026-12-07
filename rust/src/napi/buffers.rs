//! Buffers and views: the bytes an addon hands JavaScript and reads back.
//!
//! On Windows every one of these has real storage — a `.node` addon writes into
//! the pointer `napi_create_buffer` gave it and JavaScript sees the same bytes,
//! which is the whole point of the API. The two calls that wrap memory the
//! addon owns (`napi_create_external_buffer`,
//! `napi_create_external_arraybuffer`) copy instead: V8's embedder API can take
//! over a `Box<[u8]>` but not an arbitrary foreign pointer with a foreign
//! free(), and a copy that is right beats an aliasing view whose lifetime we
//! cannot honour. The addon's finalizer still runs, at env close.

use super::*;
use std::ffi::c_void;

/// The `Buffer` constructor, when the runtime has one: a Buffer is a
/// Uint8Array whose prototype is `Buffer.prototype`, which is exactly how Node
/// builds one.
fn buffer_prototype<'s>(scope: &v8::PinScope<'s, '_>) -> Option<v8::Local<'s, v8::Object>> {
    let global = scope.get_current_context().global(scope);
    let ctor = crate::host::get_prop(scope, global, "Buffer")?;
    let ctor = v8::Local::<v8::Object>::try_from(ctor).ok()?;
    let proto = crate::host::get_prop(scope, ctor, "prototype")?;
    v8::Local::<v8::Object>::try_from(proto).ok()
}

fn uint8_with_len<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    len: usize,
) -> Option<(v8::Local<'s, v8::Uint8Array>, *mut c_void)> {
    let ab = v8::ArrayBuffer::new(scope, len);
    let data = ab
        .data()
        .map(|p| p.as_ptr())
        .unwrap_or(std::ptr::null_mut());
    let view = v8::Uint8Array::new(scope, ab, 0, len)?;
    if let Some(proto) = buffer_prototype(scope) {
        let obj: v8::Local<v8::Object> = view.into();
        let _ = obj.set_prototype(scope, proto.into());
    }
    Some((view, data))
}

fn bytes_of<'s>(
    _scope: &v8::PinScope<'s, '_>,
    value: napi_value,
) -> Option<v8::Local<'s, v8::ArrayBufferView>> {
    v8::Local::<v8::ArrayBufferView>::try_from(unsafe { as_value(value) }).ok()
}

// ---- buffers -------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_create_buffer(
    _env: napi_env,
    length: usize,
    data: *mut *mut c_void,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    match uint8_with_len(scope, length) {
        Some((view, ptr)) => {
            if !data.is_null() {
                unsafe { *data = ptr };
            }
            unsafe { *result = as_raw(view.into()) };
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_create_buffer_copy(
    _env: napi_env,
    length: usize,
    data: *const c_void,
    result_data: *mut *mut c_void,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() || (data.is_null() && length > 0) {
        return NAPI_INVALID_ARG;
    }
    match uint8_with_len(scope, length) {
        Some((view, ptr)) => {
            if length > 0 {
                unsafe { std::ptr::copy_nonoverlapping(data as *const u8, ptr as *mut u8, length) };
            }
            if !result_data.is_null() {
                unsafe { *result_data = ptr };
            }
            unsafe { *result = as_raw(view.into()) };
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_create_external_buffer(
    _env: napi_env,
    length: usize,
    data: *mut c_void,
    finalize_cb: Option<napi_finalize>,
    finalize_hint: *mut c_void,
    result: *mut napi_value,
) -> napi_status {
    // A copy, and the addon's memory stays its own: see the module note. The
    // finalizer is still honoured, at env close.
    let status = unsafe {
        napi_create_buffer_copy(_env, length, data as *const c_void, std::ptr::null_mut(), result)
    };
    if status == NAPI_OK {
        if let Some(f) = finalize_cb {
            values::register_external(f, data, finalize_hint);
        }
    }
    status
}

#[no_mangle]
pub unsafe extern "C" fn napi_is_buffer(
    _env: napi_env,
    value: napi_value,
    result: *mut bool,
) -> napi_status {
    let scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let v = unsafe { as_value(value) };
    // Node asks `instanceof Buffer`; when the runtime has a Buffer that is the
    // exact question, and when it has none any Uint8Array is the closest thing
    // to one this host has.
    let global = scope.get_current_context().global(scope);
    let is = match crate::host::get_prop(scope, global, "Buffer") {
        Some(ctor) => match v8::Local::<v8::Object>::try_from(ctor) {
            Ok(ctor) => match crate::host::get_prop(scope, ctor, "isBuffer") {
                Some(f) => match v8::Local::<v8::Function>::try_from(f) {
                    Ok(f) => {
                        let recv = v8::undefined(scope);
                        f.call(scope, recv.into(), &[v])
                            .map(|r| r.boolean_value(scope))
                            .unwrap_or(false)
                    }
                    Err(_) => v.is_uint8_array(),
                },
                None => v.is_uint8_array(),
            },
            Err(_) => v.is_uint8_array(),
        },
        None => v.is_uint8_array(),
    };
    unsafe { *result = is };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_buffer_info(
    _env: napi_env,
    value: napi_value,
    data: *mut *mut c_void,
    length: *mut usize,
) -> napi_status {
    let _scope = sc!();
    if value.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(view) = bytes_of(_scope, value) else {
        return NAPI_INVALID_ARG;
    };
    unsafe {
        if !data.is_null() {
            *data = view.data();
        }
        if !length.is_null() {
            *length = view.byte_length();
        }
    }
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn node_api_create_buffer_from_arraybuffer(
    _env: napi_env,
    arraybuffer: napi_value,
    byte_offset: usize,
    byte_length: usize,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if arraybuffer.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Ok(ab) = v8::Local::<v8::ArrayBuffer>::try_from(unsafe { as_value(arraybuffer) }) else {
        return NAPI_ARRAYBUFFER_EXPECTED;
    };
    if byte_offset + byte_length > ab.byte_length() {
        return NAPI_INVALID_ARG;
    }
    let Some(view) = v8::Uint8Array::new(scope, ab, byte_offset, byte_length) else {
        return NAPI_GENERIC_FAILURE;
    };
    if let Some(proto) = buffer_prototype(scope) {
        let obj: v8::Local<v8::Object> = view.into();
        let _ = obj.set_prototype(scope, proto.into());
    }
    unsafe { *result = as_raw(view.into()) };
    NAPI_OK
}

// ---- array buffers -------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_create_arraybuffer(
    _env: napi_env,
    byte_length: usize,
    data: *mut *mut c_void,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let ab = v8::ArrayBuffer::new(scope, byte_length);
    if !data.is_null() {
        unsafe {
            *data = ab
                .data()
                .map(|p| p.as_ptr())
                .unwrap_or(std::ptr::null_mut())
        };
    }
    unsafe { *result = as_raw(ab.into()) };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_create_external_arraybuffer(
    _env: napi_env,
    external_data: *mut c_void,
    byte_length: usize,
    finalize_cb: Option<napi_finalize>,
    finalize_hint: *mut c_void,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() || (external_data.is_null() && byte_length > 0) {
        return NAPI_INVALID_ARG;
    }
    let ab = v8::ArrayBuffer::new(scope, byte_length);
    if byte_length > 0 {
        if let Some(p) = ab.data() {
            unsafe {
                std::ptr::copy_nonoverlapping(
                    external_data as *const u8,
                    p.as_ptr() as *mut u8,
                    byte_length,
                )
            };
        }
    }
    if let Some(f) = finalize_cb {
        values::register_external(f, external_data, finalize_hint);
    }
    unsafe { *result = as_raw(ab.into()) };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_is_arraybuffer(
    _env: napi_env,
    value: napi_value,
    result: *mut bool,
) -> napi_status {
    let _scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = as_value(value).is_array_buffer() };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_arraybuffer_info(
    _env: napi_env,
    value: napi_value,
    data: *mut *mut c_void,
    byte_length: *mut usize,
) -> napi_status {
    let _scope = sc!();
    if value.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Ok(ab) = v8::Local::<v8::ArrayBuffer>::try_from(unsafe { as_value(value) }) else {
        return NAPI_INVALID_ARG;
    };
    unsafe {
        if !data.is_null() {
            *data = ab
                .data()
                .map(|p| p.as_ptr())
                .unwrap_or(std::ptr::null_mut());
        }
        if !byte_length.is_null() {
            *byte_length = ab.byte_length();
        }
    }
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_detach_arraybuffer(
    _env: napi_env,
    value: napi_value,
) -> napi_status {
    let _scope = sc!();
    let Ok(ab) = v8::Local::<v8::ArrayBuffer>::try_from(unsafe { as_value(value) }) else {
        return NAPI_INVALID_ARG;
    };
    if !ab.is_detachable() {
        return NAPI_DETACHABLE_ARRAYBUFFER_EXPECTED;
    }
    match ab.detach(None) {
        Some(true) => NAPI_OK,
        _ => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_is_detached_arraybuffer(
    _env: napi_env,
    value: napi_value,
    result: *mut bool,
) -> napi_status {
    let _scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Ok(ab) = v8::Local::<v8::ArrayBuffer>::try_from(unsafe { as_value(value) }) else {
        return NAPI_INVALID_ARG;
    };
    unsafe { *result = ab.byte_length() == 0 && ab.data().is_none() };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn node_api_is_sharedarraybuffer(
    _env: napi_env,
    value: napi_value,
    result: *mut bool,
) -> napi_status {
    let _scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = as_value(value).is_shared_array_buffer() };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn node_api_create_sharedarraybuffer(
    _env: napi_env,
    byte_length: usize,
    data: *mut *mut c_void,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Some(sab) = v8::SharedArrayBuffer::new(scope, byte_length) else {
        return NAPI_GENERIC_FAILURE;
    };
    if !data.is_null() {
        unsafe {
            *data = sab
                .data()
                .map(|p| p.as_ptr())
                .unwrap_or(std::ptr::null_mut())
        };
    }
    unsafe { *result = as_raw(sab.into()) };
    NAPI_OK
}

// ---- typed arrays --------------------------------------------------------

fn type_index(v: v8::Local<v8::Value>) -> Option<i32> {
    // The order is napi_typedarray_type's.
    if v.is_int8_array() {
        Some(0)
    } else if v.is_uint8_array() {
        Some(1)
    } else if v.is_uint8_clamped_array() {
        Some(2)
    } else if v.is_int16_array() {
        Some(3)
    } else if v.is_uint16_array() {
        Some(4)
    } else if v.is_int32_array() {
        Some(5)
    } else if v.is_uint32_array() {
        Some(6)
    } else if v.is_float32_array() {
        Some(7)
    } else if v.is_float64_array() {
        Some(8)
    } else if v.is_big_int64_array() {
        Some(9)
    } else if v.is_big_uint64_array() {
        Some(10)
    } else if v.is_float16_array() {
        // napi has no float16: it is a view this host can read but an addon has
        // no name for, so it is not reported as one of its types.
        None
    } else {
        None
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_is_typedarray(
    _env: napi_env,
    value: napi_value,
    result: *mut bool,
) -> napi_status {
    let _scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let v = unsafe { as_value(value) };
    unsafe { *result = v.is_typed_array() };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_create_typedarray(
    _env: napi_env,
    r#type: i32,
    length: usize,
    arraybuffer: napi_value,
    byte_offset: usize,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if arraybuffer.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Ok(ab) = v8::Local::<v8::ArrayBuffer>::try_from(unsafe { as_value(arraybuffer) }) else {
        return NAPI_ARRAYBUFFER_EXPECTED;
    };
    macro_rules! make {
        ($t:ty) => {{
            match <$t>::new(scope, ab, byte_offset, length) {
                Some(v) => {
                    unsafe { *result = as_raw(v.into()) };
                    NAPI_OK
                }
                None => NAPI_INVALID_ARG,
            }
        }};
    }
    match r#type {
        0 => make!(v8::Int8Array),
        1 => make!(v8::Uint8Array),
        2 => make!(v8::Uint8ClampedArray),
        3 => make!(v8::Int16Array),
        4 => make!(v8::Uint16Array),
        5 => make!(v8::Int32Array),
        6 => make!(v8::Uint32Array),
        7 => make!(v8::Float32Array),
        8 => make!(v8::Float64Array),
        9 => make!(v8::BigInt64Array),
        10 => make!(v8::BigUint64Array),
        _ => NAPI_INVALID_ARG,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_typedarray_info(
    _env: napi_env,
    value: napi_value,
    r#type: *mut i32,
    length: *mut usize,
    data: *mut *mut c_void,
    arraybuffer: *mut napi_value,
    byte_offset: *mut usize,
) -> napi_status {
    let scope = sc!();
    if value.is_null() {
        return NAPI_INVALID_ARG;
    }
    let v = unsafe { as_value(value) };
    let Some(t) = type_index(v) else {
        return NAPI_INVALID_ARG;
    };
    let Ok(view) = v8::Local::<v8::TypedArray>::try_from(v) else {
        return NAPI_INVALID_ARG;
    };
    let Ok(view_ab) = v8::Local::<v8::ArrayBufferView>::try_from(v) else {
        return NAPI_INVALID_ARG;
    };
    unsafe {
        if !r#type.is_null() {
            *r#type = t;
        }
        if !length.is_null() {
            *length = view.length();
        }
        if !data.is_null() {
            *data = view_ab.data();
        }
        if !byte_offset.is_null() {
            *byte_offset = view_ab.byte_offset();
        }
    }
    if !arraybuffer.is_null() {
        match view_ab.buffer(scope) {
            Some(ab) => unsafe { *arraybuffer = as_raw(ab.into()) },
            None => return NAPI_GENERIC_FAILURE,
        }
    }
    NAPI_OK
}

// ---- data views ----------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn napi_create_dataview(
    _env: napi_env,
    length: usize,
    arraybuffer: napi_value,
    byte_offset: usize,
    result: *mut napi_value,
) -> napi_status {
    let scope = sc!();
    if arraybuffer.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    let Ok(ab) = v8::Local::<v8::ArrayBuffer>::try_from(unsafe { as_value(arraybuffer) }) else {
        return NAPI_ARRAYBUFFER_EXPECTED;
    };
    if byte_offset + length > ab.byte_length() {
        return NAPI_INVALID_ARG;
    }
    // V8's embedder API in this crate has no DataView constructor, so the
    // builtin makes it — the same object JavaScript would build.
    let global = scope.get_current_context().global(scope);
    let Some(ctor) = crate::host::get_prop(scope, global, "DataView") else {
        return NAPI_GENERIC_FAILURE;
    };
    let Ok(ctor) = v8::Local::<v8::Function>::try_from(ctor) else {
        return NAPI_GENERIC_FAILURE;
    };
    let args = [
        ab.into(),
        v8::Number::new(scope, byte_offset as f64).into(),
        v8::Number::new(scope, length as f64).into(),
    ];
    match ctor.new_instance(scope, &args) {
        Some(o) => {
            unsafe { *result = as_raw(o.into()) };
            NAPI_OK
        }
        None => NAPI_GENERIC_FAILURE,
    }
}

#[no_mangle]
pub unsafe extern "C" fn napi_is_dataview(
    _env: napi_env,
    value: napi_value,
    result: *mut bool,
) -> napi_status {
    let _scope = sc!();
    if value.is_null() || result.is_null() {
        return NAPI_INVALID_ARG;
    }
    unsafe { *result = as_value(value).is_data_view() };
    NAPI_OK
}

#[no_mangle]
pub unsafe extern "C" fn napi_get_dataview_info(
    _env: napi_env,
    value: napi_value,
    byte_length: *mut usize,
    data: *mut *mut c_void,
    arraybuffer: *mut napi_value,
    byte_offset: *mut usize,
) -> napi_status {
    let scope = sc!();
    if value.is_null() {
        return NAPI_INVALID_ARG;
    }
    let v = unsafe { as_value(value) };
    if !v.is_data_view() {
        return NAPI_INVALID_ARG;
    }
    let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(v) else {
        return NAPI_INVALID_ARG;
    };
    unsafe {
        if !byte_length.is_null() {
            *byte_length = view.byte_length();
        }
        if !data.is_null() {
            *data = view.data();
        }
        if !byte_offset.is_null() {
            *byte_offset = view.byte_offset();
        }
    }
    if !arraybuffer.is_null() {
        match view.buffer(scope) {
            Some(ab) => unsafe { *arraybuffer = as_raw(ab.into()) },
            None => return NAPI_GENERIC_FAILURE,
        }
    }
    NAPI_OK
}
