# OmniView — Dependencies & Licensing Inventory

Policy: Prefer permissive licenses (`MIT`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`). GPL/AGPL requires explicit approval. Pin exact versions for GPUI and native binaries.

## Project License

OmniView is dual-licensed under **`MIT OR Apache-2.0`** ([LICENSE-MIT](../LICENSE-MIT), [LICENSE-APACHE](../LICENSE-APACHE)), matching the Rust ecosystem, `wordcraft-bridge`, `deckcraft-bridge`, and all active workspace dependencies listed below.

## Active Workspace Dependencies (in `Cargo.toml` / `Cargo.lock`)

| Crate | Version | License | Native Deps | Used In |
|---|---|---|---|---|
| `gpui` / `gpui_platform` | `=0.3.0` | Apache-2.0 | Wayland/X11, `xkbcommon`, Vulkan/EGL, Fontconfig/FreeType/HarfBuzz | `apps/desktop` only |
| `thiserror` | `2.0.21` | MIT / Apache-2.0 | Pure Rust | Library crates |
| `anyhow` | `1.0.104` | MIT / Apache-2.0 | Pure Rust | `apps/desktop` |
| `tracing` | `0.1.44` | MIT | Pure Rust | Core / session / desktop |
| `dirs` | `6.0.0` | MIT / Apache-2.0 | Pure Rust | `platform` |
| `rusqlite` | `0.43.0` | MIT | System `sqlite3` | `document-session` |
| `serde` / `serde_json` | `1.0.230` / `1.0.157` | MIT / Apache-2.0 | Pure Rust | `document-session`, `formats/structured-data` |
| `pulldown-cmark` | `0.13.6` | MIT | Pure Rust | `formats/markdown` |
| `syntect` | `5.3.0` (`default-fancy`) | MIT | Pure Rust | `formats/markdown` |
| `yaml-rust` | `0.4.5` | MIT / Apache-2.0 | Pure Rust | `formats/structured-data` |
| `toml` | `1.2.3` | MIT / Apache-2.0 | Pure Rust | `formats/structured-data` |
| `quick-xml` | `0.42.0` | MIT | Pure Rust | `formats/structured-data`, `formats/spreadsheet`, `formats/office`, `formats/ebook` |
| `flate2` | `1.1.11` (`rust_backend`) | MIT / Apache-2.0 | Pure Rust | `formats/media`, `formats/spreadsheet`, `formats/office`, `formats/ebook` |
| `image` | `0.25.10` (`bmp`, `gif`, `jpeg`, `png`, `tiff`, `webp`) | MIT / Apache-2.0 | Pure Rust | `formats/media`, `apps/desktop` |
| `pdfium-render` | `=0.9.8` | MIT / Apache-2.0 | Late-bound `libpdfium.so` (`chromium/8218`, non-V8, SHA-256 `b65f72ac27330bd778f737aa7f2db92d1749c67cda8e19a179d1328464e98aaa`, BSD-style) | `formats/pdf` |
| `zeroize` | `1.9.2` | MIT / Apache-2.0 | Pure Rust | `formats/pdf`, `apps/desktop` |

## Isolated Conversion Helper Workspaces (`tools/`)

Kept in separate Cargo workspaces and lockfiles so upstream `krilla` patches do not enter the main workspace:

| Helper | Pinned Upstream Dependencies | License | Notes |
|---|---|---|---|
| `tools/wordcraft-bridge` | `wordcraft-doc`, `wordcraft-docx`, `wordcraft-pdf` (`storytold/wordcraft@c2505f8a`), `craft-odf` + patched `krilla` (`storytold/craft-libs@c09cc994`) | MIT / Apache-2.0 | DOCX & ODT → PDF, `#![forbid(unsafe_code)]`, optional at runtime |
| `tools/deckcraft-bridge` | `deckcraft-pptx`, `deckcraft-pdf` (`storytold/deckcraft@e26adcac`), patched `krilla` (`storytold/craft-libs@c7f3ca30`) | MIT / Apache-2.0 | PPTX → PDF (ODP unsupported upstream), optional at runtime |

## Optional External Tools (Not Bundled)

- System `libreoffice` (`soffice`, MPL-2.0) — optional future conversion backend candidate, never bundled or required.

## Superseded

Qt 6 / QML, `poppler-qt6` (GPL), C `md4c` — superseded per [ADR-0001](decisions/ADR-0001-DESKTOP-TECHNOLOGY.md).
