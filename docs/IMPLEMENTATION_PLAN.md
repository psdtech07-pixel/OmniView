# OmniView — Implementation Plan & Progress

**Baseline:** Phases A–I are built and verified (**71/71 tests passing**, zero Clippy warnings, `fmt --check` clean) on `feat/phase-i-ebooks-html`. Phase J remains before v1.0 release.

## Phases
- [x] **Phase A — Workspace Stabilization & Doc Consolidation**
  - Consolidated `docs/` into canonical structure; archived superseded drafts.
  - Preserved all existing crates, features, and baseline tests.
- [x] **Phase B — Shared Editor Infrastructure (`crates/document-editor`)**
  - Implemented & tested: `TextEditor` (buffer, cursor/arrow `Up`/`Down`/`Left`/`Right`/`PageUp`/`PageDown`/`Home`/`End`/`Delete`, `set_cursor_line_col`, undo/redo, auto-indent, find/replace, dirty state, external change detection, atomic Save/Save As, crash-recovery snapshots).
  - Wired into `apps/desktop` for Markdown, Structured Data, and TXT/LOG: `ToggleEditMode` (`Ctrl+E`), live keyboard editing via `apply_editor_key` with `key_char` (Shift+uppercase, punctuation, Unicode), click-to-jump-line + auto-scroll-to-caret in TXT/LOG, caret (`▏`) rendering, `Undo`/`Redo` (`Ctrl+Z`/`Ctrl+Shift+Z`), `Save` (`Ctrl+S`), `Save As` (`Ctrl+Shift+S` native path dialog), dirty-state indicator, and automatic recovery draft writes cleared on save.
  - Known minor follow-ups (tracked for later UI polish): character-column hit-testing inside clicked source lines, interactive Replace input UI (engine `replace_all` is tested), and restart recovery-restore prompt dialog.
- [x] **Phase C — JSON, YAML, TOML & XML Editors + Tree Inspection (`crates/formats/structured-data`)**
  - Implemented & tested: async loading via `FormatRegistry`, `syntect` source highlighting, validation with line/col diagnostics, pretty-formatting (`Ctrl+Shift+F`), collapsible tree inspector with value copy, live source editing, Undo/Redo, Save/Save As.
  - Formats: **JSON** (`serde_json`), **YAML** (`yaml-rust`), **TOML** (`toml`), and **XML** (`quick-xml` with `MAX_TREE_DEPTH` guard and DOCTYPE/DTD blocked against XXE).
  - Large-file performance fix: eliminated O(N²) `to_string_pretty` in tree building, capped container children at `500` with omitted-count summary nodes, auto-collapsed `depth >= 1` for trees `> 120` nodes, skipped eager `syntect` highlighting `> 256 KiB`, and virtualized both Source and Tree panes with `gpui::uniform_list`.
- [x] **UI/UX Redesign — Papers Simplicity + Okular Functionality (`DESIGN.md` v3.0)**
  - Warm archival desk/paper theme (`Ink Teal` accent), unified 44px header with lifted document tabs + drag reorder + unsaved indicator + `⋯` overflow menu, format-aware 38px contextual bar with segmented pills, contextual drag-resizable sidebar (`Contents` / `Library`, ready for PDF `Pages`/`Marks`/`Notes`), serene Library start view with Pinned & Recent list, `Ctrl+I` Document Properties modal, paper-sheet Markdown & Structured Data canvases, and quiet human-readable status bar.
- [~] **Phase D — Advanced PDF Reader (Okular reference)**
  - [x] **D1 — Core Reader & Navigation:** `crates/formats/pdf` (`pdfium-render = "=0.9.8"`, non-V8 `libpdfium.so` `chromium/8218`), shared process-wide PDFium worker + bounded 128 MiB `LruByteCache`, GPUI viewer (`Continuous`/`Single`/`Facing`/`Book`, `RTL`, zoom `25%–400%`, `Fit W`/`Fit P`, `90°` rotation, unified `◀ 1 / N ▶` + arrow/`PageUp`/`PageDown`/`Home`/`End` nav, scrollable tab strip with `‹`/`›`, adaptive sidebar icon/text tabs, `320px` thumbnails, `Contents` outline, `Marks` bookmarks, `Ctrl+F` highlighted search, clickable links, zeroized password prompt, `Ctrl+I` metadata/permissions + safe attachment extraction).
  - [x] **D2 — Annotations, Colours & Save/Discard (8/8 real PDFium tests):**
    - [x] Fixed `pdfium-render =0.9.8` wrong CCW `QuadPoints` order (`PdfQuadPoints::from_rect()`) → ISO 32000-1 `(TL, TR, BL, BR)` so `Highlight`, `Underline`, `Strikeout`, and `Squiggly` render visibly live & after Save As + reopen (verified by strict per-rect pixel diffs across all 8 `kind × Text/Area` combos).
    - [x] Fixed `pdfium-render =0.9.8` default `FPDF_REVERSE_BYTE_ORDER = true` R/B channel swap (`set_reverse_byte_order(false)`) so PDF pages & yellow highlights render true colours in GPUI BGRA (verified by BGR pixel assertion).
    - [x] Fixed `extract_page_text()` dropping text on `90°/270°` rotated pages (iterates `text.chars()` instead of `text.all()` which passed rotated `page.page_size()` to `FPDFText_GetBoundedText`).
    - [x] Separated independent `[ Text | Area ]` selection mode (shared `PdfSelectionTarget` pipeline) from markup tools and Insert tools (`Add Text` / `FreeText`, `Note` / `TextNote`, `Draw` / `Ink`, `Rect` / `Square`).
    - [x] MS-Word-style inline draggable, resizable, live-typed `FreeText` box on the PDF sheet (move handle, resize corner, font size `8–72 pt`, colour cycler, `Ctrl+Enter`/click-outside save, safe classic-`xref` `/DA` + `/BS << /W 0 >>` incremental patch, persisted `/Rect`).
    - [x] Fixed `key_char` keyboard typing in both inline text box and `Sticky Note` modal (Shift+uppercase, punctuation, Unicode), AP-safe colour read/recreate workaround, 7-preset colour palette, `Notes` sidebar distinction/edit/delete, conditional `Save As…` (reopen-verified), and `Discard` confirmation baseline reload.
    - [x] Perf optimization: skip full `doc.save_to_bytes()` in `collect_all_annotations()` unless a `FreeText` annotation actually exists.
  - [x] **D3 — Productivity, Shapes & Page Operations:**
    - [x] Per-document reading-position persistence (`page`, `zoom`, `rotation`, `layout`) in SQLite `reading_positions` (`HistoryStore`, restores on open, saves on tab close/exit; unit tested).
    - [x] Freehand `Ink` (`Draw`) and `Square` (`Rect`) annotations in engine + toolbar + `Notes` sidebar (verified by real PDFium pixel-diff test).
    - [x] Non-destructive **Organize Pages…** modal (`⋯` menu): extract range (`parse_page_spec`), reorder (`↑`/`↓`), permanent rotate (`↻ +90°`), remove pages, and `Merge PDF…` — always exports atomically to a new file without touching the original (verified by real PDFium tests).
    - [x] Annotation **Undo / Redo** (`↩` / `↪` buttons + `Ctrl+Z` / `Ctrl+Shift+Z`) backed by bounded PDFium byte snapshots (`save_bytes` / `replace_bytes`, max 16 steps / 64 MiB), clearing dirty state when undone back to baseline and clearing stacks on `Save As…` / `Discard`.
    - [x] **Sticky Note (`TextNote`) fix:** parsed persisted `/C [r g b]` entries for `/Subtype /Text` (avoiding PDFium's hardcoded yellow note icon colour), rendered clickable coloured pin overlays on the PDF page (hover preview + click-to-edit), and added a `Delete` button inside the Edit Sticky Note modal.
    - [ ] Custom RGB hex colour input & exact anchor-relative colour popover positioning.
    - [ ] Cross-page text selection & markup spanning two pages.
    - [ ] Stamps, circles/lines/arrows, printing, and interactive form filling.
  - [ ] **D4 — Digital Signatures:** signature inspection and cryptographic verification (never display unverified signatures as verified).
- [x] **Phase E — TXT & LOG Reader/Editor (`crates/formats/text`)**
  - GNOME Text Editor-inspired calm monospace paper sheet using `gpui::uniform_list` virtualization (`apps/desktop/src/views/text.rs`).
  - Automatic encoding detection (`UTF-8`, `UTF-8 BOM`, `UTF-16 LE/BE`, `Latin-1` fallback) + live encoding switcher pill, CRLF/CR normalization, bounded `4 MiB` read-only preview banner for huge files, `#` line-number gutter toggle, `Wrap` toggle, subtle log severity colouring (`ERROR`/`WARN`/`DEBUG`), case-insensitive `Ctrl+F` search next/prev, selection & clipboard copy, and lightweight editing via `document-editor` (`Read | Edit`, Undo/Redo, atomic `Save`/`Save As…`, crash recovery).
- [x] **Phase F — Images & Comics (`crates/formats/media`)**
  - **Images (PNG, JPEG, WebP, GIF, TIFF, BMP):** Loupe/Papers-inspired viewer with `Fit` / `1:1` actual size, zoom (`10%–800%`), lossless `90°` rotate (`↺`/`↻`), scrollable pan canvas, dimensions/file-size metadata in `Ctrl+I`, native BGRA output, and `max_image_pixels` memory-bomb guard.
  - **Comics (CBZ):** pure-safe-Rust ZIP reader (`STORE` + `DEFLATE` via `flate2` `rust_backend`, zero new crates) with natural alphanumeric page sorting, `__MACOSX`/hidden entry filtering, Zip-Slip & decompression-bomb guards via `document-security`, lazy 64 MiB LRU page cache, `Single` / `Scroll` / `Spread` layouts, `RTL` manga reading order, arrow/`PageUp`/`PageDown`/`Home`/`End`/`Space` nav, lazy `Pages` thumbnail sidebar, and SQLite reading-position restore. (CBR/RAR magic cleanly detected and reported as unsupported offline format without bundling non-free `unrar`.)
- [x] **Phase G — Spreadsheets (`crates/formats/spreadsheet`)**
  - Pure-safe-Rust **CSV / TSV** (RFC-4180), **XLSX / XLSM** (read-only, macros never executed), and **ODS** engine reusing already-locked `flate2` + `quick-xml` (zero new crates, Zip-Slip / decompression-bomb / XML-depth / DTD-XXE guarded, capped ODS repeat counts).
  - Virtualized GPUI grid (`uniform_list`), multi-sheet bottom tab strip, sticky column headers (`A`, `B`, `C`, ...) with click-to-sort, sticky frozen rows, formula/inspector bar honestly distinguishing cached values from formula text (no recalculation claim), `Ctrl+F` search jump, cell selection & `Ctrl+C` copy, zoom (`70%–180%`), `Ctrl+I` metadata, and atomic **`Export CSV…`**.
- [x] **Phase H — Office Documents (`crates/formats/office`)**
  - **Documents (`DOCX`/`DOCM`, `ODT`, `RTF`):**
    - **DOCX & ODT `Original` view:** integrated WordCraft headless renderer (`tools/wordcraft-bridge`, pinned `wordcraft@c2505f8` + `craft-odf`/`craft-libs@c09cc99`) converting DOCX and ODT in the background to a bounded, mtime-invalidated PDF cache (`crates/formats/office/src/conversion.rs`) displayed inside OmniView's existing **PDFium** viewer (preserving zoom, text selection, search, copy, thumbnails, outline, bookmarks, annotations, undo/redo, and Save As PDF). Graceful error card with **Retry** and **Switch to Simple View**.
    - **DOCX & ODT `Simple` view, `RTF`:** pure-safe-Rust structured reader (zero new crates, macros disabled, Zip-Slip / decompression-bomb / XML-depth / DTD-XXE / `max_image_pixels` guarded) extracting headings & `Contents` outline, paragraphs, lists, tables, headers/footers, and embedded raster images. Rendered on a Papers-style reading sheet with zoom, `Ctrl+F` search, and copy.
    - **Known future improvements:** floating/anchored images, SmartArt, native charts, OMML equations, footnotes/endnotes, multi-column sections, comments/tracked changes, password-protected DOCX/ODT, and complex RTL/Indic/CJK shaping.
  - **Presentations (`PPTX`/`PPTM`, `ODP`):**
    - **`PPTX` `Original` view:** integrated DeckCraft headless renderer (`tools/deckcraft-bridge`, pinned `deckcraft@e26adcac` + `craft-libs@c7f3ca30`, 16 MB stripped) reusing the exact same cached-PDF background worker and **PDFium** viewer (exact slide dimensions, shapes, gradients, tables, embedded images, selectable text layer, hyperlinks, bookmarks).
    - **`PPTX` `Simple` view & `ODP`:** existing 16:9 slide stage with `◀ 1 / N ▶` + keyboard nav, sidebar `Pages` list, embedded images, toggleable **Speaker Notes**, and search. (`ODP` is not supported by DeckCraft or `craft-odf` yet.)
- [x] **Phase I — Ebooks & Offline HTML (`crates/formats/ebook`)**
  - [x] Pure-safe-Rust **EPUB 2/3**, **FB2**, and **offline HTML** engine (zero new crates, no WebView, Zip-Slip / decompression-bomb / DTD-XXE / `max_image_pixels` / `8 MiB` single-image guards, scripts & remote assets blocked, contained local relative images only).
  - [x] Reflowable paper-sheet GPUI view (`apps/desktop/src/views/ebook.rs`) upgraded to variable-height **`gpui::list(ListState)` virtualization** with lazy per-chapter `RenderImage` uploads (eliminating chapter hang), chapter nav (`◀ 1 / N ▶`), `Contents` TOC sidebar jump, `Marks` chapter bookmarks, `Serif | Sans`, font size (`12–32 px`), line spacing (`1.35×`/`1.6×`/`1.9×`), reading width, `Ctrl+F` search next/prev, offline privacy banner, reading progress footer, and SQLite reading-position restore.
- [x] **Shared Viewport Polish — Cross-Format Scrollbars (`apps/desktop/src/components/scrollbar.rs`)**
  - [x] Reusable Papers-inspired vertical scrollbar overlay (6 px rounded thumb, hover highlight, click-to-jump, auto-hides when content fits) wired across **all 8 viewers**: PDF/DOCX/ODT/PPTX Original, Markdown Rendered & Source, Structured Data Source & Tree, TXT/LOG, EPUB/FB2/HTML, Office Simple/RTF/ODP, Spreadsheets, and Images/CBZ Comics.
- [x] **v0.1.0 Product Completion & Public Release Prep (Linux)**
  - [x] Universal magic-byte-first file detection (`FormatFactory::matches_magic` across PDF, images incl. BMP/TIFF, RAR, EPUB/FB2/HTML, RTF/ODT/ODP/DOCX/PPTX, ODS/XLSX, XML) + bounded read fix in `omniview-format-ebook`.
  - [x] Centralized file-type icon family (`apps/desktop/src/components/file_icons.rs` + 30 SVGs under `assets/icons/file-types/`) wired into tabs, sidebar, Home Recent list, and Supported Formats strip.
  - [x] Original OmniView brand identity (`assets/branding/*.svg`, `omniview-512.png`, Linux hicolor PNGs `16–512px`, compiled-in 128 px mark in `omniview_mark()`).
  - [x] 3-zone functional Home screen (`apps/desktop/src/shell/home.rs`): left Recent Documents panel (`Clear All`, timestamps, pin/unpin, context menu, empty state), luminous Welcome card with format collage & highlights, bottom horizontal Supported Formats strip (honest coverage only), plus Home toggle via header logo.
  - [x] Scrollbar click-and-hold thumb dragging (`apps/desktop/src/components/scrollbar.rs`) using real viewport bounds across `ScrollHandle`, `UniformListScrollHandle`, and `ListState`.
  - [x] Linux desktop integration (`packaging/linux/io.omniview.OmniView.desktop` + `install-desktop.sh`) + `release.yml` packaging icons & launcher.
## Strict Sequential Platform Plan

- **Stage 1 — Linux (RELEASED baseline: `v0.1.0`)**
  - [x] Published `.deb`, `.rpm`, `.pkg.tar.zst`, `.tar.gz`, `.AppImage`, `SHA256SUMS`, and one-line `install.sh` at `https://github.com/psdtech07-pixel/OmniView/releases/tag/v0.1.0`.
  - [x] Maintenance mode only (critical bugs, regressions, and shared cross-platform fixes). Flatpak, AUR, and official distro submissions are deferred.
- **Stage 2 — Windows ONLY (ACTIVE)**
  - [x] Platform-gated `gpui_platform` Linux features (`wayland`/`x11`) so Windows uses native Win32/DirectX backend (`apps/desktop/Cargo.toml`).
  - [x] Release `windows_subsystem = "windows"` in `main.rs` + `CREATE_NO_WINDOW` for helper bridges (`conversion.rs`).
  - [x] Windows `.ico` (`assets/branding/omniview.ico`), PE VersionInfo (`apps/desktop/windows/omniview.rc`), and `rc.exe` `build.rs`.
  - [x] Windows `pdfium.dll` discovery (`bin/pdfium.dll` + `<exe_dir>/pdfium.dll`) and native `"Segoe UI"` ebook sans font.
  - [x] Inno Setup per-user installer (`packaging/windows/omniview.iss`, opt-in HKCU file associations) + Portable ZIP + `.github/workflows/windows.yml`.
  - [ ] **Windows Completion Gate (required BEFORE Stage 3 macOS begins):**
    - [ ] Native Windows CI passes (`clippy`, `test` with real `pdfium.dll`, `omniview.exe`, `wordcraft-bridge.exe`, `deckcraft-bridge.exe`, Portable ZIP, Setup `.exe`).
    - [ ] Live GUI launch & smoke test on a real Windows machine.
    - [ ] All advertised formats verified natively on Windows.
    - [ ] PDFium, WordCraft, and DeckCraft helpers verified natively on Windows.
    - [ ] File open dialog, drag-and-drop, and opt-in file associations verified on Windows.
    - [ ] Clean Windows install & uninstall verified for both Portable ZIP and Setup `.exe`.
    - [ ] Formal Windows release-readiness report produced with known limitations.
- **Stage 3 — macOS (LOCKED until Stage 2 Windows Completion Gate passes)**
  - [ ] Do not start macOS code, dependencies, packaging, or CI until Windows release is verified.

## Deferred Cross-Platform Backlog (Post-Windows Gate)
- [ ] Local conversion pipeline & compatibility matrix (with optional external LibreOffice backend).
- [ ] Real-world document stress testing (10–20 third-party DOCX/ODT/PPTX/EPUB/PDF files).
- [ ] Performance profiling against startup/RAM targets (cold start, large PDF/EPUB/JSON/XLSX).
- [ ] Security audit of archive/XML/URI/temp-file paths and helper-process isolation review.
- [ ] Separate future Android prototype (Kotlin + Jetpack Compose reusing Rust core).

## Risk Register
| ID | Risk | Mitigation |
|---|---|---|
| R-01 | GPUI API churn | Pin `=0.3.0`; isolate all GPUI types inside `apps/desktop`. |
| R-02 | PDFium thread safety & native packaging | Dedicated worker thread; pin/bundle `libpdfium` with notices. |
| R-03 | Office fidelity expectations | Spike before claiming parity; publish honest compatibility matrix. |
| R-04 | Untrusted archive/XML/PDF exploits | Enforce `document-security` limits; evaluate helper-process isolation. |
| R-05 | Cross-block drag selection in GPUI | Current `SelectableText` is per-block; upgrade to shared offset map if needed. |
