# OmniView — Product Specification

**Identity:** An offline-first, minimalist, multi-format document viewer with lightweight editing and local document operations. **Not** a full office suite.  
**Stack:** GPUI + Rust (Linux-first → Windows → macOS → separate future Kotlin + Jetpack Compose Android app).  
**Visual direction:** Zed / Linear / Raycast-inspired — compact, quiet, typographic, minimal chrome.

---

## Scope Labels
- **Alpha:** Workspace shell, shared editor, Markdown, JSON/YAML, core PDF reading.
- **Required v1.0:** All format families & local operations listed below unless explicitly labeled optional.
- **Optional Enhancement:** Explicitly noted below (e.g., cryptographic PDF signing, external LibreOffice conversion).

## 1. Workspace (Required v1.0 — Mostly Implemented)
Multiple tabs, drag-and-drop reorder, duplicate, close & reopen closed, split-view workspace, recents, pinned/favorites, atomic session restore, drag-and-drop open, native file picker (`Ctrl+O`), command palette (`Ctrl+K`), keyboard shortcuts, contextual toolbars, collapsible sidebar, dark/light themes, fullscreen (`F11`), document-specific status bar, search interface, configurable preferences.

## 2. Lightweight Editor (Required v1.0)
| Format | Scope |
|---|---|
| **Markdown** | Source editing, rendered preview, synchronized split view |
| **JSON / YAML** | Source editing, syntax highlighting, validation (with error location), formatting, optional tree inspection |
| **TXT** | Full lightweight text editing |
| **LOG** | Primarily read-only, optional editing |

Shared editor capabilities: undo/redo, find & replace, line numbers, syntax highlighting, auto-indent, Save, Save As, unsaved/dirty indicator, crash recovery snapshot, external file-change detection, validation diagnostics. Not a full IDE.

## 3. PDF Reader — High-Priority (Okular Functional Reference, Required v1.0)
- **Reading & navigation:** single, continuous, facing, book, RTL ordering, zoom/custom/fit-page/fit-width, page nav & labels, thumbnails, outline, bookmarks, restore reading position, fullscreen, presentation mode, back/forward history.
- **Selection & productivity:** text selection/copy, area/region selection, table selection/copy where practical, search + next/prev + highlights, magnifier, internal/external links, safe embedded-file inspection & extraction.
- **Annotations & review:** highlight, underline, strikethrough, squiggly, freehand, popup/inline notes, text boxes, shapes, lines, stamps, edit/delete/save (positioned accurately across zoom/scroll/layout).
- **Local operations:** rotate, extract, rearrange, merge, export selected pages, print (never silently overwrite originals).
- **Advanced:** interactive forms, password-protected PDFs, permission awareness, signature inspection & cryptographic verification where supported (never display unverified signatures as verified). Cryptographic signing is an optional/feasibility-gated enhancement.

## 4. Other Required v1.0 Formats
- **DOCX / ODT / RTF:** viewing, paragraphs, headings, tables, images, lists, headers/footers, page-oriented mode where practical, search, selection/copy, outline.
- **XLSX / ODS:** multi-sheet virtualized grid, formatting, row/col sizing, frozen panes, search, cell selection/copy, formula display + cached values (no unimplemented formula recalculation claim), export CSV.
- **CSV / TSV:** tabular view, column nav, search, sorting, cell select/copy, export.
- **PPTX / ODP:** slide rendering, thumbnails, nav, ordering, text/image extraction, speaker notes, presentation mode (honest Office fidelity disclosures).
- **EPUB / FB2:** reflowable reading, chapter nav, TOC, bookmarks, position restore, font size/family, width, line spacing, light/dark reading themes, search, progress. Remote resources blocked.
- **HTML:** offline static viewing, safe local CSS/images, nav, search, remote content & JS disabled by default.
- **Structured data (JSON / XML / YAML / TOML):** source + syntax highlight, collapsible tree inspection, search, validation & formatting where supported, copy values, lightweight editing for JSON & YAML.
- **TXT / LOG:** large-file streaming, efficient scroll, search next/prev, line numbers, wrap toggle, encoding detection/selection, metadata, editing for TXT.
- **Images:** zoom, pan, fit, actual size, rotate, dimensions/size metadata, fullscreen.
- **Comics (CBZ / CBR):** page nav, thumbnails, single/continuous/two-page spreads, RTL, zoom/fit, reading position, archive security limits.

## 5. Local File Operations & Conversion (Required v1.0)
Open, inspect, Save, Save As, export, convert, print (where supported), rename, extract safe embedded files, organize recents/pins. Modular local conversion pipeline with capability matrix, progress, cancellation, temp-file safety, output validation, and formatting-loss warnings. External LibreOffice is optional (never bundled by default).

## 6. Explicit Non-Goals
- Full Microsoft Office / LibreOffice replacement or spreadsheet recalculation engine.
- Complex IDE / LSP / debugger.
- Cloud accounts, telemetry, or automatic network fetching.
- Executing macros, scripts, or untrusted active content.
- Claiming unverified Office fidelity or unverified PDF signatures.
