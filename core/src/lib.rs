//! C ABI for the Qt front end.
//!
//! The surface is deliberately small: commands go in as a method name plus
//! JSON parameters and come back as JSON; background work reports through a
//! single event callback (called from worker threads).

pub mod ai;
pub mod engine;
pub mod http;
pub mod imap;
pub mod mcp;
pub mod models;
pub mod oauth;
pub mod parse;
pub mod render;
pub mod secrets;
pub mod smtp;
pub mod storage;

use engine::Engine;
use serde_json::{json, Value};
use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

pub type EventCallback = extern "C" fn(*const c_char);

pub struct GistEngine {
    inner: Arc<Engine>,
}

fn cstr(p: *const c_char) -> Option<String> {
    if p.is_null() {
        None
    } else {
        Some(unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
    }
}

fn into_c(s: String) -> *mut c_char {
    CString::new(s.replace('\0', "")).map(CString::into_raw).unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "C" fn gist_core_new(db_path: *const c_char) -> *mut GistEngine {
    let Some(path) = cstr(db_path) else { return std::ptr::null_mut() };
    match catch_unwind(|| Engine::open(&path)) {
        Ok(Ok(inner)) => Box::into_raw(Box::new(GistEngine { inner })),
        _ => std::ptr::null_mut(),
    }
}

#[no_mangle]
pub extern "C" fn gist_core_free(engine: *mut GistEngine) {
    if engine.is_null() {
        return;
    }
    let eng = unsafe { Box::from_raw(engine) };
    // Background threads keep the engine alive until they notice this.
    eng.inner.shutdown();
}

#[no_mangle]
pub extern "C" fn gist_core_set_callback(engine: *mut GistEngine, callback: Option<EventCallback>) {
    if engine.is_null() {
        return;
    }
    let eng = unsafe { &*engine };
    eng.inner.set_emitter(callback.map(|cb| {
        Arc::new(move |v: Value| {
            if let Ok(c) = CString::new(v.to_string()) {
                cb(c.as_ptr());
            }
        }) as engine::Emit
    }));
}

/// Runs a command. Returns `{"ok":true,"result":...}` or `{"ok":false,"error":"..."}`;
/// free the string with `gist_core_free_string`.
#[no_mangle]
pub extern "C" fn gist_core_call(engine: *mut GistEngine, method: *const c_char, params_json: *const c_char) -> *mut c_char {
    if engine.is_null() {
        return into_c(json!({"ok": false, "error": "engine not initialised"}).to_string());
    }
    let eng = unsafe { &*engine };
    let method = cstr(method).unwrap_or_default();
    let params: Value = cstr(params_json)
        .filter(|s| !s.trim().is_empty())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);

    let out = match catch_unwind(AssertUnwindSafe(|| eng.inner.call(&method, &params))) {
        Ok(Ok(result)) => json!({"ok": true, "result": result}),
        Ok(Err(e)) => json!({"ok": false, "error": e}),
        Err(_) => json!({"ok": false, "error": format!("internal error in {}", method)}),
    };
    into_c(out.to_string())
}

#[no_mangle]
pub extern "C" fn gist_core_free_string(s: *mut c_char) {
    if !s.is_null() {
        unsafe { drop(CString::from_raw(s)) };
    }
}
