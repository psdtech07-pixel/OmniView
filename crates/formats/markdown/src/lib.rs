//! OmniView offline Markdown format module (`omniview-format-markdown`).

pub mod ast;
pub mod highlight;
pub mod parser;

use std::io::Read;
use std::sync::Arc;

use omniview_core::{AppError, ErrorCategory, Result};
use omniview_document_jobs::CancellationToken;
use omniview_document_model::{
    DocumentCapabilities, DocumentMetadata, FormatId, OpenedDocument, OutlineItem, SearchMatch,
};
use omniview_document_registry::FormatFactory;
use omniview_document_source::DocumentSource;

pub use ast::{HighlightSpan, ImageRef, InlineSpan, ListItem, MarkdownBlock};
pub use highlight::highlight_code;
pub use parser::{ParsedMarkdown, parse_markdown};

/// Opened, parsed Markdown document ready for UI presentation and search.
#[derive(Debug, Clone)]
pub struct MarkdownDocument {
    pub raw_source: String,
    pub parsed: ParsedMarkdown,
    pub metadata: DocumentMetadata,
}

impl MarkdownDocument {
    /// Opens and parses a Markdown document directly from any [`DocumentSource`].
    pub fn open_from_source(source: &dyn DocumentSource) -> Result<Self> {
        let mut raw_source = String::new();
        source
            .open_read()?
            .read_to_string(&mut raw_source)
            .map_err(|err| {
                AppError::new(
                    ErrorCategory::MalformedDocument,
                    "read_markdown",
                    "document is not valid UTF-8 Markdown text",
                )
                .with_next_step("Open a UTF-8 encoded Markdown file.")
                .with_source(err)
            })?;

        let base_dir = source.local_path().and_then(|p| p.parent());
        let parsed = parse_markdown(&raw_source, base_dir);
        let metadata = DocumentMetadata {
            title: parsed
                .title
                .clone()
                .or_else(|| Some(source.display_name().to_owned())),
            byte_len: source.byte_len().or(Some(raw_source.len() as u64)),
            page_count: Some(parsed.line_count),
            ..Default::default()
        };

        Ok(Self {
            raw_source,
            parsed,
            metadata,
        })
    }
}

impl OpenedDocument for MarkdownDocument {
    fn format_id(&self) -> FormatId {
        "markdown"
    }

    fn metadata(&self) -> &DocumentMetadata {
        &self.metadata
    }

    fn capabilities(&self) -> DocumentCapabilities {
        DocumentCapabilities {
            reflowable: true,
            searchable: true,
            selectable_text: true,
            has_outline: !self.parsed.outline.is_empty(),
            ..Default::default()
        }
    }

    fn outline(&self) -> Vec<OutlineItem> {
        self.parsed.outline.clone()
    }

    fn search(&self, query: &str) -> Result<Vec<SearchMatch>> {
        let needle = query.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return Ok(Vec::new());
        }

        let mut matches = Vec::new();
        for (line_idx, line) in self.raw_source.lines().enumerate() {
            let lower = line.to_ascii_lowercase();
            if lower.contains(&needle) {
                let excerpt: String = line.trim().chars().take(120).collect();
                matches.push(SearchMatch {
                    page_index: Some(line_idx),
                    excerpt,
                    byte_offset: None,
                });
                if matches.len() >= 200 {
                    break;
                }
            }
        }
        Ok(matches)
    }
}

/// Lightweight registry factory for Markdown documents.
#[derive(Debug, Default)]
pub struct MarkdownFormatFactory;

impl FormatFactory for MarkdownFormatFactory {
    fn id(&self) -> FormatId {
        "markdown"
    }

    fn display_name(&self) -> &'static str {
        "Markdown"
    }

    fn priority(&self) -> i32 {
        20
    }

    fn matches(&self, _header: &[u8], extension_hint: Option<&str>) -> bool {
        matches!(extension_hint, Some("md" | "markdown" | "mdx" | "mkd"))
    }

    fn open(
        &self,
        source: Arc<dyn DocumentSource>,
        _password: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Box<dyn OpenedDocument>> {
        if cancel.is_cancelled() {
            return Err(AppError::new(
                ErrorCategory::Cancelled,
                "open_markdown",
                "cancelled before reading",
            ));
        }
        Ok(Box::new(MarkdownDocument::open_from_source(
            source.as_ref(),
        )?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use omniview_document_security::UriPolicy;
    use omniview_document_source::MemorySource;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn parses_gfm_outline_tables_tasks_code_and_security_rules() {
        let md = "\
# OmniView Guide

Intro with **bold**, ~~old~~, `code`, and [bad](javascript:alert(1)).

## Features

- [x] Offline first
- [ ] PDF alpha

| Name | Status |
| --- | --- |
| Markdown | Active |

```rust
fn main() { println!(\"hi\"); }
```

<script>alert('xss')</script>

![remote](https://evil.example/tracker.png)
";
        let src = MemorySource::new("guide.md", md.as_bytes().to_vec());
        let doc = MarkdownDocument::open_from_source(&src).expect("parse md");

        assert_eq!(doc.format_id(), "markdown");
        assert_eq!(doc.metadata().title.as_deref(), Some("OmniView Guide"));
        assert_eq!(doc.outline().len(), 2);
        assert_eq!(doc.outline()[1].anchor.as_deref(), Some("features"));

        assert!(doc.parsed.blocks.iter().any(|b| matches!(b, MarkdownBlock::Table { headers, rows, .. } if headers.len() == 2 && rows.len() == 1)));
        assert!(doc.parsed.blocks.iter().any(|b| matches!(b, MarkdownBlock::List { items, .. } if items.len() == 2 && items[0].checked == Some(true) && items[1].checked == Some(false))));
        assert!(doc.parsed.blocks.iter().any(|b| matches!(b, MarkdownBlock::HtmlBlocked { preview, .. } if preview.contains("script"))));
        assert!(doc.parsed.blocks.iter().any(|b| matches!(b, MarkdownBlock::Image(img) if img.policy == UriPolicy::RemoteBlocked && img.resolved_local.is_none())));

        let hits = doc.search("Markdown").expect("search");
        assert_eq!(hits.len(), 1);

        let hl = highlight_code("fn main() {}", Some("rust"), true);
        assert!(!hl.is_empty());
        assert!(!hl[0].is_empty());
    }

    #[test]
    fn enforces_local_image_containment() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("omniview-md-{stamp}"));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let img = dir.join("diagram.png");
        std::fs::write(&img, b"png").expect("write");

        let parsed = parse_markdown("![ok](diagram.png)\n\n![bad](../secret.png)", Some(&dir));
        let images: Vec<_> = parsed
            .blocks
            .iter()
            .filter_map(|b| match b {
                MarkdownBlock::Image(img) => Some(img),
                _ => None,
            })
            .collect();
        assert_eq!(images.len(), 2);
        assert!(images[0].resolved_local.is_some());
        assert!(images[1].resolved_local.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn handles_large_markdown_document() {
        let mut big = String::with_capacity(1_200_000);
        for i in 0..8000 {
            big.push_str(&format!(
                "## Section {i}\n\nParagraph text line {i} with **bold**.\n\n"
            ));
        }
        let parsed = parse_markdown(&big, None);
        assert_eq!(parsed.outline.len(), 8000);
        assert!(parsed.blocks.len() >= 16_000);
    }
}
