#!/usr/bin/env python3
"""Export the approved snail artwork for the UI and native app packages.

Run only when artwork changes: python scripts/prepare-branding.py (requires Pillow).
Normal Rust/macOS builds consume the committed exports and do not need Pillow.
"""

from pathlib import Path
import struct

from PIL import Image

ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "desktop" / "assets" / "branding"
SIZES = (16, 20, 24, 32, 40, 48, 64, 128, 256, 512, 1024)


def trim(image):
    # Ignore almost invisible edge noise when measuring the artwork bounds.
    bounds = image.getchannel("A").point(lambda alpha: 255 if alpha > 12 else 0).getbbox()
    if bounds is None:
        raise ValueError("Artwork is empty")
    return image.crop(bounds)


def windows_resource(*icons):
    """Encode ICON/GROUP_ICON records so GNU builds need no C preprocessor.

    Format: https://learn.microsoft.com/windows/win32/menurc/resourceheader
    """
    def record(kind, identifier, data, flags=0x1010):
        header = struct.pack(
            "<IIHHHHIHHII", len(data), 32, 0xFFFF, kind, 0xFFFF, identifier,
            0, flags, 0x0409 if kind else 0, 0, 0,
        )
        return header + data + bytes((-len(data)) % 4)

    result = bytearray(record(0, 0, b"", flags=0))
    image_id = 0
    for group_id, ico in enumerate(icons, start=1):
        count = struct.unpack_from("<H", ico, 4)[0]
        group = bytearray(ico[:6])
        for index in range(count):
            image_id += 1
            entry = 6 + index * 16
            length, offset = struct.unpack_from("<II", ico, entry + 8)
            result.extend(record(3, image_id, ico[offset:offset + length]))
            planes = struct.unpack_from("<H", ico, entry + 4)[0] or 1
            group.extend(ico[entry:entry + 4] + struct.pack("<H", planes))
            group.extend(ico[entry + 6:entry + 12] + struct.pack("<H", image_id))
        result.extend(record(14, group_id, group))
    return result


def export_icons(source, folder, filename):
    icon = trim(Image.open(ASSETS / "source" / source).convert("RGBA"))
    icons = ASSETS / folder
    icons.mkdir(exist_ok=True)
    for side in SIZES:
        mark = icon.copy()
        mark.thumbnail((round(side * 0.90), round(side * 0.90)), Image.Resampling.LANCZOS)
        canvas = Image.new("RGBA", (side, side))
        canvas.alpha_composite(mark, ((side - mark.width) // 2, (side - mark.height) // 2))
        canvas.save(icons / f"icon-{side}.png", optimize=True)
    Image.open(icons / "icon-256.png").save(
        ASSETS / filename,
        sizes=[(side, side) for side in SIZES if side <= 256],
        append_images=[Image.open(icons / f"icon-{side}.png") for side in SIZES if side < 256],
    )


def main():
    export_icons("snail-icon-blue.png", "icons", "boringTorrent.ico")
    export_icons("torrent-document.png", "document-icons", "torrent-document.ico")
    (ASSETS / "boringTorrent.res").write_bytes(windows_resource(
        (ASSETS / "boringTorrent.ico").read_bytes(),
        (ASSETS / "torrent-document.ico").read_bytes(),
    ))

    logo = trim(Image.open(ASSETS / "source" / "snail-logo-blue.png").convert("RGBA"))
    dark = logo.copy()
    # Only the neutral, near-black wordmark changes; preserve the blue snail.
    dark.putdata([
        (241, 242, 245, a) if max(r, g, b) < 100 and max(r, g, b) - min(r, g, b) < 20
        else (r, g, b, a)
        for r, g, b, a in logo.get_flattened_data()
    ])
    for name, artwork in (("logo-light.png", logo), ("logo-dark.png", dark)):
        artwork.thumbnail((1200, 400), Image.Resampling.LANCZOS)
        artwork.save(ASSETS / name, optimize=True)


if __name__ == "__main__":
    main()
