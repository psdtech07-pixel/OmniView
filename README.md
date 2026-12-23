# OmniView

**Status:** Phases A–I built (Markdown, JSON/YAML/TOML/XML, PDFium reader + annotations/Undo/Redo/Organize Pages, TXT/LOG editor, Images & CBZ Comics, CSV/TSV/XLSX/ODS Spreadsheets, WordCraft DOCX/ODT & DeckCraft PPTX `Original` + `Simple` views, RTF/ODP viewer, EPUB/FB2/Offline HTML Ebook reader) — zero clippy warnings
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

## DOCX/ODT & PPTX Original View Helpers (`wordcraft-bridge`, `deckcraft-bridge`)
DOCX/ODT and PPTX `Original` views render via isolated pure-Rust helper binaries (no external Office/LibreOffice required; keeps `krilla` patches out of OmniView's main workspace lockfile):
```bash
cargo +stable build --release --manifest-path tools/wordcraft-bridge/Cargo.toml
cargo +stable build --release --manifest-path tools/deckcraft-bridge/Cargo.toml
```
