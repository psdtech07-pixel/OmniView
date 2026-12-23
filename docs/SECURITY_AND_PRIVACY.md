# OmniView — Security & Privacy

Every opened document, archive, XML/HTML payload, and image is **untrusted input**.

## Guarantees
- **100% offline core:** no accounts, telemetry, cloud sync, or automatic remote asset loading.
- **No active content:** no macros, JavaScript, PDF JS, or unsafe URI schemes (`javascript:`, `vbscript:`, `file:`, `data:text/html`). External `http://`/`https://` links open **only** on explicit user click via OS handler.
- **No sensitive logging:** `redact_path` and `redact_secret` prevent logging document contents, passwords, or private paths.
- **Archive & XML guards (`crates/document-security`):** Zip Slip (`..`, absolute paths, Windows drive prefixes, NUL bytes), entry count (10k), per-entry (128 MiB) & total (512 MiB) limits, compression ratio (100:1), nesting depth (4), XML depth (256), image pixels (100 MP).
- **Relative asset containment:** canonicalized path must remain within the document directory.
- **Safe writes & temp files:** atomic temp-file + `sync_all` + rename for sessions, saves, and recovery snapshots; clean up temp dirs on failure/cancellation.
- **No shell injection:** avoid shell strings; pass explicit argument arrays only if invoking optional external tools (e.g., LibreOffice).
- **Future isolation:** evaluate out-of-process helper isolation for PDFium and high-risk native parsers.
