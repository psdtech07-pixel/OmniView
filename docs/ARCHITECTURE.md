# OmniView — Architecture

**Approved Stack:** GPUI (`=0.3.0`) + Rust (`edition = "2024"`, `unsafe_code = "deny"`).  
**Core Rule:** Only `apps/desktop` depends on `gpui`. All document, editor, security, caching, job, and format crates are UI-independent.

## 1. System Architecture

```mermaid
flowchart TD
    UI["apps/desktop (GPUI Shell, Tabs, Sidebar, Palette, Views)"]
    Editor["crates/document-editor (Buffer, Undo/Redo, Find/Replace, Dirty, Atomic Save)"]
    Reg["crates/document-registry (Lazy Factories, 4 KiB Magic Sniffing)"]
    Jobs["crates/document-jobs (Bounded Priority Pool, Cancel, Panic Containment)"]
    Cache["crates/document-cache (Byte-Bounded LRU)"]
    Sec["crates/document-security (Zip Slip, Bomb, XXE, URI/Path Guards)"]
    Sess["crates/document-session (Atomic JSON Session, SQLite History)"]
    Model["crates/document-model (Metadata, Capabilities, Outline, Search)"]
    Src["crates/document-source (Stream/Seek, Local, Memory, Future SAF)"]
    Plat["crates/platform (XDG / OS Dirs, Desktop Adapters)"]
    Fmts["crates/formats/* (markdown, structured-data, pdf, ...)"]

    UI --> Editor
    UI --> Reg
    UI --> Jobs
    UI --> Cache
    UI --> Sess
    UI --> Plat
    UI --> Fmts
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

## 2. Current Workspace Crates
- `apps/desktop` — GPUI shell, themes, command palette, tabs, sidebar, `SelectableText`, Markdown & structured-data views.
- `crates/core` — typed `AppError`, monotonic IDs, path/secret redaction.
- `crates/platform` — OS-standard config/data/cache directories.
- `crates/document-session` — atomic session save/restore & SQLite recents/favorites (`open_seq` monotonic ordering).
- `crates/document-source` — `DocumentSource` trait (`ReadSeek`, optional `local_path()` fast path).
- `crates/document-model` — `OpenedDocument`, metadata, capabilities, outline, search traits.
- `crates/document-security` — size caps, Zip Slip & decompression-bomb checks, URI blocking, contained relative asset resolution.
- `crates/document-cache` — byte-bounded `LruByteCache` with `evict_matching` & `clear`.
- `crates/document-jobs` — bounded priority `JobScheduler`, `CancellationToken`, panic containment.
- `crates/document-registry` — lazy `FormatFactory` registry + bounded magic-byte sniffing.
- `crates/document-editor` — *(Phase B)* reusable text buffer, selection, undo/redo, find/replace, dirty state, atomic save, external change detection, recovery snapshot.
- `crates/formats/markdown` — pure-Rust GFM parser, AST, sanitizer, `syntect` highlighter, outline & search.
- `crates/formats/structured-data` — *(Phase C)* JSON/YAML/TOML/XML validation, formatting, diagnostics, and tree inspection.

## 3. Document-Opening & Background Job Flow

```mermaid
sequenceDiagram
    participant UI as "apps/desktop"
    participant Reg as "document-registry"
    participant Jobs as "document-jobs"
    participant Fmt as "crates/formats/*"
    UI->>Reg: resolve(DocumentSource)
    UI->>Jobs: submit(priority, generation, CancellationToken)
    Jobs->>Fmt: open(source, password, cancel)
    Fmt-->>UI: Prepared (Send) state / Typed Error / Cancelled
    UI->>UI: Mount view + store session atomically
```

```mermaid
stateDiagram-v2
    [*] --> Queued
    Queued --> Cancelled: Token cancelled
    Queued --> Running: Worker free
    Running --> Completed: Ok
    Running --> Failed: Err / panic contained
    Running --> Cancelled: Cancelled mid-work
    Completed --> [*]
    Failed --> [*]
    Cancelled --> [*]
```

## 4. Platform File Access & Conversion Pipelines

```mermaid
flowchart TD
    Core["Core & Formats (DocumentSource)"] --> Local["LocalFileSource (Linux/Win/macOS)"]
    Core --> Mem["MemorySource (Tests/Buffers)"]
    Core --> FutureSAF["Future Android SAF (Phase 10, Kotlin+Compose)"]
```

```mermaid
flowchart LR
    Src["Source (Read-only)"] --> Cap["Capability Check"] --> Warn["Loss Warning"] --> Tmp["Private Temp Dir"] --> Job["Cancellable Job"] --> Val["Validate Output"] --> Dst["Save As / Export (Never Overwrite Default)"]
```

## 5. Rendering Notes
- **No default embedded WebView.**
- Markdown & text/structured views use GPUI's native `WrappedLine` + `TextRun` via `SelectableText` (char-level drag selection, double-click word, triple-click block, clickable links, inline styling).
- PDF will render bitmaps/tiles via PDFium on a dedicated worker thread into `LruByteCache`, uploaded to GPUI `PageCanvas`.
- Spreadsheets will use virtualized visible-window grids (never one widget per cell).
