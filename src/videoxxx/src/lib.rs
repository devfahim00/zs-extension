//! ZeroStream extension (ABI v1) — VideoXXX (videoxxx.sex).
//!
//! Ported from the VideoXxx CloudStream provider (com.videoxxx.VideoXxxProvider):
//! KVS catalog scraping (`div.item` grids, `u=` redirect-link unwrapping,
//! `.pagination .next` continuation), OpenGraph detail pages and inline
//! player JS stream extraction (`video_url` / `video_alt_url` / `get_file`
//! downloads with a `remote_control.php` fallback).

pub mod api;

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};

const MANIFEST: &str = r#"{
  "id": "videoxxx",
  "name": "VideoXXX",
  "version": "1.0.0",
  "abiVersion": 1,
  "author": "devfahim00",
  "language": "en",
  "description": "Adult videos from VideoXXX (videoxxx.sex). Desi, Indian, amateur and international clips with MP4 streams up to 1080p.",
  "adult": true,
  "icon": "icon.png",
  "capabilities": { "home": true, "search": true, "details": true, "sources": true, "tv": false }
}"#;

/// Runs [f], catching panics so they never cross the FFI boundary.
/// Errors are converted to `{"error": "..."}` documents per the spec.
fn guard(
    f: impl FnOnce() -> Result<serde_json::Value, String> + std::panic::UnwindSafe,
) -> *mut c_char {
    let out = match std::panic::catch_unwind(f) {
        Ok(Ok(value)) => value.to_string(),
        Ok(Err(msg)) => serde_json::json!({ "error": msg }).to_string(),
        Err(_) => r#"{"error":"VideoXXX extension panicked"}"#.to_string(),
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
