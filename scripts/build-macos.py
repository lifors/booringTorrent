#!/usr/bin/env python3
"""Build a self-contained macOS app and DMG using Rust and Apple's command-line tools."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
TARGETS = {"arm64": "aarch64-apple-darwin", "x86_64": "x86_64-apple-darwin"}
MINIMUM_OS = "11.0"


def run(*args, **kwargs):
    print("+", " ".join(map(str, args)), flush=True)
    return subprocess.run(list(map(str, args)), check=True, cwd=ROOT, **kwargs)


def icon_png(side):
    """Use the approved snail exports shared with the desktop window and Windows ICO."""
    return (ROOT / "desktop" / "assets" / "branding" / "icons" / f"icon-{side}.png").read_bytes()


def bundle_info(version):
    return {
        "CFBundleName": "BoringTorrent",
        "CFBundleDisplayName": "boringTorrent",
        "CFBundleExecutable": "BoringTorrent",
        "CFBundleIdentifier": "app.boringtorrent.desktop",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": version,
        "CFBundleVersion": version,
        "CFBundleIconFile": "BoringTorrent.icns",
        "CFBundleDevelopmentRegion": "ru",
        "CFBundleLocalizations": ["ru"],
        "LSMinimumSystemVersion": MINIMUM_OS,
        "LSApplicationCategoryType": "public.app-category.utilities",
        "NSHighResolutionCapable": True,
        "NSSupportsAutomaticGraphicsSwitching": True,
    }


def build(arch):
    if sys.platform != "darwin":
        raise SystemExit("Run this script on macOS with Xcode Command Line Tools and Rust installed.")
    for tool in ("cargo", "rustup", "xcrun", "iconutil", "codesign", "hdiutil", "ditto"):
        if not shutil.which(tool):
            raise SystemExit(f"Missing required tool: {tool}")
    run("xcrun", "--find", "clang")
    metadata = json.loads(run("cargo", "metadata", "--locked", "--no-deps", "--format-version", "1", capture_output=True, text=True).stdout)
    version = next(p["version"] for p in metadata["packages"] if p["name"] == "torrent-desktop")
    target_dir = Path(metadata["target_directory"])
    architectures = list(TARGETS) if arch == "universal" else [arch]
    env = dict(os.environ, MACOSX_DEPLOYMENT_TARGET=MINIMUM_OS)
    binaries = []
    for architecture in architectures:
        target = TARGETS[architecture]
        run("rustup", "target", "add", target)
        run("cargo", "build", "--locked", "--release", "--package", "torrent-desktop", "--target", target, env=env)
        binaries.append(target_dir / target / "release" / "BoringTorrent")

    dist = ROOT / "dist" / "macos"
    dist.mkdir(parents=True, exist_ok=True)
    # A unique output directory preserves previous builds and avoids destructive cleanup.
    output = Path(tempfile.mkdtemp(prefix=f"BoringTorrent-{version}-{arch}-", dir=dist))
    app = output / "BoringTorrent.app"
    executable = app / "Contents" / "MacOS" / "BoringTorrent"
    resources = app / "Contents" / "Resources"
    executable.parent.mkdir(parents=True)
    resources.mkdir()
    if len(binaries) == 1:
        shutil.copy2(binaries[0], executable)
    else:
        run("xcrun", "lipo", "-create", *binaries, "-output", executable)
    executable.chmod(0o755)
    run("xcrun", "lipo", executable, "-verify_arch", *architectures)
    with (app / "Contents" / "Info.plist").open("wb") as file:
        plistlib.dump(bundle_info(version), file)
    (app / "Contents" / "PkgInfo").write_bytes(b"APPL????")

    with tempfile.TemporaryDirectory(prefix="boringtorrent-icon-") as temp:
        iconset = Path(temp) / "BoringTorrent.iconset"
        iconset.mkdir()
        for size in (16, 32, 128, 256, 512):
            for scale in (1, 2):
                suffix = "@2x" if scale == 2 else ""
                (iconset / f"icon_{size}x{size}{suffix}.png").write_bytes(icon_png(size * scale))
        run("iconutil", "-c", "icns", iconset, "-o", resources / "BoringTorrent.icns")
    # Ad-hoc signing is required for local Apple Silicon builds, but is not Developer ID signing.
    run("codesign", "--force", "--sign", "-", app)
    run("codesign", "--verify", "--deep", "--strict", "--verbose=2", app)
    run("plutil", "-lint", app / "Contents" / "Info.plist")

    archive = output / f"BoringTorrent-{version}-{arch}.zip"
    run("ditto", "-c", "-k", "--sequesterRsrc", "--keepParent", app, archive)
    dmg = output / f"BoringTorrent-{version}-{arch}.dmg"
    with tempfile.TemporaryDirectory(prefix="boringtorrent-dmg-") as temp:
        stage = Path(temp)
        run("ditto", app, stage / app.name)
        (stage / "Applications").symlink_to("/Applications")
        run("hdiutil", "create", "-volname", "BoringTorrent", "-srcfolder", stage, "-format", "UDZO", dmg)
    run("hdiutil", "verify", dmg)
    checksums = "".join(f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {path.name}\n" for path in (archive, dmg))
    (output / "SHA256SUMS.txt").write_text(checksums, encoding="utf-8")
    print(f"\nCreated: {output}\nLocal build: ad-hoc signed, not notarized by Apple.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--arch", choices=["universal", *TARGETS], default="universal")
    arguments = parser.parse_args()
    try:
        build(arguments.arch)
    except subprocess.CalledProcessError as error:
        raise SystemExit(error.returncode) from error
