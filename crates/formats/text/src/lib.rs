//! UI-independent TXT & LOG reader with automatic encoding detection,
//! chunked bounded loading for huge logs, and fast line-based search.

use std::io::Read;
use std::sync::Arc;

use omniview_core::{AppError, ErrorCategory, Result};
use omniview_document_jobs::CancellationToken;
use omniview_document_model::{
    DocumentCapabilities, DocumentMetadata, FormatId, OpenedDocument, SearchMatch,
};
use omniview_document_registry::FormatFactory;
use omniview_document_source::DocumentSource;

/// Maximum bytes eagerly loaded into the editable buffer (`4 MiB`).
/// Files larger than this open as a fast, bounded read-only streaming window.
pub const MAX_EDITABLE_TEXT_BYTES: usize = 4 * 1024 * 1024;
/// Maximum search hits collected per query.
pub const MAX_TEXT_SEARCH_HITS: usize = 500;

/// Supported text encodings for TXT and LOG documents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextEncoding {
    #[default]
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Latin1,
}

impl TextEncoding {
    pub const ALL: &'static [Self] = &[
        Self::Utf8,
        Self::Utf8Bom,
        Self::Utf16Le,
        Self::Utf16Be,
        Self::Latin1,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Latin1 => "Latin-1",
        }
    }

    pub const fn next(self) -> Self {
        match self {
            Self::Utf8 => Self::Utf8Bom,
            Self::Utf8Bom => Self::Utf16Le,
            Self::Utf16Le => Self::Utf16Be,
            Self::Utf16Be => Self::Latin1,
            Self::Latin1 => Self::Utf8,
        }
    }
}

/// Distinguishes editable plain-text files from read-first log files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKind {
    Plain,
    Log,
}

impl TextKind {
    pub fn from_extension(ext: Option<&str>) -> Option<Self> {
        match ext.map(|e| e.to_ascii_lowercase()).as_deref() {
            Some("log" | "out" | "syslog") => Some(Self::Log),
            Some("txt" | "text" | "cfg" | "conf" | "ini" | "env" | "csv" | "tsv" | "license") => {
                Some(Self::Plain)
            }
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Plain => "TXT",
            Self::Log => "LOG",
        }
    }
}

/// Typed errors produced by the plain-text decoder.
#[derive(Debug, thiserror::Error)]
pub enum TextError {
    #[error("failed to read text file: {0}")]
    Io(String),
}

/// Detects the most likely encoding of `bytes` without failing on arbitrary binary-ish logs.
pub fn detect_encoding(bytes: &[u8]) -> TextEncoding {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return TextEncoding::Utf8Bom;
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return TextEncoding::Utf16Le;
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return TextEncoding::Utf16Be;
    }
    if std::str::from_utf8(bytes).is_ok() {
        TextEncoding::Utf8
    } else {
        TextEncoding::Latin1
    }
}

/// Decodes raw bytes using `encoding`, never panicking on malformed sequences.
pub fn decode_bytes(bytes: &[u8], encoding: TextEncoding) -> String {
    match encoding {
        TextEncoding::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
        TextEncoding::Utf8Bom => {
            let sliced = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
            String::from_utf8_lossy(sliced).into_owned()
        }
        TextEncoding::Utf16Le => {
            let sliced = bytes.strip_prefix(&[0xFF, 0xFE]).unwrap_or(bytes);
            let units: Vec<u16> = sliced
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect();
            String::from_utf16_lossy(&units)
        }
        TextEncoding::Utf16Be => {
            let sliced = bytes.strip_prefix(&[0xFE, 0xFF]).unwrap_or(bytes);
            let units: Vec<u16> = sliced
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes(*c))
                .collect();
            String::from_utf16_lossy(&units)
        }
        TextEncoding::Latin1 => bytes.iter().map(|&b| b as char).collect(),
    }
}

/// Normalizes CRLF/CR line endings cleanly to LF for display/editing.
pub fn normalize_newlines(input: &str) -> String {
    if !input.contains('\r') {
        return input.to_owned();
    }
    input.replace("\r\n", "\n").replace('\r', "\n")
}

/// Searches `text` line-by-line (case-insensitive) returning `(line_index, excerpt)` hits.
pub fn search_text_lines(text: &str, query: &str) -> Vec<(usize, String)> {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for (idx, line) in text.split('\n').enumerate() {
        if line.to_ascii_lowercase().contains(&needle) {
            hits.push((idx, line.trim().chars().take(120).collect()));
            if hits.len() >= MAX_TEXT_SEARCH_HITS {
                break;
            }
        }
    }
    hits
}

/// Loaded TXT/LOG document (holds raw bytes for instant encoding switching on small/medium files).
#[derive(Debug, Clone)]
pub struct TextDocument {
    pub kind: TextKind,
    pub encoding: TextEncoding,
    pub content: String,
    pub raw_bytes: Option<Vec<u8>>,
    pub total_bytes: u64,
    pub truncated: bool,
    pub metadata: DocumentMetadata,
}

impl TextDocument {
    pub fn from_source(source: &dyn DocumentSource) -> Result<Self> {
        let kind = TextKind::from_extension(source.extension_hint()).unwrap_or(TextKind::Plain);
        let total_hint = source.byte_len().unwrap_or(0);
        let mut reader = source.open_read()?;

        let mut buf = Vec::with_capacity(total_hint.min(MAX_EDITABLE_TEXT_BYTES as u64) as usize);
        let mut limited = reader.by_ref().take((MAX_EDITABLE_TEXT_BYTES + 1) as u64);
        limited.read_to_end(&mut buf).map_err(|err| {
            AppError::new(
                ErrorCategory::Io,
                "read_text",
                format!("failed to read text file: {err}"),
            )
        })?;

        let truncated = buf.len() > MAX_EDITABLE_TEXT_BYTES;
        if truncated {
            buf.truncate(MAX_EDITABLE_TEXT_BYTES);
        }
        let total_bytes = if truncated {
            total_hint.max(buf.len() as u64)
        } else {
            buf.len() as u64
        };

        let encoding = detect_encoding(&buf);
        let content = normalize_newlines(&decode_bytes(&buf, encoding));
        let line_count = content.split('\n').count().max(1);
        let metadata = DocumentMetadata {
            title: Some(source.display_name().to_owned()),
            byte_len: Some(total_bytes),
            page_count: Some(line_count),
            ..Default::default()
        };

        Ok(Self {
            kind,
            encoding,
            content,
            raw_bytes: Some(buf),
            total_bytes,
            truncated,
            metadata,
        })
    }

    /// Re-decodes retained raw bytes using a different [`TextEncoding`].
    pub fn redecode_as(&mut self, encoding: TextEncoding) -> bool {
        let Some(ref raw) = self.raw_bytes else {
            return false;
        };
        self.encoding = encoding;
        self.content = normalize_newlines(&decode_bytes(raw, encoding));
        self.metadata.page_count = Some(self.content.split('\n').count().max(1));
        true
    }
}

impl OpenedDocument for TextDocument {
    fn format_id(&self) -> FormatId {
        match self.kind {
            TextKind::Plain => "text",
            TextKind::Log => "log",
        }
    }

    fn metadata(&self) -> &DocumentMetadata {
        &self.metadata
    }

    fn capabilities(&self) -> DocumentCapabilities {
        DocumentCapabilities {
            searchable: true,
            selectable_text: true,
            ..Default::default()
        }
    }

    fn search(&self, query: &str) -> Result<Vec<SearchMatch>> {
        Ok(search_text_lines(&self.content, query)
            .into_iter()
            .map(|(line, excerpt)| SearchMatch {
                page_index: Some(line),
                excerpt,
                byte_offset: None,
            })
            .collect())
    }
}

/// Registry factory matching TXT, LOG, and plain configuration text files.
#[derive(Debug, Default)]
pub struct TextFormatFactory;

impl FormatFactory for TextFormatFactory {
    fn id(&self) -> FormatId {
        "text"
    }

    fn display_name(&self) -> &'static str {
        "Plain Text & Log"
    }

    fn priority(&self) -> i32 {
        5
    }

    fn matches(&self, _header: &[u8], extension_hint: Option<&str>) -> bool {
        TextKind::from_extension(extension_hint).is_some()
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
                "open_text",
                "cancelled before reading",
            ));
        }
        Ok(Box::new(TextDocument::from_source(source.as_ref())?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use omniview_document_source::MemorySource;

    #[test]
    fn detects_and_decodes_encodings_losslessly() {
        let utf8 = b"Hello OmniView\nLine two";
        assert_eq!(detect_encoding(utf8), TextEncoding::Utf8);
        assert_eq!(
            decode_bytes(utf8, TextEncoding::Utf8),
            "Hello OmniView\nLine two"
        );

        let mut utf8_bom = vec![0xEF, 0xBB, 0xBF];
        utf8_bom.extend_from_slice(b"BOM ok");
        assert_eq!(detect_encoding(&utf8_bom), TextEncoding::Utf8Bom);
        assert_eq!(decode_bytes(&utf8_bom, TextEncoding::Utf8Bom), "BOM ok");

        let mut utf16_le = vec![0xFF, 0xFE];
        for ch in "Hi!".encode_utf16() {
            utf16_le.extend_from_slice(&ch.to_le_bytes());
        }
        assert_eq!(detect_encoding(&utf16_le), TextEncoding::Utf16Le);
        assert_eq!(decode_bytes(&utf16_le, TextEncoding::Utf16Le), "Hi!");

        let mut utf16_be = vec![0xFE, 0xFF];
        for ch in "OK".encode_utf16() {
            utf16_be.extend_from_slice(&ch.to_be_bytes());
        }
        assert_eq!(detect_encoding(&utf16_be), TextEncoding::Utf16Be);
        assert_eq!(decode_bytes(&utf16_be, TextEncoding::Utf16Be), "OK");

        // Invalid UTF-8 bytes fall back safely to Latin-1.
        let latin1 = [b'c', b'a', b'f', 0xE9];
        assert_eq!(detect_encoding(&latin1), TextEncoding::Latin1);
        assert_eq!(decode_bytes(&latin1, TextEncoding::Latin1), "café");
    }

    #[test]
    fn normalizes_newlines_and_searches_case_insensitively() {
        let normalized = normalize_newlines("one\r\ntwo\rthree\nERROR: disk full");
        assert_eq!(normalized, "one\ntwo\nthree\nERROR: disk full");
        let hits = search_text_lines(&normalized, "error");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, 3);
        assert!(hits[0].1.contains("disk full"));
    }

    #[test]
    fn opens_txt_and_log_via_source_and_caps_huge_files() {
        let src = MemorySource::new("app.log", b"INFO boot\nWARN slow\nINFO ready".to_vec());
        let mut doc = TextDocument::from_source(&src).expect("open log");
        assert_eq!(doc.kind, TextKind::Log);
        assert!(!doc.truncated);
        assert_eq!(doc.metadata.page_count, Some(3));
        assert!(doc.redecode_as(TextEncoding::Latin1));
        assert_eq!(doc.encoding, TextEncoding::Latin1);

        let huge = vec![b'x'; MAX_EDITABLE_TEXT_BYTES + 1024];
        let huge_src = MemorySource::new("huge.log", huge);
        let huge_doc = TextDocument::from_source(&huge_src).expect("open huge log");
        assert!(huge_doc.truncated);
        assert_eq!(huge_doc.content.len(), MAX_EDITABLE_TEXT_BYTES);
    }

    #[test]
    fn sniffs_text_and_log_extensions_cleanly() {
        let f = TextFormatFactory;
        assert!(f.matches(b"hello", Some("txt")));
        assert!(f.matches(b"INFO x", Some("LOG")));
        assert!(!f.matches(b"%PDF-1.4", Some("pdf")));
        assert!(!f.matches(b"# title", Some("md")));
    }
}
