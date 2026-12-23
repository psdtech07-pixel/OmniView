//! Format-neutral domain contracts shared across OmniView format modules and UIs.

use omniview_core::Result;

/// Identifier for a registered document format (e.g., `"pdf"`, `"markdown"`).
pub type FormatId = &'static str;

/// Explicit capability flags declared by each opened document.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DocumentCapabilities {
    pub paginated: bool,
    pub reflowable: bool,
    pub tabular: bool,
    pub searchable: bool,
    pub selectable_text: bool,
    pub has_outline: bool,
    pub supports_password: bool,
}

/// Format-neutral metadata extracted when a document opens.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocumentMetadata {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub page_count: Option<usize>,
    pub byte_len: Option<u64>,
    pub is_encrypted: bool,
}

/// Hierarchical navigation entry (PDF bookmarks, Markdown headings, EPUB TOC).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineItem {
    pub title: String,
    pub page_index: Option<usize>,
    pub anchor: Option<String>,
    pub children: Vec<OutlineItem>,
}

/// Single in-document search match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchMatch {
    pub page_index: Option<usize>,
    pub excerpt: String,
    pub byte_offset: Option<usize>,
}

/// Format-independent handle representing an opened document.
pub trait OpenedDocument: Send + Sync {
    /// Returns the format identifier that opened this document.
    fn format_id(&self) -> FormatId;

    /// Returns extracted document metadata.
    fn metadata(&self) -> &DocumentMetadata;

    /// Returns the capability set supported by this document instance.
    fn capabilities(&self) -> DocumentCapabilities;

    /// Returns outline/TOC entries when supported.
    fn outline(&self) -> Vec<OutlineItem> {
        Vec::new()
    }

    /// Searches document content for `query` when supported.
    fn search(&self, _query: &str) -> Result<Vec<SearchMatch>> {
        Ok(Vec::new())
    }
}
