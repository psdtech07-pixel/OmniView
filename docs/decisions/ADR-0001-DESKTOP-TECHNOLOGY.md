# ADR-0001: Desktop Technology Selection — GPUI + Rust

**Status:** Accepted  
**Date:** 2026-12-19  
**Supersedes:** Draft v1.0 C++20 + Qt 6 / QML + CMake desktop architecture

---

## Context

OmniView is an offline-first, local-first, minimalist, performance-conscious multi-format document viewer and local conversion workspace. It prioritizes:
- Fast document opening and smooth reading/navigation (PDF, Markdown, and later DOCX, XLSX, PPTX, EPUB, images, text/logs, structured data, HTML, comics).
- Calm, modern developer-tool visual quality inspired by Zed, Linear, and Raycast.
- Low memory and CPU overhead with lazy-loaded format engines.
- Strong memory safety when parsing untrusted local documents and archives.
- Linux-first desktop development (including CachyOS/Arch), followed by Windows and macOS, with Android deferred to a separate native UI reusing the core.
- Implementation primarily by AI coding agents, requiring strong compile-time guarantees, explicit module boundaries, and reproducible builds.

The initial draft documentation proposed C++20 + Qt 6 / QML + CMake. Before any production source code was written, the framework decision was revisited and finalized as **GPUI + Rust**.

## Options Considered

1. **C++20 + Qt 6 / QML + CMake (Previous Draft)**
   - *Pros:* Mature widgets, printing, accessibility, and system libraries installed on Linux; proven desktop and Android tooling.
   - *Cons:* Higher CMake/MOC/QML boilerplate, manual memory-safety burden on untrusted parsers, slower visual iteration for a custom minimalist UI, and heavier licensing surface across Qt modules.
2. **Tauri 2.0 (Rust + OS WebView)**
   - *Pros:* Fast HTML/CSS UI development, permissive license, built-in mobile story.
   - *Cons:* Relies on system WebView (`WebKitGTK` on Linux) with separate renderer/GPU process memory, Wayland/NVIDIA/driver quirks across Linux distros, and increased XSS/CSP hardening burden when rendering untrusted Markdown/HTML.
3. **Slint + Rust**
   - *Pros:* Very small native runtime and memory-safe backend.
   - *Cons:* Smaller widget ecosystem for selectable rich text, large virtualized grids, and complex document layouts; dual-license terms require commercial or attribution review.
4. **GPUI + Rust (Selected)**
   - *Pros:* Apache-2.0 licensed, GPU-accelerated hybrid immediate/retained-mode Rust UI framework built for Zed; native Wayland/X11 (Linux), DirectX 11 (Windows), and Metal (macOS); AccessKit accessibility integration; single Cargo workspace with strong compile-time safety and zero embedded WebView.
   - *Cons:* Evolving API requiring pinned version/revision; higher DIY engineering for complex document UI controls (PDF selection overlays, virtualized spreadsheet grids, printing, CJK/IME); weaker performance on software-emulated GPUs/VMs without hardware acceleration.

## Decision

Adopt **GPUI + Rust** in a modular **Cargo workspace** as the desktop architecture for OmniView.

Key architectural constraints:
- All document-processing, parsing, rendering coordination, caching, search, security, and conversion crates **must not depend on GPUI**.
- Pin the exact `gpui` crate version or Git revision in `Cargo.toml` and `Cargo.lock` once Phase 0 verifies the target revision on Linux.
- Treat Android as a **separate future native app** (Kotlin + Jetpack Compose) calling reusable Rust core crates through an explicit FFI boundary, not sharing the desktop GPUI UI.
- Do not embed a WebView as the default document renderer.

## Consequences

### Positive
- Memory-safe Rust parsing for untrusted documents and archives.
- Single build/test toolchain (`cargo build`, `cargo test`, `clippy`, `rustfmt`).
- High-refresh GPU-accelerated desktop rendering suited to minimalist design.
- Permissive Apache-2.0 core UI framework license.
- Clean UI-independent Rust core reusable on Windows, macOS, and future Android.

### Negative / Risks to Mitigate
- **API churn:** Pin GPUI revision and isolate GPUI calls inside `apps/desktop` only.
- **Linux GPU & driver quirks:** Verify Vulkan/EGL/Wayland/X11 behavior on reference hardware and document software-GPU limitations.
- **IME / CJK text input & printing:** Plan explicit investigation and platform adapters rather than assuming built-in toolkit parity with Qt/GTK.
- **GPU texture memory:** Enforce bounded page/image caches and tiled/incremental rendering for large PDFs and high-res images.
- **PDFium native library:** `pdfium-render` uses late binding and does not ship native PDFium binaries; packaging must supply pinned platform binaries.

## Validation Status

- **Host environment verified (2026-12-19):** CachyOS Linux (`x86_64`), `rustc 1.100.1`, `cargo 1.100.1`, `clippy`, `rustfmt`, Wayland/XCB/xkbcommon/Vulkan/Fontconfig/FreeType/HarfBuzz/OpenSSL/SQLite3/zstd development packages present.
- **Pending Phase 0 verification:** Pin exact `gpui` version/revision, verify clean `cargo build` and window launch on CachyOS (Wayland + X11), and validate `pdfium-render` with a pinned `libpdfium.so`.
