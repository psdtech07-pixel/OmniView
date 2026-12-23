# OmniView — Dependencies & Licensing Inventory

Policy: Prefer permissive licenses (`MIT`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`). GPL/AGPL requires explicit approval. Pin exact versions for GPUI and native binaries.

## Active Dependencies (in `Cargo.toml` / `Cargo.lock`)
| Crate | Version | License | Native Deps | Used In |
|---|---|---|---|---|
| `gpui` / `gpui_platform` | `=0.3.0` | Apache-2.0 | Wayland/X11, `xkbcommon`, Vulkan/EGL, Fontconfig/FreeType/HarfBuzz | `apps/desktop` only |
| `thiserror` | `2.0.21` | MIT / Apache-2.0 | Pure Rust | Library crates |
| `anyhow` | `1.0.104` | MIT / Apache-2.0 | Pure Rust | `apps/desktop` |
| `tracing` | `0.1.44` | MIT | Pure Rust | Core / desktop |
| `dirs` | `6.0.0` | MIT / Apache-2.0 | Pure Rust | `platform` |
| `rusqlite` | `0.43.0` | MIT | System `sqlite3` | `document-session` |
| `serde` / `serde_json` | `1.0.230` / `1.0.157` | MIT / Apache-2.0 | Pure Rust | Session / structured-data |
| `pulldown-cmark` | `0.13.6` | MIT | Pure Rust | `formats/markdown` |
| `syntect` | `5.3.0` (`default-fancy`) | MIT | Pure Rust | `formats/markdown`, editor |
| `yaml-rust` | `0.4.5` | MIT / Apache-2.0 | Pure Rust | `formats/structured-data` (Phase C) |
| `pdfium-render` | `=0.9.8` | MIT / Apache-2.0 | Late-bound `libpdfium.so` (`chromium/8218`, non-V8, SHA-256 `b65f72ac...e98aaa`, BSD-style) | `formats/pdf` (Phase D1) |
| `zeroize` | `1.9.2` | MIT / Apache-2.0 | Pure Rust | `formats/pdf`, `apps/desktop` (passwords) |
| `image` | `0.25.10` (`bmp`, `gif`, `jpeg`, `png`, `tiff`, `webp`) | MIT / Apache-2.0 | Pure Rust | `formats/media`, `apps/desktop` |
| `flate2` | `1.1.11` (`rust_backend`) | MIT / Apache-2.0 | Pure Rust | `formats/media`, `formats/spreadsheet` |
| `quick-xml` | `0.42.0` | MIT | Pure Rust | `formats/structured-data`, `formats/spreadsheet` |

## Candidate Dependencies (Not Yet Added)
- **Spreadsheets:** `calamine` (MIT, read-only).
- **Optional external conversion:** system `libreoffice` (`soffice`, MPL-2.0, never bundled).

## Superseded
Qt 6 / QML, `poppler-qt6` (GPL), C `md4c` — superseded per `ADR-0001`.
