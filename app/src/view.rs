//! UI messages transfer their box once. The UI borrows child nodes only until
//! the message handler returns. Large timelines never become a second JSON DOM.
use serde_json::Value;
use std::ffi::{c_char, CStr, CString};
#[no_mangle]
unsafe extern "C" fn view_drop(p: *mut Value) {
    if !p.is_null() {
        drop(Box::from_raw(p));
    }
}
#[no_mangle]
unsafe extern "C" fn view_parse(p: *const c_char) -> *mut Value {
    Box::into_raw(Box::new(
        serde_json::from_slice(CStr::from_ptr(p).to_bytes()).unwrap_or_default(),
    ))
}
#[no_mangle]
unsafe extern "C" fn view_child(p: *const Value, k: *const c_char, i: usize) -> *const Value {
    let Some(v) = p.as_ref() else {
        return std::ptr::null();
    };
    let found = if k.is_null() {
        v.get(i)
    } else {
        CStr::from_ptr(k).to_str().ok().and_then(|name| v.get(name))
    };
    found.map_or(std::ptr::null(), std::ptr::from_ref)
}
#[no_mangle]
unsafe extern "C" fn view_len(p: *const Value) -> usize {
    p.as_ref().and_then(Value::as_array).map_or(0, Vec::len)
}
#[no_mangle]
unsafe extern "C" fn view_num(p: *const Value, d: i64) -> i64 {
    p.as_ref()
        .and_then(|v| v.as_i64().or_else(|| v.as_bool().map(i64::from)))
        .unwrap_or(d)
}
#[no_mangle]
unsafe extern "C" fn view_str(p: *const Value, n: *mut usize) -> *const u8 {
    let s = p.as_ref().and_then(Value::as_str).unwrap_or_default();
    *n = s.len();
    s.as_ptr()
}
#[no_mangle]
unsafe extern "C" fn view_dump(p: *const Value) -> *mut c_char {
    CString::new(p.as_ref().unwrap_or(&Value::Null).to_string())
        .unwrap_or_default()
        .into_raw()
}
#[no_mangle]
unsafe extern "C" fn view_free(s: *mut c_char) {
    if !s.is_null() {
        drop(CString::from_raw(s));
    }
}
#[no_mangle]
unsafe extern "C" fn view_items(
    p: *const Value,
    out: *mut std::ffi::c_void,
    add: extern "C" fn(*mut std::ffi::c_void, *const u8, usize, *const Value) -> bool,
) {
    if let Some(v) = p.as_ref().and_then(Value::as_object) {
        for (k, v) in v {
            if !add(out, k.as_ptr(), k.len(), v) {
                break;
            }
        }
    }
}
