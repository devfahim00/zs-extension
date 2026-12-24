# zs-extension

**Official extension repository for [ZeroStream](https://github.com/devfahim00/ZeroStream)** —
the extension-driven streaming app for Android.

ZeroStream loads Rust-based extensions (`.zs` packages, ABI v1) straight from
this repository at runtime. It is the app's **default repository**: open the
app → **Extensions** tab → browse → Install, or add it manually via
*Repositories* with:

```
https://github.com/devfahim00/zs-extension
```

News and support: [t.me/projectredfox](https://t.me/projectredfox)

---

## Extensions

| Extension | Version | Capabilities | Notes |
| --- | --- | --- | --- |
| **MovieLinkBD** | 1.0.0 | home · search · details · sources · tv | Movies, web series, anime and WWE from MovieLinkBD — Hindi, Bangla and dual-audio releases. HLS and MP4 streams straight from the site's watch frames, subtitles when published. |
| **VideoXXX** | 1.0.0 | home · search · details · sources | Adult videos from videoxxx.sex — desi, Indian, amateur and international clips. MP4 streams up to 1080p with 480p and download alternates. |
| **DesiTales** | 1.0.0 | home · search · details · sources | Desi Indian adult videos from desitales2.com — Indian sex MMS, bhabhi, bangla, college girl and Pakistani clips, played from direct CDN MP4s. |

### About the MovieLinkBD extension

* The site rotates mirrors; the extension resolves the live mirror through the
  `movielinkbd.com` hub (most-linked mirror wins) and falls back to the last
  known mirror, so entries keep working after domain changes.
* Media ids are site paths (`movie/<key>`, `series/<key>`, `anime/<key>` …);
  episode ids carry the position suffix `~s<season>e<number>`.
* Details are scraped from the page; episode lists and stream links come from
  the obfuscated inline player manifest (`script#mlbdInlinePlayerData`) or the
  `window.__PD2` object inside the watch frame.
* Streams: **HLS Auto** (master `.m3u8`) and **MP4 Original** when published,
  with subtitles attached automatically.
* If Cloudflare shows a hard human-verification page, a clear message is
  returned — retry after the check clears.

### About the VideoXXX extension

* Catalog from the videoxxx.sex KVS grids: 14 home sections (Home, Latest
  Updates, Top Rated, Most Viewed and ten categories) with full pagination
  and search.
* Card links are `/z/o.php?...&u=<url>` redirect wrappers; the extension
  unwraps them (percent-decoded or plain) and strips the `pqr=` tracker, so
  ids are always clean absolute video URLs.
* Streams come from the inline player JavaScript — `video_url` (**1080p**),
  `video_alt_url` (**480p**) — plus `.mp4` download anchors (**Original**)
  and a `remote_control.php` fallback (**HD**), all with the site referer
  attached.

### About the DesiTales extension

* Catalog from the desitales2.com `/videos` KVS grids: 14 home sections
  (Home, Latest Updates, Top Rated, Most Viewed and ten desi categories)
  with pagination and search; ad tiles are filtered out.
* The player never exposes stream URLs, so the extension reconstructs them:
  the `video_id` flashvar plus the screenshots folder — read from
  `videos_screenshots` paths, `get_file` links or the JSON-LD `contentUrl` —
  yields the direct CDN file `cdn.desitales2.com/<folder>/<id>/<id>.mp4`.
* desitales2.com sits behind Cloudflare; when a hard human-verification page
  appears, a clear message is returned — retry after the check clears.

Not affiliated with any provider. Content belongs to its respective owners.

---

## Building an extension

This section is the complete walkthrough for writing a **working** ZeroStream
extension. The ABI and JSON schemas are specified in detail in
[docs/EXTENSION_SPEC.md](./docs/EXTENSION_SPEC.md) — this guide shows how those
pieces fit together in practice. You can write and build an extension entirely
on GitHub: push your crate to `src/` here and the workflow does the rest.

### How an extension works

```
ZeroStream app ── dlopen ──> libext_<id>.so (Rust, arm64-v8a)
      │                            │
      │  zs_manifest()             │  manifest: id, version, capabilities
      │  zs_home(page)             │  sections + posters for the Home tab
      │  zs_search(query, page)    │  results for the Search tab
      │  zs_details(mediaId)       │  overview, poster, seasons, episodes
      │  zs_sources(mediaId)       │  playable video sources (+subtitles)
      └──── every call returns one JSON string, freed by zs_free() ─────┘
```

An extension is a **Rust cdylib** that answers every call with a single JSON
document. Declare truthfully which capabilities you implement in
`manifest.json` — the app hides the corresponding screens otherwise.

### Step 1 — scaffold the crate

Create `src/<id>/` (use your extension id, `[a-z0-9_-]+`):

```
src/myprovider/
├── Cargo.toml
├── manifest.json
├── icon.png            (optional, 512x512 PNG)
└── src/lib.rs
```

**`manifest.json`** — validated before anything is loaded:

```json
{
  "id": "myprovider",
  "name": "My Provider",
  "version": "1.0.0",
  "abiVersion": 1,
  "author": "you",
  "language": "en",
  "description": "One line shown in the app.",
  "adult": false,
  "capabilities": { "home": true, "search": true, "details": true, "sources": true, "tv": false }
}
```

**`Cargo.toml`** — the `[lib]` name decides the `.so` name (`libext_myprovider.so`):

```toml
[package]
name = "zs-ext-myprovider"
version = "1.0.0"
edition = "2021"

[lib]
name = "ext_myprovider"
crate-type = ["cdylib", "rlib"]
path = "src/lib.rs"

[dependencies]
ureq = "2.12"        # HTTP client (no async needed)
serde_json = "1"     # every return value is JSON

[profile.release]
opt-level = "s"
lto = "thin"
strip = true
```

HTML sites? Add `scraper = "0.20"`. JSON APIs? `serde` + `serde_json`.

### Step 2 — implement the C ABI exports

`src/lib.rs` — the complete skeleton. Panics must never cross the FFI
boundary, hence the `guard` wrapper; errors become `{"error": "..."}`:

```rust
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};

const MANIFEST: &str = r#"{ "id":"myprovider", "name":"My Provider",
  "version":"1.0.0", "abiVersion":1, "author":"you", "language":"en",
  "description":"...", "adult":false,
  "capabilities":{"home":true,"search":true,"details":true,"sources":true,"tv":false} }"#;

fn guard(f: impl FnOnce() -> Result<serde_json::Value, String> + std::panic::UnwindSafe)
    -> *mut c_char
{
    let out = match std::panic::catch_unwind(f) {
        Ok(Ok(value)) => value.to_string(),
        Ok(Err(msg)) => serde_json::json!({ "error": msg }).to_string(),
        Err(_) => r#"{"error":"extension panicked"}"#.to_string(),
    };
    CString::new(out).map(|c| c.into_raw()).unwrap_or(std::ptr::null_mut())
}

fn arg<'a>(ptr: *const c_char) -> &'a str {
    if ptr.is_null() { return ""; }
    unsafe { CStr::from_ptr(ptr) }.to_str().unwrap_or("")
}

#[no_mangle]
pub extern "C" fn zs_manifest() -> *mut c_char {
    match CString::new(MANIFEST) { Ok(c) => c.into_raw(), Err(_) => std::ptr::null_mut() }
}

#[no_mangle]
pub extern "C" fn zs_free(ptr: *mut c_char) {
    if !ptr.is_null() { unsafe { drop(CString::from_raw(ptr)) } }
}

#[no_mangle]
pub extern "C" fn zs_home(page: c_int) -> *mut c_char {
    guard(|| home(page))                      // put your logic in api.rs
}

#[no_mangle]
pub extern "C" fn zs_search(query: *const c_char, page: c_int) -> *mut c_char {
    let q = arg(query);
    guard(|| search(q, page))
}

#[no_mangle]
pub extern "C" fn zs_details(media_id: *const c_char) -> *mut c_char {
    let id = arg(media_id);
    guard(|| details(id))
}

#[no_mangle]
pub extern "C" fn zs_sources(media_id: *const c_char) -> *mut c_char {
    let id = arg(media_id);
    guard(|| sources(id))
}
```

Only `zs_manifest` and `zs_free` are mandatory; export the others to match
your capabilities.

### Step 3 — return the right JSON

Schemas (all fields optional unless noted, unknown fields ignored):

```jsonc
// zs_home(page)  — page starts at 1; hasMore=false stops pagination
{ "sections": [ { "title": "Trending",
    "items": [ { "id": "movie/xyz", "name": "Title", "poster": "https://…/p.jpg",
                 "type": "movie", "year": 2024 } ] } ],
  "hasMore": true }

// zs_search(query, page)
{ "items": [ { …same item shape… } ], "hasMore": false }

// zs_details(mediaId) — "type" is movie|tv; movies use empty "seasons"
{ "id": "movie/xyz", "name": "Title", "overview": "…", "poster": "…",
  "backdrop": "…", "type": "movie", "year": 2024, "genres": ["Action"],
  "seasons": [ { "number": 1, "title": "Season 1",
      "episodes": [ { "id": "movie/xyz~s1e1", "number": 1, "title": "Pilot",
                      "thumbnail": "…", "duration": "42m" } ] } ] }

// zs_sources(mediaId) — mediaId is the item id (movies) or episode id (TV)
{ "sources": [ { "id": "s1", "name": "HLS 1080p", "url": "https://…/m3u8",
    "type": "hls", "quality": "1080p",
    "headers": { "Referer": "https://provider.example" },
    "subtitles": [ { "url": "…/en.vtt", "language": "en", "label": "English", "format": "vtt" } ] } ] }
```

* `type`: `hls` (m3u8) · `dash` (mpd) · `mp4` (progressive).
* `headers` are attached to every video/segment request.
* Poster/thumbnail URLs must be fetchable by the app without special headers.
* Return `{"error":"human readable message"}` on failure — the app shows it.

A full production example: [src/movielinkbd](./src/movielinkbd)
(HTML scraping, mirror resolution, HLS + MP4, subtitles).

### Step 4 — build

**On GitHub (recommended):** commit the crate under `src/` and push. The
[Build extensions](./.github/workflows/build.yml) workflow compiles every
crate for `arm64-v8a`, packages the `.zs` files and commits them back with an
updated `repo.json`. That is all — the extension is now installable from the
app.

**Locally:**

```bash
rustup target add aarch64-linux-android
cp src/myprovider/.cargo/config.toml.example src/myprovider/.cargo/config.toml
# edit config.toml: point the linker at your NDK's aarch64-linux-android24-clang
python3 scripts/build_repo.py            # builds src/* → extensions/ + repo.json
```

`scripts/build_repo.py` is the single packaging entry point: it zips
`manifest.json`, `icon.png` and `libs/arm64-v8a/libext_<id>.so` into
`extensions/<id>-<version>.zs`, recomputes `size`/`sha256` and rewrites
`repo.json` (keeping the repository name/website/description). Use
`--only <id>` for one crate, `--prune` to drop outdated packages.

The `.zs` format is a plain ZIP:

```
<id>-<version>.zs
├── manifest.json
├── icon.png                  (optional)
└── libs/arm64-v8a/libext_<id>.so
```

### Step 5 — publish & update

* **First publish:** push the crate (or run the workflow). It appears in the
  app's *Install official extension* browser immediately.
* **Updates:** bump `version` in **both** `manifest.json` and `Cargo.toml`,
  push, done. The app compares versions and shows an *Update* badge.
* `abiVersion` must stay `1` until the app ships a new ABI.
* Keep `Cargo.lock` committed so CI builds are reproducible.

### Testing outside the phone

Give the crate a `[[bin]]` harness (see
[src/movielinkbd/src/bin/zstest.rs](./src/movielinkbd/src/bin/zstest.rs)):

```bash
cargo run --bin zstest -- home 1
cargo run --bin zstest -- search "dhaka"
cargo run --bin zstest -- details movie/xyz
cargo run --bin zstest -- sources movie/xyz~s1e1
```

Then install the real `.zs` in the app: *Extensions → Install official
extension* (or *Install from file / URL* for direct testing).

### Checklist before pushing

- [ ] `manifest.json` and `Cargo.toml` versions match and were bumped
- [ ] `abiVersion` is `1`; capabilities match the exported functions
- [ ] All URLs are absolute; posters load without special headers
- [ ] No panics across FFI (every export goes through `guard`)
- [ ] `Cargo.lock` committed; no `target/` or local `.cargo/config.toml`

---

## Repository format

Any static file host exposing a `repo.json` index works as a ZeroStream
repository. `file`/`icon` paths resolve relative to the `repo.json` URL;
`sha256` is verified after download when present. Full spec:
[docs/EXTENSION_SPEC.md](./docs/EXTENSION_SPEC.md).

```json
{
  "name": "zs-extension (official)",
  "website": "https://github.com/devfahim00/zs-extension",
  "description": "Official ZeroStream extensions",
  "extensions": [
    { "id": "movielinkbd", "name": "MovieLinkBD", "version": "1.0.0",
      "language": "bn", "description": "…",
      "file": "extensions/movielinkbd-1.0.0.zs",
      "size": 1366929, "sha256": "…hex…", "icon": "icons/movielinkbd.png" }
  ]
}
```

GitHub repository URLs (`github.com/user/repo`) are accepted by the app and
rewritten to `raw.githubusercontent.com/.../main/repo.json` (with a `master`
fallback).

## Repository layout

```
zs-extension/
├── repo.json                 # index consumed by the app (auto-generated)
├── extensions/               # built .zs packages (auto-generated)
├── icons/                    # published icons (auto-generated)
├── scripts/build_repo.py     # build + package + index generator
├── docs/EXTENSION_SPEC.md    # full ABI v1 specification
└── src/                      # Rust sources, one crate per extension
    └── movielinkbd/
```

Everything under `extensions/`, `icons/` and `repo.json` is produced by the
build workflow — never edit them by hand.

## Disclaimer

ZeroStream ships no content. Everything browsable comes from user-installed
third-party extensions; this project is not affiliated with any provider.
