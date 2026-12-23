# OmniView — Implementation Plan Pointer (Superseded Draft v1.0)

> [!WARNING]
> **UPDATED (2026-12-19):** The prior Draft v1.0 C++20/Qt 6 implementation checklist has been superseded by the canonical 10-phase GPUI + Rust roadmap in [docs/implementation/IMPLEMENTATION_ROADMAP.md](../implementation/IMPLEMENTATION_ROADMAP.md).

## Canonical Planning Documents
- **Phased Roadmap (Phase 0 → Phase 10):** [docs/implementation/IMPLEMENTATION_ROADMAP.md](../implementation/IMPLEMENTATION_ROADMAP.md)
- **Prioritized Backlog & Risk Register:** [docs/implementation/TECHNICAL_BACKLOG.md](../implementation/TECHNICAL_BACKLOG.md)
- **Testing Strategy:** [docs/testing/TESTING_STRATEGY.md](../testing/TESTING_STRATEGY.md)

## Current Status
- **Phase 1 (Foundation):** Cargo workspace (`apps/desktop`, `crates/core`, `crates/platform`) pinned to `gpui = "=0.3.0"` and `gpui_platform = "=0.3.0"` builds, passes `fmt`, `clippy -D warnings`, and `cargo test --workspace` (7/7 tests).
- **Next Recommended Phase:** **Phase 2 — Desktop Workspace** (tabs, drag-and-drop, command palette, file picker, SQLite recents/favorites, atomic session restore) plus remaining Phase 0 PDFium/Markdown spikes.
