# Formats: Office & OpenDocument

**Status:** **Phases G & H implemented & tested** (`crates/formats/spreadsheet` + `crates/formats/office`). Viewing-focused, not full authoring; macros in `.xlsm`/`.docm`/`.pptm` are never executed.

- **CSV / TSV (Phase G — Implemented):** RFC-4180 parser (quoted fields, escaped `""`, CRLF/LF), virtualized `uniform_list` grid, click-to-sort column headers, search jump, cell select & `Ctrl+C` copy, zoom, and atomic `Export CSV…`.
- **XLSX / XLSM & ODS (Phase G — Implemented, read-only):** pure-safe-Rust ZIP + `quick-xml` parser (reusing already-locked `flate2` + `quick-xml`; macros never executed), multi-sheet bottom tabs, shared/inline strings, boolean cells, frozen header rows (`<pane state="frozen"/>`), ODS repeated-cell/row caps (`MAX_ODS_REPEAT`), and formula/inspector bar honestly distinguishing cached values from raw formula text (`fx =...`) without claiming recalculation.
- **DOCX / DOCM, ODT & RTF (Phase H — Implemented, read-only):** two view modes toggled via `[ Original | Simple ]` in the toolbar:
  - **`Original` (default):** white archival paper sheet sized to `<w:sectPr>` page width & margins (`pgSz`/`pgMar`), preserving `word/styles.xml` `<w:docDefaults>`, mixed inline `gpui::StyledText` runs (font family, size, bold, italic, underline, strikethrough, text colour, highlight), paragraph alignment, spacing before/after, line spacing, indentation, paragraph/table-cell shading, and page breaks.
  - **`Simple`:** OmniView's serene theme-aware reading sheet for distraction-free reading.
  - RTF skips metadata groups (`\fonttbl`, `\colortbl`, `\stylesheet`, `\info`, `\*`). Does not claim full Word floating-shape/SmartArt/chart layout parity.
- **PPTX / PPTM & ODP (Phase H — Implemented, read-only):** crisp 16:9 slide stage with `◀ 1 / N ▶` + keyboard navigation, sidebar `Pages` slide list, embedded images, toggleable Speaker Notes panel, and search across slides & notes. Does not claim full PowerPoint vector/animation parity.

All archive-based formats (`docx`, `xlsx`, `pptx`, `odt`, `ods`, `odp`) must pass `omniview-document-security` Zip Slip, decompression-bomb, and XML depth checks. Disclose fidelity limitations honestly.
