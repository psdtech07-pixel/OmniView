# Contributing to OmniView

Thank you for your interest in contributing to **OmniView** — an offline-first, minimalist, multi-format document viewer built with Rust and GPUI.

Before making changes, please read [AGENTS.md](AGENTS.md) and the canonical docs under [docs/](docs/README.md).

## Development Setup

### Prerequisites (Linux)

- Rust toolchain matching [rust-toolchain.toml](rust-toolchain.toml) (`1.100.1`, Rust 2024 edition) with `rustfmt` and `clippy` components.
- System development headers for GPUI and SQLite (Debian/Ubuntu package names shown):
  - `build-essential`, `pkg-config`
  - `libwayland-dev`, `libxkbcommon-dev`, `libxkbcommon-x11-dev`
  - `libxcb1-dev`, `libxcb-render0-dev`, `libxcb-shape0-dev`, `libxcb-xfixes0-dev`
  - `libfontconfig1-dev`, `libfreetype-dev`, `libasound2-dev`, `libvulkan-dev`
  - `libsqlite3-dev`
- Optional (for PDF rendering and PDF integration tests): non-V8 `libpdfium.so` (`chromium/8218`) placed at `vendor/pdfium/lib/libpdfium.so` (or set `OMNIVIEW_PDFIUM_PATH`). See [README.md](README.md#pdfium-setup).
- Optional (for DOCX/ODT and PPTX Original views): build the isolated helper bridges under `tools/wordcraft-bridge` and `tools/deckcraft-bridge`.

## Architecture & Crate Boundaries

1. **GPUI isolation:** `apps/desktop` is the **only** crate permitted to depend on `gpui` / `gpui_platform`.
2. **UI-independent core:** Keep parsing, decoding, search, caching, security validation, and background jobs inside `crates/` and `crates/formats/`. Never block the GPUI UI thread.
3. **Desktop layout (`apps/desktop/src/`):**
   - `shell/` — window shell, header, tab bar, status bar, and initial home screen
   - `workspace/` — tab manager, workspace state, and session restoration
   - `panels/` — contextual resizable sidebar (Pages, Contents, Marks, Notes, Library)
   - `components/` — reusable buttons, tooltips, scrollbars, selectable text, editor helpers
   - `commands/` — command palette and keybindings
   - `themes/` — semantic light/dark tokens
   - `views/` — format-specific document presentation views
4. **Safety & offline-first rules:**
   - Keep `unsafe_code = "deny"` across the workspace.
   - Treat every file, archive, XML/HTML payload, and image as untrusted; enforce `omniview-document-security` limits.
   - Do not add telemetry, accounts, cloud sync, remote auto-fetching, or default embedded WebViews.
   - Never log passwords, document contents, or unnecessary private paths.
5. **Dependencies:** Prefer small, maintained, permissively licensed Rust crates (`MIT`, `Apache-2.0`, `BSD`). Do not add unnecessary crates or duplicate abstractions.

## Verification Commands

Run these before opening a pull request:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --workspace
```

If you modify `tools/wordcraft-bridge` or `tools/deckcraft-bridge` (or `crates/formats/office/src/conversion.rs`), also verify the isolated helper build(s):

```bash
cargo build --release --locked --manifest-path tools/wordcraft-bridge/Cargo.toml
cargo build --release --locked --manifest-path tools/deckcraft-bridge/Cargo.toml
```

## Pull Request Expectations

- Keep changes focused and well-scoped; avoid unrelated refactors.
- Include unit or integration tests alongside meaningful features or bug fixes.
- Update canonical documentation in `docs/` when architecture, dependencies, or format capabilities change.
- Be honest about untested platforms or live GUI steps that could not be executed in your environment.
- Never claim a feature works or a test passed without running it.
