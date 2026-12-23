# OmniView — Product Requirements Pointer (Superseded Draft v1.0)

> [!WARNING]
> **UPDATED (2026-12-19):** The prior Draft v1.0 PRD targeting C++20 + Qt 6 / QML has been replaced by the canonical GPUI + Rust specification in [docs/product/PRODUCT_SPECIFICATION.md](../product/PRODUCT_SPECIFICATION.md).

## Key Updated Decisions
- **Desktop stack:** **GPUI + Rust** (Cargo workspace) — see [ADR-0001](../decisions/ADR-0001-DESKTOP-TECHNOLOGY.md).
- **Platform priority:** **Linux → Windows → macOS → Android** (separate future Kotlin + Jetpack Compose app reusing the Rust core) — see [ADR-0002](../decisions/ADR-0002-DOCUMENT-SOURCE-AND-ANDROID-STRATEGY.md).
- **Alpha scope:** Workspace shell + **PDF** (PDFium candidate) + **Markdown** (GFM, rendered/source/split, offline-only).
- **Post-Alpha:** DOCX, XLSX, PPTX, EPUB, images, text/logs, structured data, offline HTML, CBZ/CBR, and local conversion.
- **Visual direction:** Calm, minimalist developer-tool aesthetic inspired by Zed, Linear, and Raycast — see [DESIGN.md](../../DESIGN.md).

See [docs/product/PRODUCT_SPECIFICATION.md](../product/PRODUCT_SPECIFICATION.md) for the complete, authoritative requirements.
