# ZeroStream Extension Specification (ABI v1)

ZeroStream extensions are **Rust libraries compiled for Android** and distributed
as `.zs` packages. The app downloads, verifies, unpacks and `dlopen()`s them at
runtime, then calls a small C ABI. Any language that can produce a
`cdylib`/shared library with C exports can be used, but the reference toolchain
is Rust.

- **Supported ABI version:** `1`
- **Supported architectures:** `arm64-v8a`, `armeabi-v7a`, `x86`, `x86_64` —
  a package should ship a `.so` for **every** ABI under `libs/<abi>/` so it
  works on all devices (the app picks the one matching the device)

---

## 1. Package layout (`.zs`)

A `.zs` file is a normal ZIP archive:

```
my-extension.zs
├── manifest.json
├── icon.png                 (optional, referenced by manifest "icon")
└── libs/
    ├── arm64-v8a/
    │   └── libext_myextension.so     (exactly ONE .so file per ABI dir)
    ├── armeabi-v7a/
    │   └── libext_myextension.so
    ├── x86/
    │   └── libext_myextension.so
    └── x86_64/
        └── libext_myextension.so
```

### manifest.json

```json
{
  "id": "demo",
  "name": "ZeroStream Demo",
  "version": "1.0.0",
  "abiVersion": 1,
  "author": "devfahim00",
  "language": "en",
  "description": "Demo extension with sample content",
  "adult": false,
  "capabilities": {
    "home": true,
    "search": true,
    "details": true,
    "sources": true,
    "tv": true
  }
}
```

| Field | Meaning |
| --- | --- |
| `id` | Unique stable identifier `[a-z0-9_-]+`. Also used as install directory. |
| `name` | Display name. |
| `version` | Semver-ish string, compared numerically for updates. |
| `abiVersion` | Must equal `1` for this app version. |
| `capabilities` | Which features the extension provides (see §3). |
| `adult` | Marks 18+ (adult) content. The app hides adult extensions from repository listings until the user enables adult content in the app (Extensions, Browse, "Adult content"). |

The app validates `manifest.json` **before** loading the library, then calls
`zs_manifest()` after loading and cross-checks `id`/`abiVersion`. The runtime
manifest is the source of truth for the UI.

---

## 2. Exported symbols (C ABI)

All functions are `extern "C"` and must be exported from the `.so`:

| Symbol | Signature | Required |
| --- | --- | --- |
| `zs_manifest` | `const char* zs_manifest(void)` | **yes** |
| `zs_home` | `char* zs_home(int32_t page)` | if `capabilities.home` |
| `zs_search` | `char* zs_search(const char* query, int32_t page)` | if `capabilities.search` |
| `zs_details` | `char* zs_details(const char* mediaId)` | if `capabilities.details` |
| `zs_sources` | `char* zs_sources(const char* mediaId)` | if `capabilities.sources` |
| `zs_free` | `void zs_free(char* ptr)` | **yes** |

Rules:

1. **All arguments and return values are UTF-8.**
2. Every function **returns a heap-allocated NUL-terminated string** holding a
   single JSON document (schemas in §4). Return `NULL` to signal failure — the
   app surfaces the error. The special JSON document `{"error":"message"}`
   also maps to a user-visible error.
3. Every returned pointer **must be freed by the app via `zs_free`**. The
   canonical Rust implementation returns `CString::into_raw(...)` and frees
   with `CString::from_raw(...)`.
4. **Memory safety:** never panic across the FFI boundary. Wrap every function
   body in `std::panic::catch_unwind` (see the demo extension).
5. **Thread safety:** functions may be called from any thread, but never
   concurrently for the same extension (the app serializes calls).
6. Functions should not block forever — the app has no way to cancel a native
   call.
7. `mediaId`, `query` etc. are opaque strings; do not assume any format. URLs
   must be absolute.

### Rust skeleton

```rust
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};

macro_rules! zs_export { ($e:expr) => {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| $e)).ok()
}}

#[no_mangle]
pub extern "C" fn zs_manifest() -> *mut c_char {
    let json = r#"{"id":"demo","name":"Demo","version":"1.0.0","abiVersion":1,...}"#;
    CString::new(json).unwrap().into_raw()
}

#[no_mangle]
pub extern "C" fn zs_free(ptr: *mut c_char) {
    if !ptr.is_null() { unsafe { drop(CString::from_raw(ptr)) } }
}

#[no_mangle]
pub extern "C" fn zs_search(query: *const c_char, page: c_int) -> *mut c_char {
    let q = unsafe { CStr::from_ptr(query) }.to_str().unwrap_or("");
    zs_export!(build_search(q, page))            -> CString::into_raw
        .map(|s| s.into_raw())                   // NULL on panic
        .unwrap_or(std::ptr::null_mut())
}
```

---

## 3. Capabilities

| Capability | Gate in the app |
| --- | --- |
| `home` | Home tab shows the extension's sections; otherwise a hint screen |
| `search` | Search tab works; otherwise "search not supported" |
| `details` | Media items are openable; otherwise an error is shown |
| `sources` | Play buttons appear and `zs_sources` is called |
| `tv` | Details may contain `seasons`/`episodes`; UI shows season chips + episode list. For movies leave `seasons` empty. |

The app also probes which symbols actually exist in the `.so` and refuses calls
to missing ones, but declare capabilities truthfully.

---

## 4. JSON schemas

Common item shape:

```json
{ "id": "mv-1", "name": "Some Movie", "poster": "https://…/poster.jpg",
  "type": "movie", "year": 2024, "url": null }
```

Unknown fields are ignored; all fields are optional with defaults unless noted.

### zs_home(page) →

```json
{
  "sections": [
    { "title": "Trending", "items": [ { …item… } ] }
  ],
  "hasMore": false
}
```

`page` starts at `1`. Return empty `sections` or `"hasMore": false` to stop
pagination.

### zs_search(query, page) →

```json
{ "items": [ { …item… } ], "hasMore": false }
```

### zs_details(mediaId) →

```json
{
  "id": "tv-1",
  "name": "Demo Series",
  "overview": "Long description…",
  "poster": "https://…",
  "backdrop": "https://…",
  "type": "tv",
  "year": 2025,
  "genres": ["Drama", "Sci-Fi"],
  "seasons": [
    {
      "number": 1,
      "title": "Season 1",
      "episodes": [
        { "id": "tv-1-s1e1", "number": 1, "title": "The Beginning",
          "thumbnail": "https://…", "duration": "42m" }
      ]
    }
  ]
}
```

Movies use `"type": "movie"` and an empty `seasons` array.

### zs_sources(mediaId) →

`mediaId` is either the item id (movies) or the **episode id** (TV).

```json
{
  "sources": [
    {
      "id": "src-1",
      "name": "HLS 1080p",
      "url": "https://…/stream.m3u8",
      "type": "hls",
      "quality": "1080p",
      "headers": { "Referer": "https://provider.example", "User-Agent": "…" },
      "subtitles": [
        { "url": "https://…/en.vtt", "language": "en", "label": "English", "format": "vtt" }
      ]
    }
  ]
}
```

| Field | Values |
| --- | --- |
| `type` | `hls` (m3u8) · `dash` (mpd) · `mp4` (progressive) |
| `headers` | Extra HTTP headers sent with all video/segment requests |
| `subtitles[].format` | `vtt` · `srt` · `ass` |

Poster/thumbnail URLs must be fetchable by the app without special headers
(proxy them in the extension if needed).

---

## 5. Building an extension

### With cargo-ndk (recommended)

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi \
                  i686-linux-android x86_64-linux-android
cargo install cargo-ndk
cd my-extension
cargo ndk -t arm64-v8a -t armeabi-v7a -t x86 -t x86_64 -o libs build --release
```

### Without cargo-ndk

Create `.cargo/config.toml` (see `config.toml.example` in the demo extension):

```toml
[target.aarch64-linux-android]
linker = "<NDK>/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android24-clang"

[target.armv7-linux-androideabi]
linker = "<NDK>/toolchains/llvm/prebuilt/linux-x86_64/bin/armv7a-linux-androideabi24-clang"

[target.i686-linux-android]
linker = "<NDK>/toolchains/llvm/prebuilt/linux-x86_64/bin/i686-linux-android24-clang"

[target.x86_64-linux-android]
linker = "<NDK>/toolchains/llvm/prebuilt/linux-x86_64/bin/x86_64-linux-android24-clang"
```

```bash
cargo build --release --target aarch64-linux-android --target armv7-linux-androideabi \
                         --target i686-linux-android --target x86_64-linux-android
# results: target/<triple>/release/libext_myext.so
```

### Packaging

Zip `manifest.json` (+ optional `icon.png`) and one `.so` per ABI under
`libs/<abi>/` (`arm64-v8a`, `armeabi-v7a`, `x86`, `x86_64`):

```bash
python3 package_zs.py   # in examples/demo-extension
```

---

## 6. Extension repositories

A repository is any static file host exposing a `repo.json` index.
ZeroStream's default repository is
`https://raw.githubusercontent.com/devfahim00/zs-extension/main/repo.json`.

```json
{
  "name": "zs-extension (official)",
  "website": "https://github.com/devfahim00/zs-extension",
  "description": "Official ZeroStream extensions",
  "extensions": [
    {
      "id": "demo",
      "name": "ZeroStream Demo",
      "version": "1.0.0",
      "language": "en",
      "description": "Demo extension with sample content",
      "adult": false,
      "file": "extensions/demo-extension-1.0.0.zs",
      "size": 350000,
      "sha256": "…hex…",
      "icon": "icons/demo.png"
    }
  ]
}
```

* `adult` (optional, default `false`) marks 18+ extensions; the app hides
  them from the list until the user enables adult content in the app.
* `file` (and `icon`) are resolved **relative to the repo.json URL**; absolute
  URLs are also accepted.
* `sha256` is verified after download when present.
* GitHub repository URLs (`github.com/user/repo`) are accepted by the app and
  rewritten to `raw.githubusercontent.com/.../main/repo.json`
  (with a `master` fallback).

---

## 7. Versioning & compatibility

* The ABI is versioned by `abiVersion` in both the package manifest and
  `zs_manifest()`. Mismatch ⇒ install/load is rejected with a clear message.
* Package `version` is compared numerically (dot/dash separated segments) to
  decide between *Install* / *Update* / *Installed* buttons.
