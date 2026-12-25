<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/branding/logo-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="assets/branding/logo-light.svg" />
  <img src="assets/branding/logo-mark.svg" alt="OmniView logo" width="280" />
</picture>

### Calm, fast, 100% offline document viewer for Linux & Windows

*The visual simplicity of [GNOME Papers](https://gitlab.gnome.org/GNOME/papers) meets the multi-document power of [KDE Okular](https://invent.kde.org/graphics/okular) — built natively in **Rust** and **GPUI** with zero ads, zero telemetry, and zero embedded WebView.*

<p>
  <a href="https://github.com/psdtech07-pixel/OmniView/releases/tag/v0.1.0"><img src="https://img.shields.io/badge/release-v0.1.0-4F46E5?style=flat-square" alt="Release v0.1.0" /></a>
  <img src="https://img.shields.io/badge/platform-Linux%20%7C%20Windows-0EA5E9?style=flat-square" alt="Linux and Windows" />
  <img src="https://img.shields.io/badge/built%20with-Rust%20%2B%20GPUI-EA580C?style=flat-square" alt="Rust + GPUI" />
  <img src="https://img.shields.io/badge/offline-100%25%20local-16A34A?style=flat-square" alt="100% Offline" />
  <a href="LICENSE-MIT"><img src="https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-64748B?style=flat-square" alt="MIT / Apache-2.0" /></a>
</p>

<p>
  <a href="#-install"><b>Install</b></a> ·
  <a href="#-screenshots"><b>Screenshots</b></a> ·
  <a href="#-supported-formats"><b>Formats</b></a> ·
  <a href="#-build-from-source"><b>Build from Source</b></a> ·
  <a href="#-architecture"><b>Architecture</b></a>
</p>

<br />

<img src="assets/screenshots/home-screen.png" alt="OmniView Home screen showing Recent Documents, Welcome card, and Supported Formats strip" width="680" />

</div>

---

## ⚡ Install

Grab the latest prebuilt release from [**GitHub Releases (`v0.1.0`)**](https://github.com/psdtech07-pixel/OmniView/releases/tag/v0.1.0) — every package bundles **PDFium**, **WordCraft** (`DOCX`/`ODT`), and **DeckCraft** (`PPTX`) with SHA-256 checksums.

### Linux — One-Line Install (no `sudo` required)

```bash
curl -fsSL https://raw.githubusercontent.com/psdtech07-pixel/OmniView/main/packaging/linux/install.sh | sh
```

Verifies `SHA256SUMS` and installs into `~/.local` with multi-size icons and `.desktop` launcher — **never** changes your default apps automatically.

### Prebuilt Packages

| Platform | Package | Install Command |
|---|---|---|
| **Arch / CachyOS / Manjaro** | `omniview-0.1.0-1-x86_64.pkg.tar.zst` | `sudo pacman -U omniview-0.1.0-1-x86_64.pkg.tar.zst` |
| **Ubuntu / Debian / Mint** | `omniview_0.1.0-1_amd64.deb` | `sudo apt install ./omniview_0.1.0-1_amd64.deb` |
| **Fedora / openSUSE / RHEL** | `omniview-0.1.0-1.x86_64.rpm` | `sudo dnf install ./omniview-0.1.0-1.x86_64.rpm` |
| **Universal Linux** | `OmniView-v0.1.0-x86_64.AppImage` | `chmod +x OmniView-v0.1.0-x86_64.AppImage && ./OmniView-v0.1.0-x86_64.AppImage` |
| **Linux Portable** | `omniview-v0.1.0-linux-x86_64.tar.gz` | Extract & run `./omniview` |
| **Windows Installer** | `OmniView-v0.1.0-windows-x64-setup.exe` | Run per-user installer *(no admin required; opt-in file associations)* |
| **Windows Portable** | `OmniView-v0.1.0-windows-x64-portable.zip` | Extract & run `omniview.exe` |

---

## ✨ Why OmniView?

| | |
|---|---|
| **📖 Reading Comes First** | Quiet paper-on-desk typography, contextual toolbars, draggable tabs, resizable sidebar, light & dark themes, and a smooth draggable scrollbar across every format. |
| **🗂️ One App, Many Formats** | Open PDFs, Office documents, presentations, spreadsheets, ebooks, Markdown, structured data, logs, images, and CBZ comics in unified tabs with consistent per-format icons. |
| **🔒 100% Offline & Private** | Zero accounts, zero cloud uploads, zero telemetry. Remote images, scripts, macros, PDF JS, and unsafe URI schemes are blocked. Archives & images enforce strict safety caps. |
| **⚡ Native & Lightweight** | Built directly in Rust + GPUI (`unsafe_code = "deny"`). No Electron, no mandatory WebView, no mandatory LibreOffice install, bundled SQLite, and bounded LRU caches. |

---

## 📸 Screenshots

*Captured live from OmniView `v0.1.0` on Linux (Wayland / Hyprland) using synthetic sample documents.*

<table>
  <tr>
    <td width="33%" align="center">
      <img src="assets/screenshots/pdf-viewer.png" alt="OmniView PDF viewer with tabs, toolbar, and PDFium rendering" /><br />
      <b>PDF Viewer</b><br />
      <sub>PDFium · Layouts · Search · Annotations</sub>
    </td>
    <td width="33%" align="center">
      <img src="assets/screenshots/markdown-reader.png" alt="OmniView Markdown reader with task lists, table, and syntax-highlighted Rust code" /><br />
      <b>Markdown Reader</b><br />
      <sub>GFM Tables · Tasks · <code>syntect</code> Code</sub>
    </td>
    <td width="33%" align="center">
      <img src="assets/screenshots/spreadsheet-view.png" alt="OmniView virtualized CSV spreadsheet viewer" /><br />
      <b>Spreadsheet Grid</b><br />
      <sub>Virtualized · Formula Inspector · CSV Export</sub>
    </td>
  </tr>
</table>

---

## 📄 Supported Formats

| Category | Formats | Capabilities |
|---|---|---|
| **PDF** | `.pdf` | **PDFium (`chromium/8218`, non-V8):** single/continuous/facing/book/RTL layouts, zoom/fit, rotation, thumbnails, outline, bookmarks, search, browser-like text selection + area selection, Highlight/Underline/Strikeout/Squiggly markup, movable/resizable text boxes & sticky notes, 7 color presets, undo/redo, Save As / Discard, password-protected PDFs |
| **Office Docs** | `.docx`, `.docm`, `.odt`, `.rtf` | **`Original` view (DOCX / ODT):** isolated pure-Rust **WordCraft** helper → cached PDF inside the PDFium viewer. **`Simple` & RTF:** built-in safe pure-Rust reader (headings, tables, lists, images, search). Macros never executed |
| **Presentations** | `.pptx`, `.pptm`, `.odp` | **`Original` view (PPTX):** isolated pure-Rust **DeckCraft** helper → cached PDF (200-DPI slides + selectable text layer). **`Simple` & ODP:** built-in 16:9 slide stage with thumbnails & speaker notes |
| **Spreadsheets** | `.xlsx`, `.xlsm`, `.ods`, `.csv`, `.tsv` | Virtualized grid, multi-sheet tabs, frozen panes, column sort (CSV/TSV), search, cell copy, CSV export, raw formula vs. cached value display *(no recalculation engine)* |
| **Ebooks & Web** | `.epub`, `.fb2`, `.html`, `.htm` | Virtualized pure-Rust `ListState` reader, lazy per-chapter image loading, chapter nav, TOC, bookmarks, serif/sans & font size/spacing/width controls, search; JS & remote assets blocked |
| **Markdown** | `.md`, `.markdown` | GFM (`pulldown-cmark`), `syntect` highlighting, Rendered / Source / Split modes, outline, clickable safe links, code-block copy, reading width, search, editing |
| **Structured Data** | `.json`, `.yaml`, `.yml`, `.toml`, `.xml` | Validation diagnostics, formatting, depth-limited tree inspector, search; lightweight editing for JSON & YAML *(DTD blocked; `.svg` opens as XML)* |
| **Text & Logs** | `.txt`, `.log` | Encoding detection, bounded chunked loading for huge logs, line numbers, wrap toggle, search; lightweight editing for TXT |
| **Images & Comics** | `.png`, `.jpg`, `.jpeg`, `.gif`, `.webp`, `.bmp`, `.tiff`, `.cbz` | Pixel-bomb-guarded native BGRA decode, zoom, fit, actual size, rotate, metadata; CBZ spreads/RTL/thumbnails with bounded page cache |

> **Original vs. Simple View:** Office docs (`DOCX`, `ODT`) and PowerPoint decks (`PPTX`) offer `[ Original | Simple ]` right in the toolbar. If a helper binary is missing or fails to convert a file, OmniView never crashes — it displays a non-fatal error card with **Retry** and **Switch to Simple View**.

### Universal File Detection
OmniView inspects **content magic bytes first** (PDF, PNG/JPEG/GIF/WebP/BMP/TIFF, RTF, EPUB/ODT/ODS/ODP ZIP `mimetype`, DOCX/PPTX/XLSX markers, FB2, HTML, BOM-aware `<?xml`, RAR), falling back to case-insensitive extensions. Renamed or extensionless files route to the right viewer automatically, and unsupported/malformed inputs return clean typed errors.

---

## 🛠️ Build from Source

### Prerequisites (Linux)

- Rust toolchain matching [`rust-toolchain.toml`](rust-toolchain.toml) (`1.100.1`, Edition 2024) with `rustfmt` and `clippy`.
- System headers (Debian/Ubuntu names — install equivalents on Arch/Fedora):

```bash
sudo apt-get install -y --no-install-recommends \
  build-essential pkg-config \
  libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
  libfontconfig1-dev libfreetype-dev libasound2-dev libvulkan-dev
```

### Clone & Launch

```bash
git clone https://github.com/psdtech07-pixel/OmniView.git
cd OmniView
./start.sh            # debug build & launch
./start.sh --release  # release build & launch
```

### Optional: PDFium (`chromium/8218`, non-V8)

OmniView runs without PDFium for all non-PDF formats; PDF rendering looks for `OMNIVIEW_PDFIUM_PATH`, `<exe_dir>/libpdfium.so` (or `pdfium.dll`), or `vendor/pdfium/`:

```bash
mkdir -p vendor/pdfium
curl -fsSL \
  "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8218/pdfium-linux-x64.tgz" \
  -o /tmp/pdfium-linux-x64.tgz
tar -xzf /tmp/pdfium-linux-x64.tgz -C vendor/pdfium
rm -f /tmp/pdfium-linux-x64.tgz
echo "b65f72ac27330bd778f737aa7f2db92d1749c67cda8e19a179d1328464e98aaa  vendor/pdfium/lib/libpdfium.so" | sha256sum -c -
```

### Optional: WordCraft & DeckCraft Helpers

Both live in isolated Cargo workspaces under `tools/` so their `krilla` patches stay out of the main lockfile:

```bash
cargo build --release --locked --manifest-path tools/wordcraft-bridge/Cargo.toml
cargo build --release --locked --manifest-path tools/deckcraft-bridge/Cargo.toml
```

### Local Linux Desktop Integration

```bash
cargo build --release --bin omniview
./packaging/linux/install-desktop.sh
```

*(Arch Linux users can also build locally with `makepkg` using [`packaging/arch/PKGBUILD`](packaging/arch/PKGBUILD).)*

### Verification Commands

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --workspace
```

---

## 🏗️ Architecture

Only `apps/desktop` depends on `gpui`. Every parser, editor, cache, job queue, security guard, and format module is UI-independent and testable on its own.

```text
apps/desktop/          GPUI desktop shell (shell, workspace, panels, components, commands, themes, views)
crates/                UI-independent core (core, platform, source, model, security, cache, jobs, registry, session, editor)
crates/formats/        Format engines (pdf, markdown, office, spreadsheet, ebook, structured-data, text, media)
tools/                 Isolated conversion helpers (wordcraft-bridge, deckcraft-bridge)
assets/                Brand SVGs/PNGs/ICO, 30 file-type SVGs, hicolor Linux icons, screenshots
packaging/             Linux (.desktop, install.sh, nfpm.yaml, PKGBUILD) & Windows (Inno Setup)
docs/                  Canonical product, architecture, security & format specs
```

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and [docs/IMPLEMENTATION_PLAN.md](docs/IMPLEMENTATION_PLAN.md) for diagrams and details.

---

## 🗺️ Platform Roadmap

| Platform | Status | Notes |
|---|---|---|
| **Linux (`x86_64`)** | ✅ **Released (`v0.1.0`)** | `.deb`, `.rpm`, `.pkg.tar.zst`, `.AppImage`, `.tar.gz`, one-line `install.sh` |
| **Windows (`x86_64`)** | 🚧 **CI green — testing** | Setup `.exe` & Portable ZIP published; real-machine Windows GUI & installer verification in progress |
| **macOS** | ⏸️ **Deferred** | Planned after stable Linux & Windows releases |
| **Android** | ⏸️ **Parked** | Future separate Kotlin + Jetpack Compose app reusing `crates/` |

---

## ⚠️ Known Limitations

- **ODP Original view is not supported:** neither **DeckCraft** nor **`craft-odf`** currently implements an ODP importer. ODP files open in OmniView's built-in 16:9 slide stage.
- **DOCX / ODT WordCraft gaps:** floating/anchored images (`wp:anchor`), SmartArt, native OOXML charts, OMML equations, footnotes/endnotes, multi-column sections, tracked changes, password-protected Office files, and complex RTL/Indic/CJK shaping need future work.
- **PPTX DeckCraft trade-offs:** slide artwork is rasterized at 200 DPI (with overlaid selectable/searchable text layer), so generated PDFs are larger than vector-only exports.
- **No formula recalculation:** spreadsheets display cached formula results alongside raw formula text (`fx =...`).
- **SVG & CBR:** `.svg` currently opens as XML source/tree inspection (no visual SVG renderer yet); `.cbr` (proprietary RAR) returns a clean unsupported-format error.
- **Windows verification:** `OmniView-v0.1.0-windows-x64-setup.exe` and `portable.zip` pass native Windows CI (including real `pdfium.dll` tests), but full manual GUI/install testing on a clean Windows machine is still in progress.
- **PDF milestones remaining:** cryptographic signature verification, digital signing, and printing workflows.

---

## 🤝 Contributing & Security

- Contributions are welcome! See [CONTRIBUTING.md](CONTRIBUTING.md) and [AGENTS.md](AGENTS.md) for crate boundaries and PR checks.
- Report vulnerabilities privately following [SECURITY.md](SECURITY.md).
- For third-party crate & native binary licensing, see [docs/DEPENDENCIES_AND_LICENSING.md](docs/DEPENDENCIES_AND_LICENSING.md).

## License

Dual-licensed under either of:

- **Apache License, Version 2.0** ([LICENSE-APACHE](LICENSE-APACHE))
- **MIT License** ([LICENSE-MIT](LICENSE-MIT))

at your option.
