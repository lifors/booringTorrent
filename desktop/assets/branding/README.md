# boringTorrent branding

The approved sleepy snail and wordmark were generated with imagegen. Original
transparent artwork is preserved in `source/`. Other explored concepts are not
part of the application.

Current exports use `source/snail-icon-blue.png` and `source/snail-logo-blue.png`,
recolored with the built-in imagegen tool toward the UI accent `#0070F5`.
The earlier teal source files are retained as originals.

`python scripts/prepare-branding.py` (Pillow required) crops transparent margins,
exports PNG icons at native sizes, a multi-resolution Windows ICO and RES, and makes
light/dark wordmarks. It does not redraw the snail. Run it from the repository
root after replacing source artwork. Generated files are committed so ordinary
Rust and macOS packaging builds do not require an image toolchain.

The UI embeds PNGs; the window/taskbar/tray share the snail icon. Windows embeds
the ICO as executable resource 1. macOS packaging uses the same PNG size set to
build its ICNS. Black/white wordmarks are for light/dark UI surfaces respectively.
The RES contains the same ICO image records for GNU builds without a C preprocessor;
MSVC builds compile `windows.rc` using the Windows SDK resource compiler.

Resource 1 is the application snail; resource 2 is the `.torrent` document icon
(white paper with the blue snail). `source/torrent-document.png` is the imagegen
master for `document-icons/` and `torrent-document.ico`. Windows file registration
uses resource ID -2 while the application's identity continues to use -1.
