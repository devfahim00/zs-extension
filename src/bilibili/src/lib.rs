//! ZeroStream extension (ABI v1) — Bilibili.tv international.
//!
//! Home / search / details / sources are all driven by the public
//! api.bilibili.tv intl gateway. DASH streams are wrapped into on-demand
//! MPD manifests served from a loopback HTTP server (see `mpd.rs`).

pub mod api;
mod mpd;

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};

const MANIFEST: &str = r#"{
  "id": "bilibili",
  "name": "Bilibili.tv",
  "version": "1.0.0",
  "abiVersion": 1,
  "author": "devfahim00",
  "language": "multi",
  "description": "Anime, series and videos from Bilibili.tv (international). Some titles are region-locked or premium.",
  "adult": false,
  "capabilities": { "home": true, "search": true, "details": true, "sources": true, "tv": true }
}"#;

/// Runs [f], catching panics so they never cross the FFI boundary.
/// Errors are converted to `{"error": "..."}` documents per the spec.
fn guard(f: impl FnOnce() -> Result<serde_json::Value, String> + std::panic::UnwindSafe) -> *mut c_char {
    let out = match std::panic::catch_unwind(f) {
        Ok(Ok(value)) => value.to_string(),
        Ok(Err(msg)) => serde_json::json!({ "error": msg }).to_string(),
        Err(_) => r#"{"error":"Bilibili extension panicked"}"#.to_string(),
    };
    match CString::new(out) {
        Ok(c) => c.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

fn arg_str<'a>(ptr: *const c_char) -> &'a str {
    if ptr.is_null() {
        return "";
    }
    unsafe { CStr::from_ptr(ptr) }.to_str().unwrap_or("")
}

/** Manifest exposed for the host test harness. */
pub fn test_manifest() -> String {
    MANIFEST.to_string()
}

// ------------------------------------------------------------------- ABI v1

#[no_mangle]
pub extern "C" fn zs_manifest() -> *mut c_char {
    match CString::new(MANIFEST) {
        Ok(c) => c.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

#[no_mangle]
pub extern "C" fn zs_free(ptr: *mut c_char) {
    if !ptr.is_null() {
        unsafe { drop(CString::from_raw(ptr)) }
    }
}

#[no_mangle]
pub extern "C" fn zs_home(page: c_int) -> *mut c_char {
    guard(|| api::home(page))
}

#[no_mangle]
pub extern "C" fn zs_search(query: *const c_char, page: c_int) -> *mut c_char {
    let q = arg_str(query);
    guard(|| api::search(q, page))
}

#[no_mangle]
pub extern "C" fn zs_details(media_id: *const c_char) -> *mut c_char {
    let id = arg_str(media_id);
    guard(|| api::details(id))
}

#[no_mangle]
pub extern "C" fn zs_sources(media_id: *const c_char) -> *mut c_char {
    let id = arg_str(media_id);
    guard(|| api::sources(id))
}
