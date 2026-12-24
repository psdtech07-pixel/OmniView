//! Lazy document format registry and safe header-based format resolution.

use std::io::Read;
use std::sync::Arc;

use omniview_core::{AppError, ErrorCategory, Result};
use omniview_document_jobs::CancellationToken;
use omniview_document_model::{FormatId, OpenedDocument};
use omniview_document_security::{SecurityLimits, check_document_size};
use omniview_document_source::DocumentSource;

/// Maximum header bytes read for magic-byte format sniffing.
pub const MAX_SNIFF_BYTES: usize = 4096;

/// Lightweight descriptor/factory registered at startup without loading heavy engines.
pub trait FormatFactory: Send + Sync {
    /// Stable identifier (e.g., `"pdf"`, `"markdown"`).
    fn id(&self) -> FormatId;

    /// Human-readable display name.
    fn display_name(&self) -> &'static str;

    /// Resolution priority (higher wins when multiple factories match).
    fn priority(&self) -> i32 {
        0
    }

    /// Returns `true` if `header` bytes alone unambiguously identify this format.
    ///
    /// Used before extension fallback so valid magic bytes win over wrong or missing extensions.
    fn matches_magic(&self, _header: &[u8]) -> bool {
        false
    }

    /// Returns `true` if this factory can handle the given header bytes and extension hint.
    fn matches(&self, header: &[u8], extension_hint: Option<&str>) -> bool;

    /// Opens the document lazily using `source`.
    fn open(
        &self,
        source: Arc<dyn DocumentSource>,
        password: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Box<dyn OpenedDocument>>;
}

/// Registry holding lightweight format factories in priority order.
#[derive(Default)]
pub struct FormatRegistry {
    factories: Vec<Arc<dyn FormatFactory>>,
    limits: SecurityLimits,
}

impl std::fmt::Debug for FormatRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ids: Vec<FormatId> = self.factories.iter().map(|fac| fac.id()).collect();
        f.debug_struct("FormatRegistry")
            .field("formats", &ids)
            .finish()
    }
}

impl FormatRegistry {
    pub fn new(limits: SecurityLimits) -> Self {
        Self {
            factories: Vec::new(),
            limits,
        }
    }

    /// Registers a factory and keeps registry sorted by descending priority.
    pub fn register(&mut self, factory: Arc<dyn FormatFactory>) {
        self.factories.push(factory);
        self.factories
            .sort_by_key(|f| std::cmp::Reverse(f.priority()));
    }

    pub fn registered_ids(&self) -> Vec<FormatId> {
        self.factories.iter().map(|f| f.id()).collect()
    }

    /// Reads a bounded header slice from `source` and returns the highest-priority matching factory.
    pub fn resolve(&self, source: &dyn DocumentSource) -> Result<Arc<dyn FormatFactory>> {
        if let Some(len) = source.byte_len() {
            check_document_size(&self.limits, len)?;
        }

        let header = read_header(source)?;
        let ext = source.extension_hint();

        // Prefer authoritative content signatures over filename extensions so renamed or
        // extensionless files still route to the correct engine.
        self.factories
            .iter()
            .find(|factory| factory.matches_magic(&header))
            .or_else(|| {
                self.factories
                    .iter()
                    .find(|factory| factory.matches(&header, ext))
            })
            .cloned()
            .ok_or_else(|| {
                AppError::new(
                    ErrorCategory::UnsupportedFormat,
                    "resolve_format",
                    "no registered format module matches this document",
                )
                .with_next_step("Open a supported document format or install a format module.")
            })
    }

    /// Resolves and opens a document, enforcing security limits and cooperative cancellation.
    pub fn open(
        &self,
        source: Arc<dyn DocumentSource>,
        password: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Box<dyn OpenedDocument>> {
        if cancel.is_cancelled() {
            return Err(AppError::new(
                ErrorCategory::Cancelled,
                "open_document",
                "document open cancelled before start",
            ));
        }
        let factory = self.resolve(source.as_ref())?;
        if cancel.is_cancelled() {
            return Err(AppError::new(
                ErrorCategory::Cancelled,
                "open_document",
                "document open cancelled after format resolution",
            ));
        }
        factory.open(source, password, cancel)
    }
}

fn read_header(source: &dyn DocumentSource) -> Result<Vec<u8>> {
    let mut reader = source.open_read()?;
    let mut buf = vec![0u8; MAX_SNIFF_BYTES];
    let read = reader.read(&mut buf).map_err(|err| {
        AppError::new(
            ErrorCategory::Io,
            "sniff_header",
            "failed to read document header",
        )
        .with_source(err)
    })?;
    buf.truncate(read);
    Ok(buf)
}
