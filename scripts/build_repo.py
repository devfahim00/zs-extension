#!/usr/bin/env python3
"""Build every Rust extension crate under src/ into .zs packages.

Used by CI in both zs-ext (private sources) and zs-extension (public repo):
compiles each crate for aarch64-linux-android, packages it as <id>-<version>.zs
(manifest.json + icon.png + libs/arm64-v8a/<lib>.so) and regenerates repo.json
with size and sha256. Existing top-level repo.json metadata
(name/website/description) is preserved.

Requires:
  rustup target add aarch64-linux-android
  CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER pointing at the NDK clang wrapper
  (or a .cargo/config.toml with the linker configured).

Usage:
  python3 scripts/build_repo.py                       # build all of src/*
  python3 scripts/build_repo.py --only movielinkbd    # build one crate
  python3 scripts/build_repo.py --prune               # drop stale .zs files
"""
import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import zipfile

REPO_META_DEFAULTS = {
    "name": "zs-extension (official)",
    "website": "https://github.com/devfahim00/zs-extension",
    "description": "Official ZeroStream extensions - Rust-powered providers for the ZeroStream app",
}
REQUIRED_ABI = 1


def run(cmd, **kw):
    print("+", " ".join(cmd))
    return subprocess.run(cmd, check=True, **kw)


def cargo_lib_name(crate_dir: str) -> str:
    """Extracts [lib] name = "..." from Cargo.toml (defaults to package name)."""
    text = open(os.path.join(crate_dir, "Cargo.toml"), encoding="utf-8").read()
    match = re.search(r"\[lib\][^\[]*?name\s*=\s*\"([A-Za-z0-9_]+)\"", text, re.S)
    if match:
        return match.group(1)
    pkg = re.search(r"^name\s*=\s*\"([^\"]+)\"", text, re.M)
    return pkg.group(1) if pkg else ""


def build_crate(crate_dir: str) -> str:
    """cargo build --release; returns the path of the produced .so."""
    run(["cargo", "build", "--release", "--target", "aarch64-linux-android",
         "--manifest-path", os.path.join(crate_dir, "Cargo.toml")])
    lib = cargo_lib_name(crate_dir)
    if not lib:
        raise SystemExit(f"cannot determine [lib] name for {crate_dir}")
    so = os.path.join(crate_dir, "target", "aarch64-linux-android", "release",
                      f"lib{lib}.so")
    if not os.path.exists(so):
        raise SystemExit(f"built library missing: {so}")
    return so


def package(crate_dir: str, so_path: str, out_dir: str, icon_dir: str) -> dict:
    """Zips manifest + icon + .so into <id>-<version>.zs; returns repo entry."""
    manifest_bytes = open(os.path.join(crate_dir, "manifest.json"), "rb").read()
    manifest = json.loads(manifest_bytes)
    ext_id = manifest["id"]
    version = manifest["version"]
    if int(manifest.get("abiVersion", REQUIRED_ABI)) != REQUIRED_ABI:
        raise SystemExit(f"{ext_id}: unsupported abiVersion")

    os.makedirs(out_dir, exist_ok=True)
    os.makedirs(icon_dir, exist_ok=True)
    out_path = os.path.join(out_dir, f"{ext_id}-{version}.zs")
    icon_crate = os.path.join(crate_dir, "icon.png")
    if os.path.exists(icon_crate):
        shutil.copyfile(icon_crate, os.path.join(icon_dir, f"{ext_id}.png"))

    with zipfile.ZipFile(out_path, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("manifest.json", manifest_bytes)
        if os.path.exists(icon_crate):
            z.write(icon_crate, "icon.png")
        z.write(so_path, f"libs/arm64-v8a/{os.path.basename(so_path)}")

    blob = open(out_path, "rb").read()
    print(f"  packaged {out_path} ({len(blob)} bytes)")
    return {
        "id": ext_id,
        "name": manifest.get("name", ext_id),
        "version": version,
        "language": manifest.get("language", "en"),
        "description": manifest.get("description", ""),
        "file": f"extensions/{os.path.basename(out_path)}",
        "size": len(blob),
        "sha256": hashlib.sha256(blob).hexdigest(),
        "icon": f"icons/{ext_id}.png" if os.path.exists(icon_crate) else None,
    }


def load_meta(repo_json: str, meta_file: str) -> dict:
    meta = dict(REPO_META_DEFAULTS)
    if repo_json and os.path.exists(repo_json):
        old = json.load(open(repo_json, encoding="utf-8"))
        for key in ("name", "website", "description"):
            if old.get(key):
                meta[key] = old[key]
    if meta_file and os.path.exists(meta_file):
        extra = json.load(open(meta_file, encoding="utf-8"))
        meta.update({k: v for k, v in extra.items() if v})
    return meta


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--src", default="src", help="directory holding extension crates")
    ap.add_argument("--out", default="extensions", help="output directory for .zs files")
    ap.add_argument("--icons", default="icons", help="icon output directory")
    ap.add_argument("--repo", default="repo.json", help="repo.json path to regenerate")
    ap.add_argument("--meta", default=None, help="JSON with name/website/description overrides")
    ap.add_argument("--only", default=None, help="build a single crate by id")
    ap.add_argument("--prune", action="store_true",
                    help="delete .zs files whose <id>-<version> is not current")
    args = ap.parse_args()

    crates = []
    if os.path.isdir(args.src):
        for name in sorted(os.listdir(args.src)):
            crate = os.path.join(args.src, name)
            if os.path.isfile(os.path.join(crate, "manifest.json")) and \
               os.path.isfile(os.path.join(crate, "Cargo.toml")):
                crates.append(crate)
    if args.only:
        crates = [c for c in crates if os.path.basename(c) == args.only]
    if not crates:
        raise SystemExit("no extension crates found")

    entries = []
    for crate in crates:
        print(f"==> building {os.path.basename(crate)}")
        so = build_crate(crate)
        entries.append(package(crate, so, args.out, args.icons))

    entries.sort(key=lambda e: e["name"].lower())
    meta = load_meta(args.repo, args.meta)
    index = {"name": meta["name"], "website": meta["website"],
             "description": meta["description"], "extensions": entries}
    with open(args.repo, "w", encoding="utf-8") as f:
        json.dump(index, f, indent=2, ensure_ascii=False)
        f.write("\n")
    print(f"==> wrote {args.repo} ({len(entries)} extension(s))")

    if args.prune:
        current = {e["file"].split("/")[-1] for e in entries}
        for fname in os.listdir(args.out):
            if fname.endswith(".zs") and fname not in current:
                os.remove(os.path.join(args.out, fname))
                print(f"  pruned {fname}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
