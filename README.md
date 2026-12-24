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

## Packages only — no sources

This repository is a **distribution channel**: it contains only the built
`.zs` packages, their icons and the `repo.json` index the app reads. The Rust
sources are developed and compiled in a **private build repository** and only
the finished packages are pushed here by CI. If you are looking for source
code, it is not published here by design.

Want to write your own extension? The full `.zs` package format and the C ABI
are documented in [docs/EXTENSION_SPEC.md](./docs/EXTENSION_SPEC.md).

---

## Repository format

`file`/`icon` paths resolve relative to the `repo.json` URL;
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
zs-extension/                 # packages only - no sources here
├── repo.json                 # index consumed by the app (auto-generated)
├── extensions/               # built multi-ABI .zs packages (auto-generated)
├── icons/                    # published icons (auto-generated)
└── docs/EXTENSION_SPEC.md    # full ABI v1 specification
```

Everything under `extensions/`, `icons/` and `repo.json` is produced by the
private build pipeline — never edit them by hand.

## Disclaimer

ZeroStream ships no content. Everything browsable comes from user-installed
third-party extensions; this project is not affiliated with any provider.
