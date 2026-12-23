//! Structured, UI-independent Markdown AST produced by the parser and sanitizer.

use std::path::PathBuf;

use omniview_document_security::UriPolicy;

/// A syntax-highlighted token span inside a code block or source line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightSpan {
    pub text: String,
    pub fg_rgb: u32,
    pub bold: bool,
    pub italic: bool,
}

/// Inline formatting span within a paragraph, heading, list item, or table cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineSpan {
    Text(String),
    Strong(String),
    Emphasis(String),
    Strikethrough(String),
    Code(String),
    Link {
        text: String,
        url: String,
        policy: UriPolicy,
    },
}

impl InlineSpan {
    pub fn plain_text(&self) -> &str {
        match self {
            Self::Text(s)
            | Self::Strong(s)
            | Self::Emphasis(s)
            | Self::Strikethrough(s)
            | Self::Code(s) => s,
            Self::Link { text, .. } => text,
        }
    }
}

/// A single item within an ordered, unordered, or task list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListItem {
    pub checked: Option<bool>,
    pub spans: Vec<InlineSpan>,
    pub children: Vec<MarkdownBlock>,
    pub source_line: usize,
}

/// Sanitized image reference with resolved local path (only when safe & contained).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageRef {
    pub alt: String,
    pub raw_url: String,
    pub policy: UriPolicy,
    pub resolved_local: Option<PathBuf>,
    pub source_line: usize,
}

/// Block-level element in a parsed Markdown document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkdownBlock {
    Heading {
        level: u8,
        text: String,
        anchor: String,
        source_line: usize,
    },
    Paragraph {
        spans: Vec<InlineSpan>,
        source_line: usize,
    },
    CodeBlock {
        language: Option<String>,
        code: String,
        source_line: usize,
    },
    BlockQuote {
        blocks: Vec<MarkdownBlock>,
        source_line: usize,
    },
    List {
        ordered: bool,
        start: u64,
        items: Vec<ListItem>,
        source_line: usize,
    },
    Table {
        headers: Vec<Vec<InlineSpan>>,
        rows: Vec<Vec<Vec<InlineSpan>>>,
        source_line: usize,
    },
    Image(ImageRef),
    HtmlBlocked {
        preview: String,
        source_line: usize,
    },
    Rule {
        source_line: usize,
    },
}

impl MarkdownBlock {
    pub fn source_line(&self) -> usize {
        match self {
            Self::Heading { source_line, .. }
            | Self::Paragraph { source_line, .. }
            | Self::CodeBlock { source_line, .. }
            | Self::BlockQuote { source_line, .. }
            | Self::List { source_line, .. }
            | Self::Table { source_line, .. }
            | Self::HtmlBlocked { source_line, .. }
            | Self::Rule { source_line } => *source_line,
            Self::Image(img) => img.source_line,
        }
    }
}
