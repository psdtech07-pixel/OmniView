# OmniView — Testing & Quality

## Mandatory Quality Gates
```bash
cargo +stable fmt --all -- --check
cargo +stable clippy --workspace --all-targets --offline -- -D warnings
cargo +stable test --workspace --offline
cargo +stable build --bin omniview --offline
```

## Test Layers
- **Unit tests:** per-crate `#[cfg(test)]` covering errors, IDs, redaction, paths, session atomic writes, SQLite history ordering, `DocumentSource`, LRU cache eviction, security guards, job cancellation/panic containment, editor undo/redo/find/replace/atomic save/recovery, Markdown parsing/sanitization, JSON/YAML validation/formatting/tree, and GPUI text selection helpers.
- **Integration tests:** `crates/document-registry/tests/fake_module.rs` proving lazy loading, sniffing, async open, limits, and errors.
- **Fixtures (progressive):** small/large/encrypted/malformed PDFs, complex Markdown, invalid JSON/YAML, large TXT/LOG, spreadsheets, corrupt/malicious archives.
- **Live GUI checks:** scrolling, zoom, themes, drag-select/copy, links, command palette, file picker, drag-drop, Save/Save As — note explicitly whenever not executed in headless shells.

## Performance Targets (Initial, Not Yet Benchmarked)
Cold start < 1.5s, warm < 0.8s, idle RSS ~60–120 MB (verify USS vs. Vulkan driver RSS separately), zero UI-thread blocking, bounded caches, lazy engine loading.
