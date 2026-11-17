import importlib.util
import plistlib
from pathlib import Path
import struct
import sys
import unittest
from unittest.mock import patch
import zlib

spec = importlib.util.spec_from_file_location("macos_build", Path(__file__).with_name("build-macos.py"))
builder = importlib.util.module_from_spec(spec)
spec.loader.exec_module(builder)


class MacPackageTests(unittest.TestCase):
    def test_every_packaged_icon_is_a_valid_rgba_png(self):
        for side in (16, 32, 64, 128, 256, 512, 1024):
            with self.subTest(side=side):
                png = builder.icon_png(side)
                self.assertEqual(png[:8], b"\x89PNG\r\n\x1a\n")
                offset, compressed = 8, bytearray()
                while offset < len(png):
                    length = struct.unpack_from(">I", png, offset)[0]
                    kind = png[offset + 4:offset + 8]
                    data = png[offset + 8:offset + 8 + length]
                    crc = struct.unpack_from(">I", png, offset + 8 + length)[0]
                    self.assertEqual(crc, zlib.crc32(kind + data))
                    if kind == b"IHDR":
                        self.assertEqual(struct.unpack(">IIBBBBB", data), (side, side, 8, 6, 0, 0, 0))
                    elif kind == b"IDAT":
                        compressed.extend(data)
                    offset += length + 12
                rows = zlib.decompress(compressed)
                self.assertEqual(len(rows), side * (side * 4 + 1))
                self.assertTrue(compressed)

    def test_bundle_metadata_round_trips_and_identifies_the_executable(self):
        info = plistlib.loads(plistlib.dumps(builder.bundle_info("1.2.3")))
        self.assertEqual(info["CFBundleExecutable"], "BoringTorrent")
        self.assertEqual(info["CFBundleVersion"], "1.2.3")
        self.assertEqual(info["LSMinimumSystemVersion"], "11.0")
        self.assertTrue(info["NSHighResolutionCapable"])
        # Opening documents/URLs from Finder needs event handling, which is not implemented yet.
        self.assertNotIn("CFBundleDocumentTypes", info)
        self.assertNotIn("CFBundleURLTypes", info)

    def test_non_mac_host_fails_before_running_build_commands(self):
        with patch.object(sys, "platform", "win32"), patch.object(builder, "run") as run:
            with self.assertRaisesRegex(SystemExit, "Run this script on macOS"):
                builder.build("universal")
            run.assert_not_called()

    def test_missing_mac_tool_fails_before_building(self):
        with patch.object(sys, "platform", "darwin"), patch.object(builder.shutil, "which", return_value=None), patch.object(builder, "run") as run:
            with self.assertRaisesRegex(SystemExit, "Missing required tool"):
                builder.build("universal")
            run.assert_not_called()


if __name__ == "__main__":
    unittest.main()
