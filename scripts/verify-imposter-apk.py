#!/usr/bin/env python3
"""Verify the immutable release inputs and the packaged Imposter probe."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import zipfile

APP_ID = "dev.holochain.imposter.mobile"
GAMEPLAY_COMMIT = "8dc851efeaefe6103b6aa256749bc1aa96b48730"
GAME_ASSETS = ("deployment.json", "imposter-browser-poc.happ")
MACHINES = {"x86_64": 62, "arm64-v8a": 183}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def verify_release(release, manifest_sha256):
    raw_manifest = (release / "release-manifest.json").read_bytes()
    require(digest(raw_manifest) == manifest_sha256, "Release manifest checksum differs")
    manifest = json.loads(raw_manifest)
    require(manifest["release_commit"] == GAMEPLAY_COMMIT, "Unexpected gameplay revision")
    assets = {name: (release / "frontend" / name).read_bytes() for name in GAME_ASSETS}
    for name, data in assets.items():
        require(
            digest(data) == manifest["artifacts"]["frontend/" + name],
            f"Release checksum differs for {name}",
        )
    deployment = json.loads(assets["deployment.json"])
    require(
        deployment["happ_bundle_sha256"] == digest(assets["imposter-browser-poc.happ"]),
        "hApp differs from the deployment manifest",
    )
    for key, value in deployment.items():
        require(manifest["game"].get(key) == value, f"Deployment differs for {key}")
    return assets


def verify_elf(data, abi):
    require(data[:7] == b"\x7fELF\x02\x01\x01", f"Expected a little-endian 64-bit ELF for {abi}")
    require(struct.unpack_from("<H", data, 18)[0] == MACHINES[abi], f"Wrong ELF machine for {abi}")
    ph_offset = struct.unpack_from("<Q", data, 32)[0]
    ph_size, ph_count = struct.unpack_from("<HH", data, 54)
    require(ph_size == 56 and ph_offset + ph_size * ph_count <= len(data), "Invalid ELF program headers")
    load_segments = 0
    for index in range(ph_count):
        ph = ph_offset + index * ph_size
        if struct.unpack_from("<I", data, ph)[0] != 1:
            continue
        load_segments += 1
        offset, address = struct.unpack_from("<QQ", data, ph + 8)
        alignment = struct.unpack_from("<Q", data, ph + 48)[0]
        require(alignment >= 16384 and offset % 16384 == address % 16384, f"Bad ELF LOAD alignment for {abi}")
    require(load_segments > 0, f"Missing ELF LOAD segments for {abi}")


def verify_apk(apk, assets, abis):
    require(abis and len(set(abis)) == len(abis) and set(abis) <= MACHINES.keys(), "Unexpected ABI list")
    with zipfile.ZipFile(apk) as archive:
        names = archive.namelist()
        require(len(set(names)) == len(names), "Duplicate APK entry")
        for name, data in assets.items():
            require(archive.read("assets/" + name) == data, f"Packaged asset differs for {name}")
        libraries = {f"lib/{abi}/libimposter_android_native.so": abi for abi in abis}
        require({name for name in names if name.startswith("lib/")} == libraries.keys(), "Unexpected JNI inventory")
        for name, abi in libraries.items():
            require(archive.getinfo(name).compress_type == zipfile.ZIP_STORED, f"Compressed JNI library for {abi}")
            verify_elf(archive.read(name), abi)
    sdk = Path(os.environ["ANDROID_HOME"]) / "build-tools" / "35.0.0"
    subprocess.run([sdk / "zipalign", "-c", "-P", "16", "4", apk], check=True)
    badging = subprocess.check_output([sdk / "aapt", "dump", "badging", apk], text=True)
    require(f"package: name='{APP_ID}'" in badging, "Unexpected application ID")
    require(f"launchable-activity: name='{APP_ID}.MainActivity'" in badging, "Unexpected launcher")
    subprocess.run([sdk / "apksigner", "verify", apk], check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release", type=Path, required=True)
    parser.add_argument("--manifest-sha256", required=True)
    parser.add_argument("--apk", type=Path)
    parser.add_argument("--abis", default="x86_64")
    args = parser.parse_args()
    try:
        assets = verify_release(args.release, args.manifest_sha256)
        if args.apk:
            verify_apk(args.apk, assets, args.abis.split(","))
    except (OSError, KeyError, ValueError, zipfile.BadZipFile, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Verification failed: {error}\n")
    print("Verified Imposter probe APK" if args.apk else "Verified pinned Imposter release inputs")


if __name__ == "__main__":
    main()
