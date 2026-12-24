## Summary

<!-- Briefly explain what this PR changes and why. -->

## Type of change

- [ ] Bug fix
- [ ] New feature or format improvement
- [ ] UI / UX polish
- [ ] Refactor / cleanup
- [ ] Documentation / CI

## Checklist

- [ ] Follows crate boundaries (`apps/desktop` is the only crate depending on `gpui`; no document parsing inside UI components).
- [ ] Keeps `unsafe_code = "deny"` and does not block the UI thread.
- [ ] Offline-first & security guards respected (`omniview-document-security`, no remote asset auto-fetching or active scripts).
- [ ] Updated canonical docs if architecture, dependencies, or supported formats changed.
- [ ] Verified locally:
  - [ ] `cargo fmt --all -- --check`
  - [ ] `cargo clippy --workspace --all-targets -- -D warnings`
  - [ ] `cargo test --workspace`
  - [ ] `cargo build --workspace`
  - [ ] Helper bridges built if `tools/` or `crates/formats/office` changed.

## Screenshots / Testing Notes

<!-- For UI changes, attach before/after screenshots if applicable. -->
<!-- Be explicit about any untested platforms or live GUI steps. -->
