# OmniView — Visual and Interaction Design System

**Status:** Approved design direction v3.0 (GPUI Desktop)  
**Design character:** Calm, archival, reading-first, versatile  
**Design philosophy:** **GNOME Papers simplicity + KDE Okular functionality** — with OmniView's own warm paper-and-ink visual identity (never a Zed/VS Code IDE clone, and never a pixel-for-pixel GNOME or KDE copy)

---

## 1. Design Vision

Reading is the default experience. OmniView separates **quiet archival chrome** from a **crisp, elevated document sheet** resting on a warm desk backdrop. Advanced tools (editing, formatting, properties, tab management, annotations in Phase D) stay one click away through contextual controls, segmented pills, overflow menus (`⋯`), and the command palette (`Ctrl+K`) without permanently crowding the viewport.

## 2. Design Principles

1. **Reading first:** The document sheet visually dominates; chrome recedes until needed.
2. **Desk vs. sheet contrast:** Every rendered document sits on a `paper` surface framed by a quiet `window_background` desk.
3. **Progressive disclosure:** Core view/zoom controls live in compact segmented pills; secondary actions live in `⋯`, the command palette, and contextual sidebar tabs.
4. **Format-aware shell:** One unified header and tab strip hosts distinct format layouts (reading sheet, split editor, tree inspector, future PDF page canvas, spreadsheet grid, slide deck, image canvas, comic spread).
5. **No developer clutter:** Status bars show human reading metadata (filename, format, save state, section/read time, cursor line/col only while editing).
6. **Accessible & keyboard-first:** Comprehensive shortcuts (`Ctrl+I` Properties, `Ctrl+E` Edit, `Ctrl+F` Find, `Ctrl+K` Commands), visible focus, readable contrast in both Light and Dark themes, no color-only state indicators.
7. **Platform-appropriate UX:** Desktop UI uses **GPUI (`=0.3.0`)** (Linux → Windows → macOS). Future Android UI is a separate **Kotlin + Jetpack Compose** app reusing the Rust core.

## 3. Visual Language & Tokens

Centralized in `apps/desktop/src/themes/mod.rs` (views must never hardcode hex colors):

| Token | Role | Light (Warm Stone & Paper) | Dark (Warm Charcoal & Sheet) |
|---|---|---|---|
| `window_background` | Desk backdrop behind sheets | `#eceae3` | `#161618` |
| `paper` | Document sheet, active tab, popovers | `#fdfcf9` | `#202024` |
| `surface` | Header bar, toolbar, sidebar | `#f5f3ee` | `#1a1a1e` |
| `surface_raised` | Hover fill, subtle active pill | `#e4e1d9` | `#2b2b31` |
| `surface_sunken` | Segmented pill well, source/code wells | `#efede6` | `#131316` |
| `text_primary` | Headings & primary reading ink | `#1e2022` | `#e8e6e1` |
| `text_secondary` | Secondary labels & UI prose | `#52565d` | `#a8a59e` |
| `text_disabled` | Quiet captions, line numbers, shortcuts | `#828489` | `#72706b` |
| `border_subtle` | Delicate structural hairline | `#d8d5cc` | `#2e2e34` |
| `accent` | **OmniView Ink Teal** | `#1e6478` | `#6db6cb` |
| `accent_soft` | Subtle active tint / brand mark fill | `#dcebf0` | `#1f3a43` |
| `selection` | Text selection highlight | `#c9e2ea` | `#23444f` |

Rules:
- Keep PDF page colors authentic in dark mode unless the user explicitly toggles inversion (Phase D).
- Avoid excessive borders, nested rounded cards, and ornamental shadows.

## 4. Application Layout & Component Hierarchy

```text
┌───────────────────────────────────────────────────────────────────┐
│ Header (44px): [◧] [Mark]  ( Tab A • | Tab B ) [+]    [Find][☾][⋯]│
├───────────────────────────────────────────────────────────────────┤
│ Contextual Bar (38px, active doc only):                           │
│   [Read | Split | Source]      [− | 100% | +]    [Normal][☆][Edit]│
├───────────────┬───────────────────────────────────────────────────┤
│ Sidebar       │                                                   │
│ (resizable)   │              Warm desk backdrop                   │
│ [Contents |   │       ┌───────────────────────────────┐           │
│  Library]     │       │                               │           │
│  (PDF adds:   │       │         Document Sheet        │           │
│   Pages/Marks/│       │        (paper surface)        │           │
│   Notes)      │       │                               │           │
│               │       └───────────────────────────────┘           │
├───────────────┴───────────────────────────────────────────────────┤
│ Status (24px, active doc only): README.md · MD · Saved   4 min · 100%│
└───────────────────────────────────────────────────────────────────┘
```

- **Welcome / Library Start Screen (no tabs):** Hides contextual bar and status bar; centers the OmniView mark, `Open Document` primary button, drag-drop hint, and clickable **Pinned & Recent** sheet.
- **Tabs:** Lifted `paper` pill with subtle bottom accent rule, unsaved dot (`•`), middle-click/button close, drag-and-drop reorder, duplicate/reopen closed, and atomic session restore.
- **Sidebar (`apps/desktop/src/sidebar/mod.rs`):** Drag-resizable (`196–400px`), collapsible (`Ctrl+B`), contextual panel switcher (`SidebarSection`: `Contents`, `Library`, plus Phase D `Thumbnails`/`Bookmarks`/`Annotations`).
- **Popovers:** `⋯` overflow menu (Save As, Undo/Redo, Format, Copy, Properties, Fullscreen, Commands, Close Other Tabs), **Document Properties (`Ctrl+I`)**, and **Command Palette (`Ctrl+K`)**.

## 5. Format-Aware Layouts

- **Markdown:** Reading-first `paper` sheet (generous margins, `15px` / `1.68` prose, clear H1–H4 rhythm, end-of-doc footer), `Read | Split | Source` pill, zoom pill `50–250%`, reading width (`Normal`/`Wide`), inline `Edit` toggle, conditional primary `Save`.
- **JSON / YAML / TOML / XML:** `Tree | Split | Source` pill, compact validity pill, `Tree` rendered on a clean `paper` sheet, `Format` button, `Undo`/`Redo` revealed while editing.
- **PDF (Phase D, Okular-inspired):** Adds `Pages`, `Contents`, `Marks`, and `Notes` sidebar tabs; page nav, zoom/fit, single/continuous/facing/book/RTL layouts, selection/area copy, annotations, rotation, forms, password handling, and signature inspection (never marking unverified signatures as verified).
- **Office, Spreadsheets, Presentations, Ebooks, Images, Comics (Phases E–I):** Each gets its own tailored canvas (page-oriented, virtualized grid, slide deck, reflowable book, pan/zoom image canvas, comic spread).

## 6. Default Keyboard Shortcuts

| Action | Default Shortcut |
|---|---|
| Open Document | `Ctrl+O` |
| Command Palette | `Ctrl+K` / `Ctrl+Shift+P` |
| Document Properties | `Ctrl+I` |
| Find in Document | `Ctrl+F` |
| Toggle Edit Mode | `Ctrl+E` |
| Save / Save As | `Ctrl+S` / `Ctrl+Shift+S` |
| Undo / Redo | `Ctrl+Z` / `Ctrl+Shift+Z` |
| Format Structured Data | `Ctrl+Shift+F` |
| Zoom In / Out / Reset | `Ctrl+=` / `Ctrl+-` / `Ctrl+0` |
| Toggle Sidebar | `Ctrl+B` |
| Toggle Favorite / Pin | `Ctrl+D` |
| Close / Reopen Tab | `Ctrl+W` / `Ctrl+Shift+T` |
| Next / Previous Tab | `Ctrl+Tab` / `Ctrl+Shift+Tab` |
| Fullscreen | `F11` |
| Quit | `Ctrl+Q` |

## 7. Accessibility & States

- Explicit **Empty/Library, Loading, Error, Missing-File, Unsupported** states styled consistently on the `paper` sheet.
- High-contrast warm ink on paper in both Light and Dark themes; non-color-only state cues (`•` unsaved dot + `"Unsaved changes"` text, `Valid` / `Line X` labels).
- Keyboard-only navigation across palette, overlays (`Esc` closes), search (`Enter`/`↑`/`↓`), tabs, and editing.
- Future `AccessKit` labeling pass tracked in [docs/IMPLEMENTATION_PLAN.md](docs/IMPLEMENTATION_PLAN.md).
