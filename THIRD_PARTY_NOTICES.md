# Third-party notices

## PDFium

- `src-tauri/pdfium/bin/pdfium.dll` is built from PDFium, obtained from
  <https://github.com/bblanchon/pdfium-binaries>.
- Version: 161.0.8206.0
- License: BSD-3-Clause, see `src-tauri/pdfium/LICENSE`.

## Windows printing

Printing is implemented in-process with the Win32 GDI and print spooler APIs
(`CreateDCW`, `StartDocW`, `StretchDIBits`, `EndDoc`, …) through the official
[`windows`](https://crates.io/crates/windows) crate. No third-party print engine or helper
executable is bundled or launched.

## Other Rust dependencies

License information for all Rust dependencies is available in their respective crate manifests and
on <https://crates.io>.
