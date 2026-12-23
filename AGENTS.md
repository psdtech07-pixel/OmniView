# Instructions for AI Coding Agents

You are contributing to **OmniView** — an offline-first, minimalist, multi-format document viewer with lightweight editing and local document operations.

## 1. Read the source of truth first
1. [docs/PRODUCT_SPECIFICATION.md](docs/PRODUCT_SPECIFICATION.md)
2. [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
3. [docs/TECH_STACK.md](docs/TECH_STACK.md)
4. [docs/IMPLEMENTATION_PLAN.md](docs/IMPLEMENTATION_PLAN.md)
5. [docs/decisions/ADR-0001-DESKTOP-TECHNOLOGY.md](docs/decisions/ADR-0001-DESKTOP-TECHNOLOGY.md) and [docs/decisions/ADR-0002-CORE-ARCHITECTURE.md](docs/decisions/ADR-0002-CORE-ARCHITECTURE.md)
6. [DESIGN.md](DESIGN.md), [docs/SECURITY_AND_PRIVACY.md](docs/SECURITY_AND_PRIVACY.md), [docs/TESTING_AND_QUALITY.md](docs/TESTING_AND_QUALITY.md)

## 2. Approved architecture
- **Desktop UI:** **GPUI (`=0.3.0`) + Rust** in a Cargo workspace (`apps/desktop` is the **only** crate allowed to depend on `gpui`).
- **Superseded:** Do **not** reintroduce C++20, Qt 6/QML, or CMake (`ADR-0001`).
- **Platform priority:** Linux → Windows → macOS → Android (separate future **Kotlin + Jetpack Compose** app reusing the Rust core).
- **Offline-first & safe:** No cloud services, accounts, telemetry, or default embedded WebView.

## 3. Mandatory rules
1. Follow the documented architecture; preserve working features and tests.
2. No unnecessary abstractions, placeholder crates, or unjustified dependencies.
3. No document-processing logic inside GPUI UI components; never block the UI thread.
4. Keep `unsafe_code = "deny"` unless explicitly justified and reviewed.
5. Use explicit typed errors (`thiserror` in libraries) and small cohesive APIs.
6. Write tests alongside meaningful features; never claim a feature works without running its test.
7. Never fabricate benchmarks, APIs, versions, or platform support; pin critical versions.
8. Update canonical docs when architecture, dependencies, or phase status changes.
9. Security: treat all files/archives/XML/HTML/images as untrusted; enforce `document-security` limits; block macros, scripts, and remote auto-fetching; never log passwords, contents, or unnecessary private paths; use atomic safe temp files.
10. Inspect `git status` (once initialized) and never overwrite user changes.

## 4. Required verification commands
```bash
cargo +stable fmt --all -- --check
cargo +stable clippy --workspace --all-targets --offline -- -D warnings
cargo +stable test --workspace --offline
cargo +stable build --bin omniview --offline
```
