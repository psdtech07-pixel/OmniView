# OmniView — Architecture Pointer (Superseded Draft v1.0)

> [!WARNING]
> **SUPERSEDED (2026-12-19):** The previous C++20 + Qt 6 / QML + CMake architecture draft in this file has been **superseded** by **GPUI + Rust** in [ADR-0001-DESKTOP-TECHNOLOGY.md](../decisions/ADR-0001-DESKTOP-TECHNOLOGY.md).

## Canonical Architecture Documentation

Use these authoritative documents instead:
- **System Architecture & Diagrams:** [docs/architecture/SYSTEM_ARCHITECTURE.md](../architecture/SYSTEM_ARCHITECTURE.md)
- **Technology Stack & Host Audit:** [docs/architecture/TECH_STACK.md](../architecture/TECH_STACK.md)
- **Cargo Workspace Structure:** [docs/architecture/PROJECT_STRUCTURE.md](../architecture/PROJECT_STRUCTURE.md)
- **Document Rendering Pipelines:** [docs/architecture/DOCUMENT_RENDERING.md](../architecture/DOCUMENT_RENDERING.md)
- **Platform & Android Strategy:** [docs/architecture/PLATFORM_ARCHITECTURE.md](../architecture/PLATFORM_ARCHITECTURE.md)
- **Performance Strategy:** [docs/architecture/PERFORMANCE_STRATEGY.md](../architecture/PERFORMANCE_STRATEGY.md)
- **Dependencies & Licensing:** [docs/architecture/DEPENDENCY_AND_LICENSING.md](../architecture/DEPENDENCY_AND_LICENSING.md)
- **Security & Privacy:** [docs/security/SECURITY_AND_PRIVACY.md](../security/SECURITY_AND_PRIVACY.md)

## Quick Summary
- **Desktop UI:** GPUI (`apps/desktop` only).
- **Document Core:** UI-independent Rust crates in a modular Cargo workspace.
- **Platform priority:** Linux → Windows → macOS → Android (later, separate Kotlin + Jetpack Compose app reusing the Rust core).
