# Security Policy

OmniView is an offline-first document viewer. Every opened document, archive, XML/HTML payload, and image is treated as **untrusted input**.

## Supported Versions

OmniView is currently in active alpha development (`0.1.0-alpha.0`). Security fixes target the latest commit on `main`.

## Reporting a Vulnerability

Please **do not** disclose security vulnerabilities in public GitHub issues.

Once the public repository is hosted on GitHub, use **GitHub Private Vulnerability Reporting** (`Security` tab → **Report a vulnerability**) so reports can be triaged privately. *(The repository maintainer should enable Private Vulnerability Reporting in repository settings and may add a dedicated security contact address here when ready.)*

When reporting, please include:

- A concise description of the issue and its potential impact.
- Minimal reproduction steps (prefer a synthetic file; do **not** send private or sensitive documents).
- The commit hash, OS/platform, and whether optional native libraries (`libpdfium.so`, `wordcraft-bridge`, `deckcraft-bridge`) were involved.

## Security Boundaries & Guarantees

For full details, see [docs/SECURITY_AND_PRIVACY.md](docs/SECURITY_AND_PRIVACY.md). Key guarantees:

- No accounts, telemetry, cloud sync, or automatic remote network requests.
- Macros, JavaScript, PDF JS, and unsafe URI schemes (`javascript:`, `vbscript:`, `file:`, `data:text/html`) are blocked.
- Archive Zip-Slip checks, decompression-bomb limits, XML depth limits, DOCTYPE/DTD blocking, and image pixel caps are enforced via `crates/document-security`.
- Atomic file replacement is used for saves, sessions, and recovery snapshots.
- Sensitive paths, passwords, and document contents are redacted from logs.
