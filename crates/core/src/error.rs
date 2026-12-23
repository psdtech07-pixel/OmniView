//! Explicit, typed error taxonomy for OmniView library crates.

use std::fmt;

use thiserror::Error;

/// Broad category used for UI presentation and diagnostic grouping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorCategory {
    Io,
    Permission,
    UnsupportedFormat,
    MalformedDocument,
    PasswordRequired,
    InvalidPassword,
    SecurityLimit,
    Cancelled,
    Platform,
    Internal,
}

impl fmt::Display for ErrorCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::Io => "I/O",
            Self::Permission => "Permission",
            Self::UnsupportedFormat => "Unsupported format",
            Self::MalformedDocument => "Malformed document",
            Self::PasswordRequired => "Password required",
            Self::InvalidPassword => "Invalid password",
            Self::SecurityLimit => "Security limit exceeded",
            Self::Cancelled => "Cancelled",
            Self::Platform => "Platform",
            Self::Internal => "Internal",
        };
        f.write_str(label)
    }
}

/// Structured application error that avoids embedding secrets or document text.
#[derive(Debug, Error)]
#[error("{category} during {operation}: {message}")]
pub struct AppError {
    category: ErrorCategory,
    operation: String,
    message: String,
    next_step: Option<String>,
    #[source]
    source: Option<Box<dyn std::error::Error + Send + Sync>>,
}

impl AppError {
    /// Creates a new structured error without an underlying cause.
    pub fn new(
        category: ErrorCategory,
        operation: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            category,
            operation: operation.into(),
            message: message.into(),
            next_step: None,
            source: None,
        }
    }

    /// Attaches an actionable suggestion for the user interface.
    pub fn with_next_step(mut self, next_step: impl Into<String>) -> Self {
        self.next_step = Some(next_step.into());
        self
    }

    /// Attaches an underlying error source.
    pub fn with_source(mut self, source: impl std::error::Error + Send + Sync + 'static) -> Self {
        self.source = Some(Box::new(source));
        self
    }

    pub fn category(&self) -> ErrorCategory {
        self.category
    }

    pub fn operation(&self) -> &str {
        &self.operation
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn next_step(&self) -> Option<&str> {
        self.next_step.as_deref()
    }
}

/// Standard Result alias for OmniView library crates.
pub type Result<T> = std::result::Result<T, AppError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_structured_error_without_hiding_category() {
        let err = AppError::new(
            ErrorCategory::UnsupportedFormat,
            "open_document",
            "no module registered for file header",
        )
        .with_next_step("Open a supported PDF or Markdown file.");

        assert_eq!(err.category(), ErrorCategory::UnsupportedFormat);
        assert_eq!(err.operation(), "open_document");
        assert_eq!(
            err.to_string(),
            "Unsupported format during open_document: no module registered for file header"
        );
        assert_eq!(
            err.next_step(),
            Some("Open a supported PDF or Markdown file.")
        );
    }
}
