# OmniView

**Status:** Phases A–I built (Markdown, JSON/YAML/TOML/XML, PDFium reader + annotations/Undo/Redo/Organize Pages, TXT/LOG editor, Images & CBZ Comics, CSV/TSV/XLSX/ODS Spreadsheets, WordCraft-backed DOCX/ODT `Original` + `Simple`, RTF & PPTX/ODP Office viewer, EPUB/FB2/Offline HTML Ebook reader) — 70/70 tests passing, zero clippy warnings
**Identity:** Offline-first, minimalist, multi-format document viewer with lightweight editing and local document operations  
**Stack:** **GPUI (`=0.3.0`) + Rust** (Cargo workspace, Rust 2024, `unsafe_code = "deny"`)  
**Platforms:** Linux (primary) → Windows → macOS → Android (separate future Kotlin + Jetpack Compose app reusing Rust core)

## Quick Launch
```bash
./start.sh            # build (if needed) and launch debug build
./start.sh --release  # build (if needed) and launch release build
```

## Documentation
Start at [docs/README.md](docs/README.md) for the single canonical documentation set (`PRODUCT_SPECIFICATION.md`, `ARCHITECTURE.md`, `TECH_STACK.md`, `IMPLEMENTATION_PLAN.md`, `TESTING_AND_QUALITY.md`, `SECURITY_AND_PRIVACY.md`, `DEPENDENCIES_AND_LICENSING.md`, `formats/*`, `decisions/*`). Visual standards live in [DESIGN.md](DESIGN.md); agent rules live in [AGENTS.md](AGENTS.md).

## Quality Gates
```bash
cargo +stable fmt --all -- --check
cargo +stable clippy --workspace --all-targets --offline -- -D warnings
cargo +stable test --workspace --offline
cargo +stable build --bin omniview --offline
```

## DOCX & ODT Original View Helper (`wordcraft-bridge`)
DOCX and ODT `Original` views render via the isolated pure-Rust helper binary under `tools/wordcraft-bridge` (no external Office/LibreOffice required, keeps WordCraft's `krilla` patch out of OmniView's main workspace lockfile):
```bash
cargo +stable build --release --manifest-path tools/wordcraft-bridge/Cargo.toml
```
