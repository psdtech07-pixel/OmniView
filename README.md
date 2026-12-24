<p align="center">
  <img src="assets/branding/omniview-512.png" alt="OmniView logo" width="96" />
</p>

# OmniView

**A lightweight, offline-first, cross-platform document viewer and local workspace built with Rust and GPUI.**

OmniView combines the visual calm of [GNOME Papers](https://gitlab.gnome.org/GNOME/papers) with the multi-document workflow and power of [KDE Okular](https://invent.kde.org/graphics/okular) — without telemetry, accounts, cloud dependencies, or an embedded WebView.

> **Status:** Alpha (`0.1.0-alpha.0`, Linux primary platform). Phases A–I are implemented with `unsafe_code = "deny"` and strict CI gates. Windows, macOS, and a separate native Android app (Kotlin + Jetpack Compose) are planned after Linux stabilization.

---

## Project Goals & Philosophy

- **Reading comes first:** calm paper-on-desk typography, minimal chrome, contextual toolbars, and light/dark themes.
- **Offline-first & private by default:** zero accounts, zero telemetry, zero automatic remote requests. Remote images, scripts, macros, PDF JS, and unsafe URI schemes are blocked.
- **Untrusted-input security:** Zip-Slip checks, decompression-bomb caps, XML depth limits, DOCTYPE/DTD blocking, and image pixel limits enforced through `crates/document-security`.
- **UI-independent Rust core:** `apps/desktop` is the only crate allowed to depend on `gpui`. All parsing, security, caching, editing, and background jobs stay independently testable.
- **Lightweight & native:** no Electron, no mandatory WebView, no mandatory LibreOffice install, and bounded memory/LRU caches.

## Screenshots

<!-- Screenshots will be added prior to the first tagged release. -->

| Light theme — Reading | Dark theme — PDF & Annotations | Home screen |
|---|---|---|
| _Placeholder: Markdown / EPUB reading view_ | _Placeholder: PDF viewer with thumbnails & markup toolbar_ | _Placeholder: Pinned & recent documents_ |

## Feature Highlights

- **Multi-document workspace:** draggable tabs with overflow scroll controls, duplicate/reopen-closed tab, resizable contextual sidebar, command palette (`Ctrl+K`), native file picker (`Ctrl+O`), drag-and-drop opening, fullscreen (`F11`), light/dark themes, atomic session restoration, and SQLite-backed recents/favorites.
- **Consistent cross-format UX:** unified 6 px auto-hiding vertical scrollbar overlay, character-level selectable text (`WrappedLine`/`TextRun`), zoom controls, and keyboard shortcuts across viewers.
- **Rich PDF reader (PDFium):** single, continuous, facing, book, and RTL layouts; zoom/fit page/fit width; rotation; thumbnails; outline; bookmarks; search; default browser-like text selection + separate area selection; Highlight/Underline/Strikeout/Squiggly markup; movable/resizable text boxes & sticky notes; 7 color presets; undo/redo; Save As & confirmed Discard; password-protected PDFs.
- **Lightweight local editing:** shared undo/redo, find/replace, dirty state, atomic save, external change detection, and crash-recovery snapshots for Markdown, JSON, YAML, and TXT (plus optional LOG).
- **High-fidelity Office & Presentation Original views (optional helpers):** isolated pure-Rust helper binaries render DOCX/ODT (via **WordCraft**) and PPTX (via **DeckCraft**) into cached PDFs displayed inside OmniView's PDFium viewer — keeping WordCraft/DeckCraft `krilla` patches out of the main workspace lockfile.

## Supported Formats

| Category | Extensions | Actual Capabilities |
|---|---|---|
| **PDF** | `.pdf` | PDFium (`chromium/8218`, non-V8): layouts, RTL, zoom/fit, rotation, thumbnails, outline, bookmarks, search, text & area selection, markup/text/note annotations, colors, undo/redo, Save As / Discard, passwords |
| **Office Docs** | `.docx`, `.docm`, `.odt`, `.rtf` | **DOCX / ODT `Original`:** isolated **WordCraft** helper → cached PDF in PDFium viewer. **`Simple` & RTF:** built-in safe pure-Rust reader (outline, tables, lists, images, search). Macros never executed |
| **Presentations** | `.pptx`, `.pptm`, `.odp` | **PPTX `Original`:** isolated **DeckCraft** helper → cached PDF in PDFium viewer (200-DPI slides + selectable text layer). **`Simple` & ODP:** built-in 16:9 slide stage with thumbnails & speaker notes. **ODP Original-view conversion is not currently supported** (see [Known Limitations](#known-limitations)) |
| **Spreadsheets** | `.xlsx`, `.xlsm`, `.ods`, `.csv`, `.tsv` | Virtualized grid, multi-sheet tabs, frozen panes, column sort (CSV/TSV), search, cell copy, CSV export, raw formula vs. cached value display (no formula recalculation engine) |
| **Ebooks & Web** | `.epub`, `.fb2`, `.html`, `.htm` | Virtualized pure-Rust reader (`ListState`), lazy per-chapter image loading, chapter nav, TOC, bookmarks, serif/sans & size/spacing/width controls, search; JS & remote assets blocked |
| **Markdown** | `.md`, `.markdown` | GFM (`pulldown-cmark`), `syntect` highlighting, Rendered / Source / Split modes, outline, clickable safe links, code-block copy, reading width, search, editing |
| **Structured Data** | `.json`, `.yaml`, `.yml`, `.toml`, `.xml` | Validation diagnostics, formatting, expandable depth-limited tree inspector, search; lightweight editing for JSON & YAML |
| **Text & Logs** | `.txt`, `.log` | Encoding detection, bounded chunked loading for large logs, line numbers, wrap toggle, search; lightweight editing for TXT |
| **Images & Comics** | `.png`, `.jpg`, `.jpeg`, `.gif`, `.webp`, `.bmp`, `.tiff`, `.cbz` | Zoom, fit, actual size, rotate, metadata; CBZ single/continuous/spread/RTL reader with thumbnails & bounded page cache |

## Original View vs. Simple View

Office documents (`DOCX`, `ODT`) and PowerPoint presentations (`PPTX`) offer a `[ Original | Simple ]` toggle:

- **Original view** invokes an isolated local helper binary (`wordcraft-bridge` or `deckcraft-bridge`) in the background, caches the generated PDF under `<cache_dir>/wordcraft` (keyed on canonical path + size + mtime, bounded to 128 MiB / 64 files), and displays it in OmniView's full PDFium viewer with zoom, search, text selection, thumbnails, annotations, and Save As PDF.
- **Simple view** uses OmniView's built-in pure-Rust parser and theme-aware reading surface (or 16:9 slide stage with speaker notes for presentations). It works with zero helper binaries installed and serves as the immediate fallback if a conversion fails.

## Installation & Build Instructions

### One-Line Install (Linux x86_64, no `sudo` needed)

Downloads the latest GitHub Release, verifies `SHA256SUMS`, and installs OmniView + PDFium + helper bridges + icons + `.desktop` launcher into `~/.local` without changing default file associations:

```bash
curl -fsSL https://raw.githubusercontent.com/psdtech07-pixel/OmniView/main/packaging/linux/install.sh | sh
```

### Prebuilt Linux Packages (GitHub Releases)

Every tagged release publishes:

- **Arch / CachyOS / Manjaro:** `omniview-*.pkg.tar.zst` → `sudo pacman -U omniview-*.pkg.tar.zst`
- **Ubuntu / Debian / Mint:** `omniview_*_amd64.deb` → `sudo apt install ./omniview_*_amd64.deb`
- **Fedora / openSUSE / RHEL:** `omniview-*.x86_64.rpm` → `sudo dnf install ./omniview-*.x86_64.rpm`
- **Universal Linux (AppImage):** `OmniView-*-x86_64.AppImage` → `chmod +x OmniView-*.AppImage && ./OmniView-*.AppImage`
- **Portable tarball:** `omniview-*-linux-x86_64.tar.gz` (plus `SHA256SUMS`)

*(Build locally on Arch using `makepkg` with [`packaging/arch/PKGBUILD`](packaging/arch/PKGBUILD).)*

### Linux Prerequisites (Building from Source)

Verified on CachyOS/Arch Linux (`x86_64`) and configured for Ubuntu CI (`ubuntu-latest`):

- **Rust toolchain:** stable matching [`rust-toolchain.toml`](rust-toolchain.toml) (`1.100.1`, Edition 2024) with `rustfmt` and `clippy`.
- **System libraries** (Debian/Ubuntu package names):

```bash
sudo apt-get install -y --no-install-recommends \
  build-essential pkg-config \
  libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
  libfontconfig1-dev libfreetype-dev libasound2-dev \
  libvulkan-dev libsqlite3-dev
```

*(On Arch/CachyOS, install the equivalent `wayland`, `libxkbcommon`, `libxcb`, `fontconfig`, `freetype2`, `alsa-lib`, `vulkan-icd-loader`, and `sqlite` packages.)*

### Linux Desktop Integration (Optional)

Install OmniView, its multi-size Freedesktop icons, and the `.desktop` launcher into `~/.local` (does **not** automatically change your default file associations):

```bash
cargo build --release --bin omniview
./packaging/linux/install-desktop.sh
```

### Quick Start

```bash
# Clone the repository
git clone https://github.com/psdtech07-pixel/OmniView.git
cd OmniView

# Build and launch (debug)
./start.sh

# Build and launch (release)
./start.sh --release
```

Pass one or more file paths directly to open them on startup (`cargo run --bin omniview -- path/to/file.pdf`).

### PDFium Setup

PDF rendering uses pinned `pdfium-render = "=0.9.8"` with a late-bound non-V8 **`libpdfium`** binary (`chromium/8218`, BSD-style license, JavaScript disabled).

- **Pinned build:** `chromium/8218` (`MAJOR=161, MINOR=0, BUILD=8218, PATCH=0`, non-V8)
- **Linux x86_64 SHA-256 (`lib/libpdfium.so`):** `b65f72ac27330bd778f737aa7f2db92d1749c67cda8e19a179d1328464e98aaa`
- **Expected location:** `vendor/pdfium/lib/libpdfium.so` (Windows: `pdfium.dll`, macOS: `libpdfium.dylib`), next to the `omniview` executable, or via `OMNIVIEW_PDFIUM_PATH`.

```bash
mkdir -p vendor/pdfium
curl -fsSL \
  "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8218/pdfium-linux-x64.tgz" \
  -o /tmp/pdfium-linux-x64.tgz
tar -xzf /tmp/pdfium-linux-x64.tgz -C vendor/pdfium
rm -f /tmp/pdfium-linux-x64.tgz
echo "b65f72ac27330bd778f737aa7f2db92d1749c67cda8e19a179d1328464e98aaa  vendor/pdfium/lib/libpdfium.so" | sha256sum -c -
```

- **When PDFium is absent:** OmniView starts normally and all non-PDF formats work. Opening a PDF shows a clear error card stating that `libpdfium` was not found (no crash). Note that real PDFium integration tests in `crates/formats/pdf/tests/pdf_engine.rs` require `libpdfium.so` and fail loudly if it is missing.
- `vendor/` is gitignored; never commit native binaries.

### WordCraft & DeckCraft Helper Setup (Optional)

Both helpers live in isolated Cargo workspaces under `tools/` (with their own `Cargo.lock`) so their `krilla` patches do not affect the main workspace:

```bash
# DOCX & ODT Original view (storytold/wordcraft + craft-odf)
cargo build --release --locked --manifest-path tools/wordcraft-bridge/Cargo.toml

# PPTX Original view (storytold/deckcraft)
cargo build --release --locked --manifest-path tools/deckcraft-bridge/Cargo.toml
```

Discovery order:
1. Environment override: `OMNIVIEW_WORDCRAFT_BRIDGE` / `OMNIVIEW_DECKCRAFT_BRIDGE`
2. Sibling binary next to the `omniview` executable (packaged builds)
3. `tools/<bridge>/target/release/<bridge>` relative to the workspace/exe root

If a helper is missing or fails, OmniView shows a non-fatal error card with **Retry** and **Switch to Simple View**.

## Development & Verification

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --workspace
```

Add `--offline` when building without network access once dependencies are cached.

## Project Architecture Overview

```text
apps/desktop/          GPUI desktop shell (ONLY crate allowed to depend on gpui)
  src/
    main.rs            Entry point, CLI args, window bootstrap
    shell/             Main window, header/tab bar, toolbars, status bar, home screen
    workspace/         Tabs, workspace state, session persistence
    panels/            Contextual resizable sidebar (Pages, Contents, Marks, Notes, Library)
    components/        Buttons, tooltips, scrollbar, selectable text, editor widgets
    commands/          Command palette and keyboard shortcuts
    themes/            Semantic light & dark design tokens
    views/             Format-specific GPUI views (PDF, Markdown, Office, Ebook, etc.)

crates/                UI-independent core infrastructure
  core/                Typed errors (thiserror), opaque IDs, privacy-safe logging
  platform/            OS-standard config, data, and cache paths
  document-source/     Stream/seek DocumentSource trait (local, memory, future SAF)
  document-model/      Format-neutral metadata, capabilities, outline, search traits
  document-security/   Zip-Slip, bomb, XML depth, image pixel & URI safety guards
  document-cache/      Byte-bounded LRU cache
  document-jobs/       Priority worker pool, cancellation tokens, panic containment
  document-registry/   Lazy format registration & header sniffing
  document-session/    Atomic JSON session snapshot + SQLite history store
  document-editor/     Reusable text buffer, undo/redo, find/replace, atomic save, recovery

crates/formats/        UI-independent format engines
  pdf/                 PDFium worker thread, layouts, text/area selection, annotations
  markdown/            GFM parser (pulldown-cmark), AST, sanitizer, syntect highlighter
  office/              DOCX/ODT/RTF/PPTX/ODP Simple parser + conversion.rs helper runner
  spreadsheet/         CSV/TSV/XLSX/ODS reader, frozen panes, CSV export
  ebook/               Pure-Rust EPUB 2/3, FB2, and offline HTML parser
  structured-data/     JSON/YAML/TOML/XML validation, formatting, tree model
  text/                Encoding detection & chunked TXT/LOG reader
  media/               Image decoder & safe CBZ archive reader

tools/                 Isolated headless conversion helpers (separate lockfiles)
  wordcraft-bridge/    DOCX & ODT -> PDF
  deckcraft-bridge/    PPTX -> PDF

docs/                  Canonical product, architecture, security & format specs
```

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and [docs/IMPLEMENTATION_PLAN.md](docs/IMPLEMENTATION_PLAN.md) for diagrams and phase status.

## Roadmap

- **Completed (Phases A–I):** Desktop shell redesign, shared text editor, Markdown & structured data, PDFium reader + annotations, TXT/LOG, images & CBZ, spreadsheets, Office Simple views + WordCraft DOCX/ODT & DeckCraft PPTX Original views, EPUB/FB2/HTML reader, and cross-format scrollbars.
- **Next (Phase J — v1.0 Stabilization):** Unified local conversion pipeline & matrix, real-world document stress testing, startup/RAM profiling, security & dependency audit, Windows/macOS builds & packaging, and later a separate Kotlin + Jetpack Compose Android app reusing the Rust core.

## Known Limitations

- **ODP Original view is not supported:** neither **DeckCraft** nor **`craft-odf`** currently implements an ODP (OpenDocument Presentation) importer. ODP files open in OmniView's built-in slide viewer without a DeckCraft Original-view toggle.
- **DOCX/ODT WordCraft gaps:** floating/anchored images (`wp:anchor`), SmartArt, native OOXML charts, OMML equations, footnotes/endnotes, multi-column sections, tracked changes, password-protected Office files, and complex RTL/Indic/CJK shaping need future upstream/integration work.
- **PPTX DeckCraft trade-offs:** slide artwork is rasterized at 200 DPI (with an invisible selectable/searchable text layer), so generated PDFs are larger than vector-only exports; SmartArt, native charts, and encrypted PPTX are not yet validated.
- **No formula recalculation:** spreadsheets display cached formula results alongside raw formula strings (`fx =...`).
- **CBR (RAR) not yet implemented:** `.cbz` is supported; `.cbr` is planned.
- **Platform verification:** development and CI currently verify Linux (`x86_64`). Windows and macOS builds are not yet verified.
- **PDFium native features remaining:** cryptographic signature verification, digital signing, and printing workflows remain planned for later milestones.

## Contributing

Contributions are welcome! Please read [CONTRIBUTING.md](CONTRIBUTING.md) and [AGENTS.md](AGENTS.md) before opening a pull request. Security reports should follow [SECURITY.md](SECURITY.md).

## License

Licensed under either of:

- **Apache License, Version 2.0** ([LICENSE-APACHE](LICENSE-APACHE) or <https://www.apache.org/licenses/LICENSE-2.0>)
- **MIT License** ([LICENSE-MIT](LICENSE-MIT) or <https://opensource.org/licenses/MIT>)

at your option. All active workspace dependencies and isolated helper bridges use compatible permissive licenses (`MIT`, `Apache-2.0`, or `BSD-style`; see [docs/DEPENDENCIES_AND_LICENSING.md](docs/DEPENDENCIES_AND_LICENSING.md)).
