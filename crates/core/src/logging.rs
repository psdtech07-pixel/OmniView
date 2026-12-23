//! Privacy-safe logging helpers ensuring secrets and private paths are never emitted verbatim.

use std::path::Path;

/// Lightweight diagnostic event metadata suitable for future diagnostic export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEvent {
    pub category: &'static str,
    pub message: String,
}

impl LogEvent {
    pub fn info(category: &'static str, message: impl Into<String>) -> Self {
        let event = Self {
            category,
            message: message.into(),
        };
        tracing::info!(category = event.category, "{}", event.message);
        event
    }
}

/// Returns only the file extension (or `<file>`), never exposing private directory structures or filenames.
pub fn redact_path(path: &Path) -> String {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some(ext) if !ext.is_empty() && ext.len() <= 16 => format!("<redacted>.{ext}"),
        _ => "<redacted>".to_owned(),
    }
}

/// Replaces any secret/password string with a fixed placeholder.
pub fn redact_secret(_secret: &str) -> &'static str {
    "<secret>"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_full_paths_to_extension_only() {
        assert_eq!(
            redact_path(Path::new("/home/alice/private/tax-2026.pdf")),
            "<redacted>.pdf"
        );
        assert_eq!(redact_path(Path::new("/home/alice/secret")), "<redacted>");
    }

    #[test]
    fn never_returns_secret_contents() {
        assert_eq!(redact_secret("hunter2"), "<secret>");
    }
}
