# ADR-0002: Document Source Abstraction & Future Android Strategy

**Status:** Accepted  
**Date:** 2026-12-19

---

## Context

Desktop operating systems open files through filesystem paths and native file dialogs, while Android uses Storage Access Framework (SAF) `content://` URIs with persisted permissions and stream-based access, and macOS uses security-scoped bookmarks. Assuming `std::path::PathBuf` everywhere in the Rust core would force a painful rewrite when adding Android or macOS sandboxed packaging.

## Decision

1. Define a platform-independent `DocumentSource` abstraction in `crates/document-source/` that supports:
   - Local filesystem paths (desktop).
   - Open file handles / byte streams (`Read` + optional `Seek`).
   - Memory-backed buffers (tests, embedded fixtures, piped data).
   - Future opaque platform handles (Android SAF content URIs, macOS security-scoped bookmarks).
2. Keep format modules operating on `DocumentSource` capabilities (stream read, optional seek, byte length, display metadata, read-only vs writable flag) rather than raw OS paths.
3. Explicitly defer Android implementation to Phase 10 as a **separate Kotlin + Jetpack Compose** application reusing the UI-independent Rust core crates over a narrow FFI contract.

## Consequences

- Slight upfront trait/handle design in Phase 3.
- Seamless future support for Android SAF, macOS sandboxing, and in-memory test fixtures.
- No desktop UI assumptions leak into `crates/formats/*` or `crates/core`.
- Optional local-path fast paths (e.g., `mmap` for huge log files) remain gated behind an explicit `DocumentSource::local_path() -> Option<&Path>` capability method, with streaming fallback always supported.
