# zs-extension

**Official extension repository for [ZeroStream](https://github.com/devfahim00/ZeroStream)** —
the extension-driven streaming app for Android.

ZeroStream loads Rust-based extensions (`.zs` packages, ABI v1) straight from
this repository. The app's **default repository is this repo** — open the app →
**Extensions** tab → browse → Install. You can also add it manually via
*Add repository / URL* with:

```
https://github.com/devfahim00/zs-extension
```

---

## Extensions

| Extension | Version | Capabilities | Notes |
| --- | --- | --- | --- |
| **Bilibili.tv** | 1.0.0 | home · search · details · sources · tv | Anime, series and videos from Bilibili.tv (international gateway). Streams are DASH (m4s video + audio wrapped into an on-demand MPD served from the extension's loopback server) or HLS. Subtitles are attached when available. |
| **MovieLinkBD** | 1.0.0 | home · search · details · sources · tv | Movies, web series, anime and WWE from MovieLinkBD — Hindi, Bangla and dual-audio releases. HLS and MP4 streams straight from the site's watch frames, subtitles when published. |
| **ZeroStream Demo** | 1.0.0 | all | Sample catalog + public test streams. Good for checking that installs work. |

### About the MovieLinkBD extension

* The site rotates mirrors; the extension resolves the live mirror through the
  `movielinkbd.com` hub (most-linked mirror wins) and falls back to the last
  known mirror, so entries keep working after domain changes.
* Media ids are site paths (`movie/<key>`, `series/<key>`, `anime/<key>` …);
  episode ids carry the position suffix `~s<season>e<number>`.
* Details are scraped from the page (title, poster, genre/language/quality,
  year, meta description). Episode lists and stream links come from the page's
  obfuscated inline player manifest (`script#mlbdInlinePlayerData`) or the
  `window.__PD2` object inside the watch frame.
* Streams: **HLS Auto** (master `.m3u8`) and **MP4 Original** when published.
  Subtitle tracks published with the title are attached automatically.
* The provider bootstraps the site's `mlbd_hp` cookie and the legacy
  `mg=` download tokens (`/g` endpoint) when the server asks for them.
* If Cloudflare shows a hard human-verification page, a clear message is
  returned — retry after the check clears.

### About the Bilibili.tv extension

* Media ids: `season/<id>` (series), `ep/<id>` (episode), `video/<aid>` (UGC video).
* Home shows the *Latest Updates* timeline plus genre rows (Anime, Action, Drama,
  Romance, Isekai, Movies).
* Quality selection: one source per quality (avc1 preferred, HEVC marked).
* Some Bilibili.tv titles are **geo-locked to Southeast Asia** or **premium**;
  locked qualities are skipped and a clear message is shown when nothing is
  playable. Anonymous access only — no login is required or supported.
* Not affiliated with Bilibili. Content belongs to its respective owners.

---

## Repository format

Any static file host serving a `repo.json` index works as a ZeroStream
repository. `file`/`icon` paths resolve relative to the `repo.json` URL,
`sha256` is verified after download. Full spec:
[ZeroStream / docs/EXTENSION_SPEC.md](https://github.com/devfahim00/ZeroStream/blob/main/docs/EXTENSION_SPEC.md).

```
zs-extension/
├── repo.json                        # repository index
├── extensions/
│   ├── bilibili-1.0.0.zs            # packaged extension (zip: manifest.json + icon.png + libs/arm64-v8a/libext_*.so)
│   └── demo-extension-1.0.0.zs
├── icons/
│   └── bilibili.png
└── src/
    └── bilibili/                    # Rust crate (source of the bilibili extension)
        ├── Cargo.toml
        ├── manifest.json
        ├── package_zs.py
        └── src/
            ├── lib.rs               # C ABI exports (zs_manifest/zs_home/zs_search/zs_details/zs_sources/zs_free)
            ├── api.rs               # Bilibili.tv gateway client + JSON mapping
            ├── mpd.rs               # loopback DASH MPD server
            └── bin/zstest.rs        # host test harness
```

## Building the Bilibili extension from source

Requirements: Rust (with `aarch64-linux-android` target) + Android NDK r25+.

```bash
cd src/bilibili

# point .cargo/config.toml's linker at your NDK clang, then:
export NDKBIN=$ANDROID_NDK/toolchains/llvm/prebuilt/linux-x86_64/bin
export CC_aarch64_linux_android=$NDKBIN/aarch64-linux-android24-clang
export AR_aarch64_linux_android=$NDKBIN/llvm-ar

cargo build --release --target aarch64-linux-android
python3 package_zs.py        # writes ../../extensions/bilibili-<version>.zs
```

A host-side smoke test (no Android needed) exercises every ABI call against
the live API:

```bash
cargo run --bin zstest --release
```

## License

MIT — see [LICENSE](LICENSE).
