# Formats: Markdown, Structured Data, TXT & LOG

## Markdown (`omniview-format-markdown`) — Implemented (Editing via Phase B)
- `pulldown-cmark` 0.13.6 + `syntect` 5.3.0 (`default-fancy`).
- GFM tables, task lists, strikethrough, headings/outline, code syntax highlighting + copy button, **Rendered / Split / Source** modes, zoom (`50%–250%`), reading width, search, safe clickable links, char-level `SelectableText`.
- Offline guards: raw HTML omitted, remote images collapsed to quiet muted pills, local images strictly contained.
- **Phase B upgrade:** wire `document-editor` for Markdown source editing, undo/redo, find/replace, dirty state, atomic Save/Save As, and crash recovery.

## JSON & YAML (`omniview-format-structured-data`) — Implemented (Phase C + Perf Fix)
- Source editing, syntax highlighting (skipped cleanly above `256 KiB` for instant open), validation with line/column diagnostics, formatting (pretty-print JSON), collapsible tree inspection (auto-collapsed at `depth >= 1` for trees `> 120` nodes, container children capped at `500`), value copy.
- Eliminated O(N²) `to_string_pretty` serialization in tree construction; virtualized both Source and Tree panes via `gpui::uniform_list`.
- Also registers TOML & XML inspection (tree + highlight + validation, DTD/XXE blocked) using already-locked crates.

## TXT & LOG (`omniview-format-text`) — Implemented (Phase E)
- GNOME Text Editor-inspired calm monospace paper sheet with `gpui::uniform_list` virtualization.
- Automatic encoding detection (`UTF-8`, `UTF-8 BOM`, `UTF-16 LE/BE`, `Latin-1`) with live encoding cycle pill, CRLF/CR normalization, bounded `4 MiB` read-only preview mode for huge logs, line-number gutter toggle (`#`), `Wrap` toggle, subtle log severity tinting (`ERROR`/`WARN`/`DEBUG`), case-insensitive `Ctrl+F` search next/prev with active-hit scroll jump, and lightweight editing via `omniview-document-editor` (`Read | Edit`, Undo/Redo, atomic `Save`/`Save As…`, crash recovery).
