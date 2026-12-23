//! Security boundaries and hostile-input validation for OmniView.

use std::path::{Component, Path, PathBuf};

use omniview_core::{AppError, ErrorCategory, Result};

/// Explicit resource ceilings enforced when opening untrusted documents or archives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecurityLimits {
    pub max_document_bytes: u64,
    pub max_archive_entries: usize,
    pub max_archive_entry_bytes: u64,
    pub max_archive_total_bytes: u64,
    pub max_compression_ratio: u64,
    pub max_archive_depth: usize,
    pub max_xml_depth: usize,
    pub max_image_pixels: u64,
}

impl Default for SecurityLimits {
    fn default() -> Self {
        Self {
            max_document_bytes: 512 * 1024 * 1024,      // 512 MiB
            max_archive_entries: 10_000,                // 10k entries
            max_archive_entry_bytes: 128 * 1024 * 1024, // 128 MiB per entry
            max_archive_total_bytes: 512 * 1024 * 1024, // 512 MiB total unpacked
            max_compression_ratio: 100,                 // 100:1 bomb guard
            max_archive_depth: 4,
            max_xml_depth: 256,
            max_image_pixels: 100_000_000, // 100 MP
        }
    }
}

/// Classification for links and asset URIs found inside documents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UriPolicy {
    /// Same-document anchor (e.g., `#heading`).
    Fragment,
    /// Relative local resource path (still subject to directory containment checks).
    LocalRelative,
    /// Remote network URI (`http://`, `https://`, `//`, `ftp://`) — blocked for auto-loading.
    RemoteBlocked,
    /// Active or dangerous scheme (`javascript:`, `vbscript:`, `data:text/html`) — blocked.
    UnsafeSchemeBlocked,
}

/// Validates a raw document byte length against `limits`.
pub fn check_document_size(limits: &SecurityLimits, byte_len: u64) -> Result<()> {
    if byte_len > limits.max_document_bytes {
        return Err(AppError::new(
            ErrorCategory::SecurityLimit,
            "check_document_size",
            "document exceeds maximum configured size limit",
        )
        .with_next_step("Increase the limit explicitly only if you trust this file."));
    }
    Ok(())
}

/// Guards against Zip Slip path traversal inside untrusted archives.
pub fn validate_archive_entry_path(entry_name: &str) -> Result<()> {
    if entry_name.is_empty() || entry_name.contains('\0') {
        return Err(AppError::new(
            ErrorCategory::SecurityLimit,
            "validate_archive_entry",
            "archive contains an empty or null-byte entry path",
        ));
    }

    if entry_name.starts_with('/') || entry_name.starts_with('\\') {
        return Err(AppError::new(
            ErrorCategory::SecurityLimit,
            "validate_archive_entry",
            "archive entry uses an absolute path",
        ));
    }

    // Block Windows drive prefixes like `C:\...` even when validated on Linux.
    let bytes = entry_name.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(AppError::new(
            ErrorCategory::SecurityLimit,
            "validate_archive_entry",
            "archive entry contains a drive prefix",
        ));
    }

    for segment in entry_name.split(['/', '\\']) {
        if segment == ".." {
            return Err(AppError::new(
                ErrorCategory::SecurityLimit,
                "validate_archive_entry",
                "archive entry attempts parent-directory traversal",
            ));
        }
    }

    Ok(())
}

/// Guards against archive decompression bombs, excessive entry counts, and deep nesting.
pub fn validate_decompression_limits(
    limits: &SecurityLimits,
    entry_count: usize,
    entry_compressed_bytes: u64,
    entry_uncompressed_bytes: u64,
    total_uncompressed_bytes: u64,
    nesting_depth: usize,
) -> Result<()> {
    if nesting_depth > limits.max_archive_depth {
        return Err(AppError::new(
            ErrorCategory::SecurityLimit,
            "validate_archive",
            "archive exceeds maximum nesting depth",
        ));
    }
    if entry_count > limits.max_archive_entries {
        return Err(AppError::new(
            ErrorCategory::SecurityLimit,
            "validate_archive",
            "archive exceeds maximum entry count",
        ));
    }
    if entry_uncompressed_bytes > limits.max_archive_entry_bytes {
        return Err(AppError::new(
            ErrorCategory::SecurityLimit,
            "validate_archive",
            "archive entry exceeds maximum uncompressed size",
        ));
    }
    if total_uncompressed_bytes > limits.max_archive_total_bytes {
        return Err(AppError::new(
            ErrorCategory::SecurityLimit,
            "validate_archive",
            "archive exceeds maximum total uncompressed size",
        ));
    }
    if let Some(ratio) = entry_uncompressed_bytes.checked_div(entry_compressed_bytes) {
        if ratio > limits.max_compression_ratio {
            return Err(AppError::new(
                ErrorCategory::SecurityLimit,
                "validate_archive",
                "archive entry exceeds maximum compression ratio",
            ));
        }
    } else if entry_uncompressed_bytes > 0 {
        return Err(AppError::new(
            ErrorCategory::SecurityLimit,
            "validate_archive",
            "zero-byte compressed entry claims non-zero output",
        ));
    }
    Ok(())
}

/// Classifies a URI found in Markdown/HTML/EPUB according to offline-first security policy.
pub fn classify_uri(raw: &str) -> UriPolicy {
    let trimmed = raw.trim();
    if trimmed.starts_with('#') {
        return UriPolicy::Fragment;
    }
    if trimmed.starts_with("//") {
        return UriPolicy::RemoteBlocked;
    }

    let lower = trimmed.to_ascii_lowercase();
    for scheme in ["javascript:", "vbscript:", "data:text/html"] {
        if lower.starts_with(scheme) {
            return UriPolicy::UnsafeSchemeBlocked;
        }
    }
    for scheme in [
        "http://", "https://", "ftp://", "ftps://", "ws://", "wss://",
    ] {
        if lower.starts_with(scheme) {
            return UriPolicy::RemoteBlocked;
        }
    }
    if lower.starts_with("file:") {
        return UriPolicy::UnsafeSchemeBlocked;
    }

    UriPolicy::LocalRelative
}

/// Safely resolves a relative local asset path strictly within `base_dir`.
pub fn resolve_safe_local_relative(base_dir: &Path, relative: &str) -> Result<PathBuf> {
    if classify_uri(relative) != UriPolicy::LocalRelative {
        return Err(AppError::new(
            ErrorCategory::SecurityLimit,
            "resolve_local_asset",
            "remote or unsafe URI blocked by offline policy",
        ));
    }

    let rel_path = Path::new(relative);
    if rel_path.is_absolute() {
        return Err(AppError::new(
            ErrorCategory::SecurityLimit,
            "resolve_local_asset",
            "absolute asset path rejected",
        ));
    }

    for component in rel_path.components() {
        if matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return Err(AppError::new(
                ErrorCategory::SecurityLimit,
                "resolve_local_asset",
                "asset path traversal outside document directory rejected",
            ));
        }
    }

    let canonical_base = base_dir.canonicalize().map_err(|err| {
        AppError::new(
            ErrorCategory::Io,
            "resolve_local_asset",
            "failed to canonicalize document base directory",
        )
        .with_source(err)
    })?;
    let candidate = canonical_base
        .join(rel_path)
        .canonicalize()
        .map_err(|err| {
            AppError::new(
                ErrorCategory::Io,
                "resolve_local_asset",
                "referenced local asset could not be resolved",
            )
            .with_source(err)
        })?;

    if !candidate.starts_with(&canonical_base) {
        return Err(AppError::new(
            ErrorCategory::SecurityLimit,
            "resolve_local_asset",
            "resolved asset escapes document directory",
        ));
    }

    Ok(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn rejects_zip_slip_and_windows_paths() {
        assert!(validate_archive_entry_path("word/document.xml").is_ok());
        assert!(validate_archive_entry_path("../evil.sh").is_err());
        assert!(validate_archive_entry_path("a/../../evil.sh").is_err());
        assert!(validate_archive_entry_path("/etc/passwd").is_err());
        assert!(validate_archive_entry_path("C:\\Windows\\system32").is_err());
        assert!(validate_archive_entry_path("bad\0name").is_err());
    }

    #[test]
    fn enforces_decompression_bomb_limits() {
        let limits = SecurityLimits::default();
        assert!(validate_decompression_limits(&limits, 10, 1000, 5000, 5000, 1).is_ok());
        assert!(validate_decompression_limits(&limits, 1, 100, 50_000, 50_000, 1).is_err());
        assert!(validate_decompression_limits(&limits, 10_001, 10, 10, 10, 1).is_err());
        assert!(validate_decompression_limits(&limits, 1, 10, 10, 10, 9).is_err());
        assert!(validate_decompression_limits(&limits, 1, 0, 1024, 1024, 1).is_err());
    }

    #[test]
    fn classifies_uris_offline_first() {
        assert_eq!(classify_uri("#intro"), UriPolicy::Fragment);
        assert_eq!(classify_uri("images/logo.png"), UriPolicy::LocalRelative);
        assert_eq!(
            classify_uri("https://example.com/tracker.png"),
            UriPolicy::RemoteBlocked
        );
        assert_eq!(
            classify_uri("//cdn.example.com/a.js"),
            UriPolicy::RemoteBlocked
        );
        assert_eq!(
            classify_uri("javascript:alert(1)"),
            UriPolicy::UnsafeSchemeBlocked
        );
        assert_eq!(
            classify_uri("file:///etc/passwd"),
            UriPolicy::UnsafeSchemeBlocked
        );
    }

    #[test]
    fn resolves_only_contained_relative_assets() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("omniview-sec-{stamp}"));
        let assets = dir.join("assets");
        std::fs::create_dir_all(&assets).expect("mkdir");
        let img = assets.join("pic.png");
        std::fs::write(&img, b"png").expect("write");

        let resolved = resolve_safe_local_relative(&dir, "assets/pic.png").expect("valid asset");
        assert!(resolved.ends_with("assets/pic.png"));
        assert!(resolve_safe_local_relative(&dir, "../outside.png").is_err());
        assert!(resolve_safe_local_relative(&dir, "https://x.test/a.png").is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
