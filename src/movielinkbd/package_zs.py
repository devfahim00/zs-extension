#!/usr/bin/env python3
"""Packages the MovieLinkBD extension into ../extensions/movielinkbd-<version>.zs."""
import hashlib
import json
import os
import sys
import zipfile

ROOT = os.path.dirname(os.path.abspath(__file__))
TARGET_SO = os.path.join(
    ROOT, "target", "aarch64-linux-android", "release", "libext_movielinkbd.so"
)
OUT_DIR = os.path.normpath(os.path.join(ROOT, "..", "..", "extensions"))


def main() -> int:
    if not os.path.exists(TARGET_SO):
        print("libext_movielinkbd.so not found. Build first:")
        print("  cargo build --release --target aarch64-linux-android")
        return 1

    with open(os.path.join(ROOT, "manifest.json"), "rb") as f:
        manifest_bytes = f.read()
    manifest = json.loads(manifest_bytes)

    icon_path = os.path.join(ROOT, "..", "..", "icons", "movielinkbd.png")
    os.makedirs(OUT_DIR, exist_ok=True)
    out_path = os.path.join(
        OUT_DIR, f"movielinkbd-{manifest['version']}.zs"
    )

    with zipfile.ZipFile(out_path, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("manifest.json", manifest_bytes)
        if os.path.exists(icon_path):
            z.write(icon_path, "icon.png")
        z.write(TARGET_SO, "libs/arm64-v8a/libext_movielinkbd.so")

    with open(out_path, "rb") as f:
        blob = f.read()

    print("Wrote  :", out_path)
    print("Size   :", os.path.getsize(out_path), "bytes")
    print("SHA-256:", hashlib.sha256(blob).hexdigest())
    return 0


if __name__ == "__main__":
    sys.exit(main())
