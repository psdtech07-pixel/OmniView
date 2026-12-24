# OmniView — Technology Stack

**Status:** Active baseline (GPUI + Rust, verified on CachyOS Linux `x86_64`, `rustc 1.100.1`).

| Layer | Technology | Status | Notes |
|---|---|---|---|
| Desktop UI | `gpui = "=0.3.0"`, `gpui_platform = "=0.3.0"` | Pinned & built | Apache-2.0; Wayland/X11 + `wgpu` 31.0.1 + `accesskit_unix`. |
| Language & Build | Rust stable (Edition 2024), Cargo workspace | Active | `unsafe_code = "deny"`, `clippy -D warnings`. |
| Core Errors / Logs | `thiserror = "2.0.21"`, `anyhow = "1.0.104"`, `tracing = "0.1.44"` | Active | Privacy-safe path & secret redaction. |
| Persistence | `rusqlite = "0.43.0"` (system `sqlite3`), `serde`/`serde_json = "1.0.157"` | Active | Atomic session JSON + SQLite history. |
| Markdown | `pulldown-cmark = "0.13.6"` (`default-features = false`) | Active | Pure Rust, CommonMark + GFM. |
| Syntax Highlight | `syntect = "5.3.0"` (`default-fancy`) | Active | Pure Rust (no Oniguruma C lib). |
| Structured Data | `serde_json = "1.0.157"`, `yaml-rust = "0.4.5"`, `toml`, `quick-xml` | Active / Phase C | All already present in `Cargo.lock`. |
| PDF Engine | `pdfium-render = "=0.9.8"` + pinned `libpdfium` binary | Active (Phase D) | Late-bound non-V8 `chromium/8218`; dedicated worker thread. |
| DOCX & ODT Original Renderer | `tools/wordcraft-bridge` (`wordcraft-docx` + `wordcraft-pdf` @ `c2505f8`, `craft-odf` @ `c09cc99`) | Active (Phase H) | Isolated pure-Rust helper binary (`MIT OR Apache-2.0`, `forbid(unsafe_code)`); outputs cached PDF for PDFium viewer; only `krilla` patch inside helper workspace. |
| PPTX Original Renderer | `tools/deckcraft-bridge` (`deckcraft-pptx` + `deckcraft-pdf` @ `e26adcac`, `craft-libs` @ `c7f3ca30`) | Active (merged into `feat/phase-i-ebooks-html`) | Isolated pure-Rust helper binary (`MIT OR Apache-2.0`, `forbid(unsafe_code)`); outputs cached 200-DPI PDF + text layer for PDFium viewer. **ODP is not supported upstream yet.** |
| Spreadsheets | Pure-safe-Rust `flate2` + `quick-xml` (`crates/formats/spreadsheet`) | Active (Phase G) | Read-only cached values + formula strings (no recalc); CSV/TSV export. |
| Archives / Images | Pure-safe-Rust `flate2` + `image = "0.25.10"` | Active (Phases F–I) | Wrapped with `document-security` limits. |
| Future Android | Kotlin + Jetpack Compose + Rust core FFI | Deferred (Phase J+) | Separate native mobile UI; not GPUI. |

## Host Prerequisites Verified (Linux)
Wayland, XCB/X11, `xkbcommon`, Vulkan Loader, Fontconfig, FreeType2, HarfBuzz, OpenSSL, SQLite3, zstd, D-Bus, GTK4/AT-SPI. Local non-V8 `libpdfium.so` (`chromium/8218`, SHA-256 `b65f72ac...e98aaa`) is placed at `vendor/pdfium/lib/libpdfium.so` (gitignored).
