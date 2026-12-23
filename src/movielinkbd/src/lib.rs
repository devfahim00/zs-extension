//! ZeroStream extension (ABI v1) — MovieLinkBD (movielinkbd.com).
//!
//! Ported from the MovieLinkBD CloudStream provider (com.cncverse.MovieLinkBDProvider):
//! mirror resolution through the movielinkbd.com hub, HTML catalog scraping,
//! obfuscated inline player manifests, `window.__PD2` watch frames, mlbd_hp
//! cookie bootstrap and the legacy `mg=` download tokens.

pub mod api;

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};

const MANIFEST: &str = r#"{
  "id": "movielinkbd",
  "name": "MovieLinkBD",
  "version": "1.0.0",
  "abiVersion": 1,
  "author": "devfahim00",
  "language": "bn",
  "description": "Movies, web series, anime and WWE from MovieLinkBD (movielinkbd.com). Hindi, Bangla and dual-audio releases with HLS and MP4 streams.",
  "adult": false,
  "capabilities": { "home": true, "search": true, "details": true, "sources": true, "tv": true }
}"#;

/// Runs [f], catching panics so they never cross the FFI boundary.
/// Errors are converted to `{"error": "..."}` documents per the spec.
fn guard(
    f: impl FnOnce() -> Result<serde_json::Value, String> + std::panic::UnwindSafe,
) -> *mut c_char {
    let out = match std::panic::catch_unwind(f) {
        Ok(Ok(value)) => value.to_string(),
        Ok(Err(msg)) => serde_json::json!({ "error": msg }).to_string(),
        Err(_) => r#"{"error":"MovieLinkBD extension panicked"}"#.to_string(),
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
