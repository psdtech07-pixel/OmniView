# Formats: Images & Comics

**Status:** **Implemented & tested (Phase F)** (`crates/formats/media` + `apps/desktop/src/views/media.rs`).

## Images (`ImageDocument` / `ImageFormatFactory`)
- Supported raster formats: **PNG, JPEG, WebP, GIF, TIFF, BMP** via `image = "0.25.10"` (pure Rust decoders already locked in `Cargo.lock`).
- Enforces `SecurityLimits::max_image_pixels` **before** full pixel allocation via `into_dimensions()`.
- Converts decoded frames in-place to native **BGRA** for GPUI's `RenderImage`.
- Viewer controls: `Fit` / `1:1` actual size, zoom `10%–800%`, lossless `90°` rotate (`↺` / `↻` cached per angle), scrollable pan canvas, fullscreen (`F11`), and dimensions/format/size metadata in `Ctrl+I`.
- Note: SVG is not rasterized here (XML inspection works today; offline SVG rendering belongs with Phase I offline HTML/SVG).

## Comics (`ComicArchive` / `ComicFormatFactory`)
- **CBZ (ZIP):** pure-safe-Rust central-directory reader (`STORE` + `DEFLATE` via `flate2` `rust_backend`, zero new dependencies).
  - Enforces `validate_archive_entry_path()` (Zip Slip protection), `validate_decompression_limits()` (entry count, per-entry size, total unpacked size, 100:1 compression ratio bomb guard), and `max_image_pixels`.
  - Natural alphanumeric page sorting (`page_2.png` before `page_10.png`); skips `__MACOSX/` and dotfiles.
  - Lazy page decoding backed by a bounded `64 MiB` `LruByteCache`, plus lazy `Pages` sidebar thumbnails.
  - Reading controls: `Single`, `Scroll` (continuous), and `Spread` (two-page) layouts, `RTL` manga toggle, `◀ 1 / N ▶` + arrow/`PageUp`/`PageDown`/`Home`/`End`/`Space` navigation, zoom/fit, rotate, and SQLite reading-position restore.
- **CBR (RAR):** detects `Rar!\x1a\x07` magic bytes and returns a clear `UnsupportedFormat` error explaining that proprietary RAR isn't bundled offline (convert to `.cbz`).

## Tests
- `crates/formats/media/src/lib.rs` (4 unit tests): BGRA decode & 90° rotation, pixel-bomb limit rejection, natural page sorting, CBZ `STORE`+`DEFLATE` decoding & thumbnails + Zip-Slip rejection + CBR magic rejection.
