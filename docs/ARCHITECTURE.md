# OmniView — Architecture

**Approved Stack:** GPUI (`=0.3.0`) + Rust (`edition = "2024"`, `unsafe_code = "deny"`).  
**Core Rule:** Only `apps/desktop` depends on `gpui`. All document, editor, security, caching, job, and format crates are UI-independent.

## 1. System Architecture

```mermaid
flowchart TD
    UI["apps/desktop (shell, workspace, panels, components, commands, themes, views)"]
    Editor["crates/document-editor (Buffer, Undo/Redo, Find/Replace, Dirty, Atomic Save)"]
    Reg["crates/document-registry (Lazy Factories, 4 KiB Magic Sniffing)"]
    Jobs["crates/document-jobs (Bounded Priority Pool, Cancel, Panic Containment)"]
    Cache["crates/document-cache (Byte-Bounded LRU)"]
    Sec["crates/document-security (Zip Slip, Bomb, XXE, URI/Path Guards)"]
    Sess["crates/document-session (Atomic JSON Session, SQLite History)"]
    Model["crates/document-model (Metadata, Capabilities, Outline, Search)"]
    Src["crates/document-source (Stream/Seek, Local, Memory, Future SAF)"]
    Plat["crates/platform (XDG / OS Dirs, Desktop Adapters)"]
    Fmts["crates/formats/* (pdf, markdown, office, spreadsheet, ebook, structured-data, text, media)"]
    Bridges["tools/* (wordcraft-bridge, deckcraft-bridge — isolated headless helpers)"]

    UI --> Editor
    UI --> Reg
    UI --> Jobs
    UI --> Cache
    UI --> Sess
    UI --> Plat
    UI --> Fmts
    Fmts --> Bridges
    Reg --> Model
    Reg --> Src
    Reg --> Sec
    Reg --> Jobs
    Fmts --> Model
    Fmts --> Src
    Fmts --> Sec
    Editor --> Core["crates/core (AppError, IDs, Privacy-Safe Logging)"]
    Plat --> Core
    Sess --> Core
    Jobs --> Core
    Model --> Core
    Src --> Core
    Sec --> Core
```

## 2. Desktop Application Layout (`apps/desktop/src/`)
- `main.rs` — GPUI app bootstrap, CLI arguments, initial window creation.
- `shell/` — `mod.rs` (window shell, header, tabs bar, contextual toolbars, modals, status bar) and `home.rs` (quiet start screen with Pinned & Recent cards).
- `workspace/` — `mod.rs` (non-rendering workspace state & session persistence) and `tabs.rs` (tab manager).
- `panels/` — `sidebar.rs` (contextual resizable sidebar: Pages, Contents, Marks, Notes, Library).
- `components/` — `mod.rs` (buttons, badges, tooltips, editor helpers), `scrollbar.rs` (unified 6 px scrollbar overlay), `selectable_text.rs`.
- `commands/` — command palette actions and keybindings.
- `themes/` — semantic light/dark design tokens.
- `views/` — format-specific GPUI views (`pdf`, `markdown`, `office`, `spreadsheet`, `ebook`, `structured`, `text`, `media`).

## 3. UI-Independent Workspace Crates (`crates/`)
- `core` — typed `AppError`, monotonic IDs, path/secret redaction.
- `platform` — OS-standard config/data/cache directories.
- `document-source` — `DocumentSource` trait (`ReadSeek`, optional `local_path()` fast path).
- `document-model` — `OpenedDocument`, metadata, capabilities, outline, search traits.
- `document-security` — size caps, Zip Slip & decompression-bomb checks, URI blocking, contained relative asset resolution.
- `document-cache` — byte-bounded `LruByteCache`.
- `document-jobs` — bounded priority `JobScheduler`, `CancellationToken`, panic containment.
- `document-registry` — lazy `FormatFactory` registry + bounded magic-byte sniffing.
- `document-session` — atomic session save/restore & SQLite recents/favorites.
- `document-editor` — reusable text buffer, selection, undo/redo, find/replace, dirty state, atomic save, external change detection, recovery snapshot.
- `formats/pdf` — PDFium worker thread, layouts, selection, annotations, persistence.
- `formats/markdown` — GFM parser (`pulldown-cmark`), AST, sanitizer, `syntect` highlighter.
- `formats/office` — DOCX/ODT/RTF/PPTX/ODP Simple parser + `conversion.rs` orchestrating `wordcraft-bridge` and `deckcraft-bridge`.
- `formats/spreadsheet` — CSV/TSV/XLSX/ODS reader & CSV export.
- `formats/ebook` — pure-Rust EPUB 2/3, FB2, and offline HTML reader.
- `formats/structured-data` — JSON/YAML/TOML/XML validation, formatting, diagnostics, tree model.
- `formats/text` — encoding detection & bounded chunked TXT/LOG reader.
- `formats/media` — pixel-bomb-guarded image decoder & safe CBZ comic archive reader.

## 4. Document-Opening & Rendering Notes
- **No default embedded WebView.**
- Expensive parsing, rendering, and helper conversion run off the UI thread.
- `office/src/conversion.rs` keeps WordCraft (`DOCX`/`ODT`) and DeckCraft (`PPTX`) out-of-process with atomic PDF caching (128 MiB / 64 files) displayed inside OmniView's PDFium viewer.
- Markdown, ebook, and text/structured views use GPUI-native layout and virtualized lists (`uniform_list` / `ListState`).
- Future Android support will use a separate Kotlin + Jetpack Compose UI over the reusable Rust core (`DocumentSource` stays path-agnostic).
