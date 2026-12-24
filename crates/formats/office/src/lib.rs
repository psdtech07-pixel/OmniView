//! UI-independent Office & OpenDocument viewer engine (`DOCX`, `ODT`, `RTF`, `PPTX`, `ODP`).
//!
//! Pure safe Rust (`unsafe_code = "deny"`). Viewing-focused with honest fidelity boundaries:
//! extracts structured headings/outline, paragraphs, lists, tables, headers/footers, embedded
//! raster images (pixel-bomb guarded), slides, and speaker notes without claiming full
//! Microsoft Office / LibreOffice layout parity. Macros are never executed.

pub mod conversion;
mod zip_reader;

use std::collections::HashMap;
use std::io::Read;
use std::sync::Arc;

use omniview_core::{AppError, ErrorCategory, Result};
use omniview_document_jobs::CancellationToken;
use omniview_document_model::{
    DocumentCapabilities, DocumentMetadata, FormatId, OpenedDocument, OutlineItem, SearchMatch,
};
use omniview_document_registry::FormatFactory;
use omniview_document_security::{SecurityLimits, check_document_size};
use omniview_document_source::DocumentSource;
use omniview_format_media::{DecodedImage, decode_image_bytes};
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::zip_reader::{ZipEntry, ZipError, index_zip, read_entry_bytes, read_entry_utf8};

const MAX_EMBEDDED_IMAGES: usize = 64;

/// Supported Office & OpenDocument formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfficeKind {
    Docx,
    Odt,
    Rtf,
    Pptx,
    Odp,
}

impl OfficeKind {
    pub fn from_extension(ext: Option<&str>) -> Option<Self> {
        match ext.map(|e| e.to_ascii_lowercase()).as_deref() {
            Some("docx" | "docm") => Some(Self::Docx),
            Some("odt") => Some(Self::Odt),
            Some("rtf") => Some(Self::Rtf),
            Some("pptx" | "pptm") => Some(Self::Pptx),
            Some("odp") => Some(Self::Odp),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Docx => "DOCX",
            Self::Odt => "ODT",
            Self::Rtf => "RTF",
            Self::Pptx => "PPTX",
            Self::Odp => "ODP",
        }
    }

    pub const fn is_presentation(self) -> bool {
        matches!(self, Self::Pptx | Self::Odp)
    }
}

/// Horizontal paragraph alignment from OOXML `<w:jc>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

/// Inline run-level formatting parsed from OOXML `<w:rPr>`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunStyle {
    pub font_family: Option<String>,
    pub font_size_pt: Option<f32>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub color_rgb: Option<[u8; 3]>,
    pub highlight_rgb: Option<[u8; 3]>,
}

/// Single styled text run inside a paragraph or table cell.
#[derive(Debug, Clone, PartialEq)]
pub struct TextRunData {
    pub text: String,
    pub style: RunStyle,
}

/// Paragraph-level formatting parsed from OOXML `<w:pPr>`.
#[derive(Debug, Clone, PartialEq)]
pub struct ParagraphStyle {
    pub align: TextAlign,
    pub space_before_pt: f32,
    pub space_after_pt: f32,
    pub line_spacing: f32,
    pub indent_left_pt: f32,
    pub shading_rgb: Option<[u8; 3]>,
    pub heading_level: Option<u8>,
    pub is_list: bool,
}

impl Default for ParagraphStyle {
    fn default() -> Self {
        Self {
            align: TextAlign::Left,
            space_before_pt: 0.0,
            space_after_pt: 6.0,
            line_spacing: 1.25,
            indent_left_pt: 0.0,
            shading_rgb: None,
            heading_level: None,
            is_list: false,
        }
    }
}

/// Styled cell inside a DOCX table.
#[derive(Debug, Clone, Default)]
pub struct RichTableCell {
    pub text: String,
    pub runs: Vec<TextRunData>,
    pub shading_rgb: Option<[u8; 3]>,
}

/// Page geometry in PDF points (72 pt/in) parsed from OOXML `<w:sectPr>`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageLayout {
    pub width_pt: f32,
    pub height_pt: f32,
    pub margin_top_pt: f32,
    pub margin_right_pt: f32,
    pub margin_bottom_pt: f32,
    pub margin_left_pt: f32,
}

impl Default for PageLayout {
    fn default() -> Self {
        // US Letter with standard 1-inch margins.
        Self {
            width_pt: 612.0,
            height_pt: 792.0,
            margin_top_pt: 72.0,
            margin_right_pt: 72.0,
            margin_bottom_pt: 72.0,
            margin_left_pt: 72.0,
        }
    }
}

/// Structured content block for word-processing documents (`DOCX`, `ODT`, `RTF`).
#[derive(Debug, Clone)]
pub enum DocBlock {
    Heading {
        level: u8,
        text: String,
    },
    Paragraph {
        text: String,
        bold: bool,
        italic: bool,
    },
    RichParagraph {
        text: String,
        style: ParagraphStyle,
        runs: Vec<TextRunData>,
    },
    ListItem {
        text: String,
    },
    Table {
        rows: Vec<Vec<String>>,
    },
    RichTable {
        rows: Vec<Vec<RichTableCell>>,
    },
    Image {
        id: String,
    },
    PageBreak,
}

/// Structured slide for presentation decks (`PPTX`, `ODP`).
#[derive(Debug, Clone)]
pub struct SlideData {
    pub number: usize,
    pub title: String,
    pub body: Vec<String>,
    pub notes: Option<String>,
    pub images: Vec<Arc<DecodedImage>>,
}

/// Parsed Office payload separating documents from slide decks.
#[derive(Debug, Clone)]
pub enum OfficeContent {
    Document {
        blocks: Vec<DocBlock>,
        outline: Vec<OutlineItem>,
        headers: Vec<String>,
        footers: Vec<String>,
        images: HashMap<String, Arc<DecodedImage>>,
        page_layout: PageLayout,
    },
    Presentation {
        slides: Vec<SlideData>,
    },
}

/// Loaded Office or OpenDocument file.
#[derive(Debug, Clone)]
pub struct OfficeDocument {
    pub kind: OfficeKind,
    pub content: OfficeContent,
    pub metadata: DocumentMetadata,
}

impl OfficeDocument {
    pub fn from_source(source: &dyn DocumentSource, limits: &SecurityLimits) -> Result<Self> {
        if let Some(len) = source.byte_len() {
            check_document_size(limits, len)?;
        }
        let mut reader = source.open_read()?;
        let mut buf = Vec::new();
        reader
            .by_ref()
            .take(limits.max_document_bytes.saturating_add(1))
            .read_to_end(&mut buf)
            .map_err(|e| {
                AppError::new(
                    ErrorCategory::Io,
                    "read_office",
                    format!("failed to read office file: {e}"),
                )
            })?;
        check_document_size(limits, buf.len() as u64)?;
        let kind = sniff_office_kind(&buf)
            .or_else(|| OfficeKind::from_extension(source.extension_hint()))
            .ok_or_else(|| {
                AppError::new(
                    ErrorCategory::UnsupportedFormat,
                    "open_office",
                    "unsupported office format",
                )
            })?;

        let content = match kind {
            OfficeKind::Docx => parse_docx(&buf, limits)?,
            OfficeKind::Odt => parse_odt(&buf, limits)?,
            OfficeKind::Rtf => parse_rtf(&buf),
            OfficeKind::Pptx => parse_pptx(&buf, limits)?,
            OfficeKind::Odp => parse_odp(&buf, limits)?,
        };

        let page_count = match &content {
            OfficeContent::Presentation { slides } => Some(slides.len()),
            OfficeContent::Document { .. } => None,
        };

        let metadata = DocumentMetadata {
            title: Some(source.display_name().to_owned()),
            byte_len: Some(buf.len() as u64),
            page_count,
            ..Default::default()
        };
        Ok(Self {
            kind,
            content,
            metadata,
        })
    }

    pub fn outline(&self) -> &[OutlineItem] {
        match &self.content {
            OfficeContent::Document { outline, .. } => outline,
            OfficeContent::Presentation { .. } => &[],
        }
    }

    /// Searches document blocks or slides case-insensitively returning `(index, excerpt)`.
    pub fn search_entries(&self, query: &str) -> Vec<(usize, String)> {
        let needle = query.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
        let mut hits = Vec::new();
        match &self.content {
            OfficeContent::Document { blocks, .. } => {
                for (i, b) in blocks.iter().enumerate() {
                    let text = match b {
                        DocBlock::Heading { text, .. }
                        | DocBlock::Paragraph { text, .. }
                        | DocBlock::RichParagraph { text, .. }
                        | DocBlock::ListItem { text } => text.as_str(),
                        DocBlock::Table { rows } => {
                            if let Some(cell) = rows
                                .iter()
                                .flatten()
                                .find(|c| c.to_ascii_lowercase().contains(&needle))
                            {
                                hits.push((i, cell.chars().take(120).collect()));
                            }
                            continue;
                        }
                        DocBlock::RichTable { rows } => {
                            if let Some(cell) = rows
                                .iter()
                                .flatten()
                                .find(|c| c.text.to_ascii_lowercase().contains(&needle))
                            {
                                hits.push((i, cell.text.chars().take(120).collect()));
                            }
                            continue;
                        }
                        DocBlock::Image { .. } | DocBlock::PageBreak => continue,
                    };
                    if text.to_ascii_lowercase().contains(&needle) {
                        hits.push((i, text.chars().take(120).collect()));
                    }
                    if hits.len() >= 300 {
                        break;
                    }
                }
            }
            OfficeContent::Presentation { slides } => {
                for (i, s) in slides.iter().enumerate() {
                    let in_title = s.title.to_ascii_lowercase().contains(&needle);
                    let in_body = s
                        .body
                        .iter()
                        .any(|b| b.to_ascii_lowercase().contains(&needle));
                    let in_notes = s
                        .notes
                        .as_deref()
                        .is_some_and(|n| n.to_ascii_lowercase().contains(&needle));
                    if in_title || in_body || in_notes {
                        hits.push((i, format!("Slide {}: {}", s.number, s.title)));
                    }
                }
            }
        }
        hits
    }
}

impl OpenedDocument for OfficeDocument {
    fn format_id(&self) -> FormatId {
        "office"
    }

    fn metadata(&self) -> &DocumentMetadata {
        &self.metadata
    }

    fn capabilities(&self) -> DocumentCapabilities {
        DocumentCapabilities {
            paginated: self.kind.is_presentation(),
            reflowable: !self.kind.is_presentation(),
            searchable: true,
            selectable_text: true,
            has_outline: !self.outline().is_empty(),
            ..Default::default()
        }
    }

    fn outline(&self) -> Vec<OutlineItem> {
        OfficeDocument::outline(self).to_vec()
    }

    fn search(&self, query: &str) -> Result<Vec<SearchMatch>> {
        Ok(self
            .search_entries(query)
            .into_iter()
            .map(|(idx, excerpt)| SearchMatch {
                page_index: Some(idx),
                excerpt,
                byte_offset: None,
            })
            .collect())
    }
}

fn map_zip_err(err: ZipError) -> AppError {
    let cat = match &err {
        ZipError::SecurityLimit(_) => ErrorCategory::SecurityLimit,
        _ => ErrorCategory::MalformedDocument,
    };
    AppError::new(cat, "read_office_archive", err.to_string())
}

fn xml_guard(depth: usize, limits: &SecurityLimits) -> Result<()> {
    if depth > limits.max_xml_depth {
        return Err(AppError::new(
            ErrorCategory::SecurityLimit,
            "parse_office_xml",
            "XML nesting exceeds configured security limit",
        ));
    }
    Ok(())
}

fn reject_dtd() -> AppError {
    AppError::new(
        ErrorCategory::SecurityLimit,
        "parse_office_xml",
        "XML DOCTYPE/DTD declarations are blocked against XXE",
    )
}

fn local_name(full: &str) -> &str {
    full.rsplit(':').next().unwrap_or(full)
}

fn parse_rels(
    xml: &str,
    base_prefix: &str,
    limits: &SecurityLimits,
) -> Result<HashMap<String, String>> {
    let mut reader = Reader::from_str(xml);
    let mut map = HashMap::new();
    let mut depth = 0usize;
    loop {
        match reader.read_event() {
            Ok(Event::DocType(_)) => return Err(reject_dtd()),
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                depth += 1;
                xml_guard(depth, limits)?;
                let qn = e.name();
                if local_name(qn.as_ref()) == "Relationship" {
                    let mut id = None;
                    let mut target = None;
                    for attr in e.attributes().flatten() {
                        match attr.key.as_ref() {
                            "Id" => id = Some(attr.value.into_owned()),
                            "Target" => target = Some(attr.value.into_owned()),
                            _ => {}
                        }
                    }
                    if let (Some(k), Some(t)) = (id, target) {
                        let clean = normalize_zip_rel(base_prefix, &t);
                        map.insert(k, clean);
                    }
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(AppError::new(
                    ErrorCategory::MalformedDocument,
                    "parse_rels",
                    e.to_string(),
                ));
            }
            _ => {}
        }
    }
    Ok(map)
}

fn normalize_zip_rel(base_prefix: &str, target: &str) -> String {
    let trimmed = target.trim_start_matches('/');
    if target.starts_with('/') {
        return trimmed.to_owned();
    }
    let mut parts: Vec<&str> = base_prefix.split('/').filter(|s| !s.is_empty()).collect();
    for seg in trimmed.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn decode_zip_image(
    archive_bytes: &[u8],
    entries: &HashMap<String, ZipEntry>,
    path: &str,
    limits: &SecurityLimits,
) -> Option<Arc<DecodedImage>> {
    let entry = entries.get(path)?;
    let raw = read_entry_bytes(archive_bytes, entry, limits).ok()?;
    decode_image_bytes(&raw, 0, limits).ok().map(Arc::new)
}

fn parse_docx(bytes: &[u8], limits: &SecurityLimits) -> Result<OfficeContent> {
    let entries = index_zip(bytes, limits).map_err(map_zip_err)?;
    let doc_entry = entries.get("word/document.xml").ok_or_else(|| {
        AppError::new(
            ErrorCategory::MalformedDocument,
            "parse_docx",
            "missing word/document.xml",
        )
    })?;
    let rels = if let Some(re) = entries.get("word/_rels/document.xml.rels") {
        let rx = read_entry_utf8(bytes, re, limits).map_err(map_zip_err)?;
        parse_rels(&rx, "word", limits)?
    } else {
        HashMap::new()
    };
    let doc_defaults = if let Some(se) = entries.get("word/styles.xml") {
        read_entry_utf8(bytes, se, limits)
            .ok()
            .map(|sx| parse_docx_doc_defaults(&sx))
            .unwrap_or_default()
    } else {
        RunStyle::default()
    };

    let xml = read_entry_utf8(bytes, doc_entry, limits).map_err(map_zip_err)?;
    let (blocks, outline, images, page_layout) =
        parse_docx_body(&xml, bytes, &entries, &rels, &doc_defaults, limits)?;

    let mut headers = Vec::new();
    let mut footers = Vec::new();
    let mut hf_keys: Vec<String> = entries
        .keys()
        .filter(|k| k.starts_with("word/header") || k.starts_with("word/footer"))
        .cloned()
        .collect();
    hf_keys.sort();
    for k in hf_keys {
        if let Some(entry) = entries.get(&k)
            && let Ok(hxml) = read_entry_utf8(bytes, entry, limits)
        {
            let txt = extract_plain_xml_text(&hxml, "t");
            if !txt.trim().is_empty() {
                if k.contains("header") {
                    headers.push(txt);
                } else {
                    footers.push(txt);
                }
            }
        }
    }

    Ok(OfficeContent::Document {
        blocks,
        outline,
        headers,
        footers,
        images,
        page_layout,
    })
}

type ParsedDocBody = (
    Vec<DocBlock>,
    Vec<OutlineItem>,
    HashMap<String, Arc<DecodedImage>>,
    PageLayout,
);

fn parse_hex_rgb(raw: &str) -> Option<[u8; 3]> {
    let s = raw.trim().trim_start_matches('#');
    if s.len() != 6 || s.eq_ignore_ascii_case("auto") {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some([r, g, b])
}

fn parse_highlight_rgb(name: &str) -> Option<[u8; 3]> {
    match name.trim().to_ascii_lowercase().as_str() {
        "yellow" => Some([0xFF, 0xF5, 0x9D]),
        "green" => Some([0xA5, 0xF3, 0xBC]),
        "cyan" => Some([0xA5, 0xF3, 0xFC]),
        "magenta" => Some([0xF5, 0xB8, 0xF5]),
        "blue" => Some([0xBF, 0xDB, 0xFE]),
        "red" => Some([0xFE, 0xCA, 0xCA]),
        "lightgray" | "lightGray" => Some([0xE5, 0xE7, 0xEB]),
        "darkgray" | "darkGray" => Some([0xD1, 0xD5, 0xDB]),
        _ => None,
    }
}

fn attr_is_enabled(e: &quick_xml::events::BytesStart<'_>) -> bool {
    for attr in e.attributes().flatten() {
        if local_name(attr.key.as_ref()) == "val" {
            let v = attr.value.to_ascii_lowercase();
            return !matches!(v.as_str(), "0" | "false" | "off" | "none");
        }
    }
    true
}

fn parse_docx_doc_defaults(xml: &str) -> RunStyle {
    let mut reader = Reader::from_str(xml);
    let mut defaults = RunStyle::default();
    let mut in_doc_defaults = false;
    let mut in_rpr = false;
    loop {
        match reader.read_event() {
            Ok(Event::DocType(_)) | Ok(Event::Eof) | Err(_) => break,
            Ok(Event::Start(e)) => {
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    "docDefaults" => in_doc_defaults = true,
                    "rPr" if in_doc_defaults => in_rpr = true,
                    _ if in_rpr => apply_rpr_tag(&e, &mut defaults),
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) if in_rpr => apply_rpr_tag(&e, &mut defaults),
            Ok(Event::End(e)) => {
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    "rPr" => in_rpr = false,
                    "docDefaults" => break,
                    _ => {}
                }
            }
            _ => {}
        }
    }
    defaults
}

fn apply_rpr_tag(e: &quick_xml::events::BytesStart<'_>, style: &mut RunStyle) {
    let qn = e.name();
    match local_name(qn.as_ref()) {
        "rFonts" => {
            let mut ascii = None;
            let mut h_ansi = None;
            for attr in e.attributes().flatten() {
                match local_name(attr.key.as_ref()) {
                    "ascii" => ascii = Some(attr.value.into_owned()),
                    "hAnsi" => h_ansi = Some(attr.value.into_owned()),
                    _ => {}
                }
            }
            if let Some(f) = ascii.or(h_ansi)
                && !f.trim().is_empty()
            {
                style.font_family = Some(f);
            }
        }
        "sz" => {
            for attr in e.attributes().flatten() {
                if local_name(attr.key.as_ref()) == "val"
                    && let Ok(hp) = attr.value.parse::<f32>()
                {
                    style.font_size_pt = Some((hp / 2.0).clamp(6.0, 96.0));
                }
            }
        }
        "b" => style.bold = attr_is_enabled(e),
        "i" => style.italic = attr_is_enabled(e),
        "u" => style.underline = attr_is_enabled(e),
        "strike" | "dstrike" => style.strikethrough = attr_is_enabled(e),
        "color" => {
            for attr in e.attributes().flatten() {
                if local_name(attr.key.as_ref()) == "val"
                    && let Some(rgb) = parse_hex_rgb(&attr.value)
                {
                    style.color_rgb = Some(rgb);
                }
            }
        }
        "highlight" => {
            for attr in e.attributes().flatten() {
                if local_name(attr.key.as_ref()) == "val"
                    && let Some(rgb) = parse_highlight_rgb(&attr.value)
                {
                    style.highlight_rgb = Some(rgb);
                }
            }
        }
        _ => {}
    }
}

fn apply_ppr_tag(e: &quick_xml::events::BytesStart<'_>, style: &mut ParagraphStyle) {
    let qn = e.name();
    match local_name(qn.as_ref()) {
        "pStyle" => style.heading_level = parse_docx_heading_style(e),
        "numPr" => style.is_list = true,
        "jc" => {
            for attr in e.attributes().flatten() {
                if local_name(attr.key.as_ref()) == "val" {
                    style.align = match attr.value.to_ascii_lowercase().as_str() {
                        "center" => TextAlign::Center,
                        "right" | "end" => TextAlign::Right,
                        "both" | "distribute" => TextAlign::Justify,
                        _ => TextAlign::Left,
                    };
                }
            }
        }
        "spacing" => {
            for attr in e.attributes().flatten() {
                match local_name(attr.key.as_ref()) {
                    "before" => {
                        if let Ok(tw) = attr.value.parse::<f32>() {
                            style.space_before_pt = (tw / 20.0).clamp(0.0, 96.0);
                        }
                    }
                    "after" => {
                        if let Ok(tw) = attr.value.parse::<f32>() {
                            style.space_after_pt = (tw / 20.0).clamp(0.0, 96.0);
                        }
                    }
                    "line" => {
                        if let Ok(ln) = attr.value.parse::<f32>()
                            && ln > 100.0
                        {
                            style.line_spacing = (ln / 240.0).clamp(1.0, 3.0);
                        }
                    }
                    _ => {}
                }
            }
        }
        "ind" => {
            for attr in e.attributes().flatten() {
                if matches!(local_name(attr.key.as_ref()), "left" | "start")
                    && let Ok(tw) = attr.value.parse::<f32>()
                {
                    style.indent_left_pt = (tw / 20.0).clamp(0.0, 240.0);
                }
            }
        }
        "shd" => {
            for attr in e.attributes().flatten() {
                if local_name(attr.key.as_ref()) == "fill"
                    && let Some(rgb) = parse_hex_rgb(&attr.value)
                {
                    style.shading_rgb = Some(rgb);
                }
            }
        }
        _ => {}
    }
}

fn apply_sect_pr_tag(e: &quick_xml::events::BytesStart<'_>, layout: &mut PageLayout) {
    let qn = e.name();
    match local_name(qn.as_ref()) {
        "pgSz" => {
            for attr in e.attributes().flatten() {
                match local_name(attr.key.as_ref()) {
                    "w" => {
                        if let Ok(tw) = attr.value.parse::<f32>() {
                            layout.width_pt = (tw / 20.0).clamp(320.0, 1200.0);
                        }
                    }
                    "h" => {
                        if let Ok(tw) = attr.value.parse::<f32>() {
                            layout.height_pt = (tw / 20.0).clamp(320.0, 1600.0);
                        }
                    }
                    _ => {}
                }
            }
        }
        "pgMar" => {
            for attr in e.attributes().flatten() {
                if let Ok(tw) = attr.value.parse::<f32>() {
                    let pt = (tw / 20.0).clamp(0.0, 180.0);
                    match local_name(attr.key.as_ref()) {
                        "top" => layout.margin_top_pt = pt,
                        "right" => layout.margin_right_pt = pt,
                        "bottom" => layout.margin_bottom_pt = pt,
                        "left" => layout.margin_left_pt = pt,
                        _ => {}
                    }
                }
            }
        }
        _ => {}
    }
}

fn parse_docx_body(
    xml: &str,
    archive_bytes: &[u8],
    entries: &HashMap<String, ZipEntry>,
    rels: &HashMap<String, String>,
    doc_defaults: &RunStyle,
    limits: &SecurityLimits,
) -> Result<ParsedDocBody> {
    let mut reader = Reader::from_str(xml);
    let mut blocks = Vec::new();
    let mut outline = Vec::new();
    let mut images = HashMap::new();
    let mut page_layout = PageLayout::default();

    let mut in_p = false;
    let mut in_ppr = false;
    let mut in_r = false;
    let mut in_rpr = false;
    let mut in_t = false;
    let mut in_tbl = false;
    let mut in_tc = false;
    let mut in_tcpr = false;
    let mut in_sect_pr = false;

    let mut p_style = ParagraphStyle::default();
    let mut p_runs: Vec<TextRunData> = Vec::new();
    let mut r_style = doc_defaults.clone();
    let mut r_text = String::new();

    let mut table_rows: Vec<Vec<RichTableCell>> = Vec::new();
    let mut current_row: Vec<RichTableCell> = Vec::new();
    let mut cell_runs: Vec<TextRunData> = Vec::new();
    let mut cell_shading: Option<[u8; 3]> = None;
    let mut depth = 0usize;

    let flush_run = |runs: &mut Vec<TextRunData>, r_text: &mut String, r_style: &RunStyle| {
        if !r_text.is_empty() {
            runs.push(TextRunData {
                text: std::mem::take(r_text),
                style: r_style.clone(),
            });
        }
    };

    loop {
        match reader.read_event() {
            Ok(Event::DocType(_)) => return Err(reject_dtd()),
            Ok(Event::Start(e)) => {
                depth += 1;
                xml_guard(depth, limits)?;
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    "sectPr" => in_sect_pr = true,
                    _ if in_sect_pr => apply_sect_pr_tag(&e, &mut page_layout),
                    "tbl" => {
                        in_tbl = true;
                        table_rows.clear();
                    }
                    "tr" if in_tbl => current_row.clear(),
                    "tc" if in_tbl => {
                        in_tc = true;
                        cell_runs.clear();
                        cell_shading = None;
                    }
                    "tcPr" if in_tc => in_tcpr = true,
                    "shd" if in_tcpr => {
                        for attr in e.attributes().flatten() {
                            if local_name(attr.key.as_ref()) == "fill" {
                                cell_shading = parse_hex_rgb(&attr.value);
                            }
                        }
                    }
                    "p" if !in_tc => {
                        in_p = true;
                        p_style = ParagraphStyle::default();
                        p_runs.clear();
                    }
                    "pPr" if in_p => in_ppr = true,
                    _ if in_ppr => apply_ppr_tag(&e, &mut p_style),
                    "r" if in_p || in_tc => {
                        in_r = true;
                        r_style = doc_defaults.clone();
                        r_text.clear();
                    }
                    "rPr" if in_r => in_rpr = true,
                    _ if in_rpr => apply_rpr_tag(&e, &mut r_style),
                    "t" if in_r => in_t = true,
                    "blip" if images.len() < MAX_EMBEDDED_IMAGES => {
                        if let Some(id) =
                            handle_docx_blip(&e, archive_bytes, entries, rels, limits, &mut images)
                        {
                            blocks.push(DocBlock::Image { id });
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let qn = e.name();
                let tag = local_name(qn.as_ref());
                if in_sect_pr {
                    apply_sect_pr_tag(&e, &mut page_layout);
                } else if in_tcpr && tag == "shd" {
                    for attr in e.attributes().flatten() {
                        if local_name(attr.key.as_ref()) == "fill" {
                            cell_shading = parse_hex_rgb(&attr.value);
                        }
                    }
                } else if in_ppr {
                    apply_ppr_tag(&e, &mut p_style);
                } else if in_rpr {
                    apply_rpr_tag(&e, &mut r_style);
                } else {
                    match tag {
                        "br" if in_r => {
                            let is_page_break = e.attributes().flatten().any(|a| {
                                local_name(a.key.as_ref()) == "type"
                                    && a.value.eq_ignore_ascii_case("page")
                            });
                            if is_page_break {
                                if in_tc {
                                    flush_run(&mut cell_runs, &mut r_text, &r_style);
                                } else {
                                    flush_run(&mut p_runs, &mut r_text, &r_style);
                                    let combined: String =
                                        p_runs.iter().map(|r| r.text.as_str()).collect();
                                    if !combined.trim().is_empty() {
                                        blocks.push(DocBlock::RichParagraph {
                                            text: combined.trim().to_owned(),
                                            style: p_style.clone(),
                                            runs: std::mem::take(&mut p_runs),
                                        });
                                    }
                                    blocks.push(DocBlock::PageBreak);
                                }
                            } else {
                                r_text.push('\n');
                            }
                        }
                        "lastRenderedPageBreak" if !in_tc => {
                            blocks.push(DocBlock::PageBreak);
                        }
                        "tab" if in_r => r_text.push('\t'),
                        "blip" if images.len() < MAX_EMBEDDED_IMAGES => {
                            if let Some(id) = handle_docx_blip(
                                &e,
                                archive_bytes,
                                entries,
                                rels,
                                limits,
                                &mut images,
                            ) {
                                blocks.push(DocBlock::Image { id });
                            }
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::End(e)) => {
                depth = depth.saturating_sub(1);
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    "sectPr" => in_sect_pr = false,
                    "tcPr" => in_tcpr = false,
                    "pPr" => in_ppr = false,
                    "rPr" => in_rpr = false,
                    "t" => in_t = false,
                    "r" if in_r => {
                        in_r = false;
                        if in_tc {
                            flush_run(&mut cell_runs, &mut r_text, &r_style);
                        } else {
                            flush_run(&mut p_runs, &mut r_text, &r_style);
                        }
                    }
                    "p" if in_p && !in_tc => {
                        in_p = false;
                        let combined: String = p_runs.iter().map(|r| r.text.as_str()).collect();
                        let trimmed = combined.trim().to_owned();
                        if !trimmed.is_empty() {
                            if p_style.heading_level.is_some() {
                                outline.push(OutlineItem {
                                    title: trimmed.clone(),
                                    page_index: Some(blocks.len()),
                                    anchor: None,
                                    children: Vec::new(),
                                });
                            }
                            blocks.push(DocBlock::RichParagraph {
                                text: trimmed,
                                style: std::mem::take(&mut p_style),
                                runs: std::mem::take(&mut p_runs),
                            });
                        }
                    }
                    "p" if in_tc && !cell_runs.is_empty() => {
                        cell_runs.push(TextRunData {
                            text: " ".to_owned(),
                            style: doc_defaults.clone(),
                        });
                    }
                    "tc" if in_tc => {
                        in_tc = false;
                        let combined: String = cell_runs.iter().map(|r| r.text.as_str()).collect();
                        current_row.push(RichTableCell {
                            text: combined.trim().to_owned(),
                            runs: std::mem::take(&mut cell_runs),
                            shading_rgb: cell_shading.take(),
                        });
                    }
                    "tr" if in_tbl => {
                        if !current_row.is_empty() {
                            table_rows.push(std::mem::take(&mut current_row));
                        }
                    }
                    "tbl" if in_tbl => {
                        in_tbl = false;
                        if !table_rows.is_empty() {
                            blocks.push(DocBlock::RichTable {
                                rows: std::mem::take(&mut table_rows),
                            });
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(t)) if in_t => {
                r_text.push_str(&t);
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(AppError::new(
                    ErrorCategory::MalformedDocument,
                    "parse_docx_body",
                    e.to_string(),
                ));
            }
            _ => {}
        }
    }

    Ok((blocks, outline, images, page_layout))
}

fn parse_docx_heading_style(e: &quick_xml::events::BytesStart<'_>) -> Option<u8> {
    for attr in e.attributes().flatten() {
        if local_name(attr.key.as_ref()) == "val" {
            let v = attr.value.to_ascii_lowercase();
            if v == "title" {
                return Some(1);
            }
            if let Some(rest) = v.strip_prefix("heading")
                && let Ok(n) = rest.trim().parse::<u8>()
            {
                return Some(n.clamp(1, 6));
            }
        }
    }
    None
}

fn handle_docx_blip(
    e: &quick_xml::events::BytesStart<'_>,
    archive_bytes: &[u8],
    entries: &HashMap<String, ZipEntry>,
    rels: &HashMap<String, String>,
    limits: &SecurityLimits,
    images: &mut HashMap<String, Arc<DecodedImage>>,
) -> Option<String> {
    for attr in e.attributes().flatten() {
        if local_name(attr.key.as_ref()) == "embed" {
            let rid = attr.value.into_owned();
            if let Some(target) = rels.get(&rid)
                && let Some(decoded) = decode_zip_image(archive_bytes, entries, target, limits)
            {
                images.insert(rid.clone(), decoded);
                return Some(rid);
            }
        }
    }
    None
}

fn parse_odt(bytes: &[u8], limits: &SecurityLimits) -> Result<OfficeContent> {
    let entries = index_zip(bytes, limits).map_err(map_zip_err)?;
    let content_entry = entries.get("content.xml").ok_or_else(|| {
        AppError::new(
            ErrorCategory::MalformedDocument,
            "parse_odt",
            "missing content.xml inside ODT",
        )
    })?;
    let xml = read_entry_utf8(bytes, content_entry, limits).map_err(map_zip_err)?;

    let mut reader = Reader::from_str(&xml);
    let mut blocks = Vec::new();
    let mut outline = Vec::new();
    let mut images = HashMap::new();
    let mut in_h: Option<u8> = None;
    let mut in_p = false;
    let mut in_list_item = false;
    let mut in_table = false;
    let mut in_cell = false;
    let mut text_buf = String::new();
    let mut table_rows: Vec<Vec<String>> = Vec::new();
    let mut current_row: Vec<String> = Vec::new();
    let mut cell_buf = String::new();
    let mut depth = 0usize;

    loop {
        match reader.read_event() {
            Ok(Event::DocType(_)) => return Err(reject_dtd()),
            Ok(Event::Start(e)) => {
                depth += 1;
                xml_guard(depth, limits)?;
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    "h" => {
                        let mut level = 1u8;
                        for attr in e.attributes().flatten() {
                            if local_name(attr.key.as_ref()) == "outline-level"
                                && let Ok(n) = attr.value.parse::<u8>()
                            {
                                level = n.clamp(1, 6);
                            }
                        }
                        in_h = Some(level);
                        text_buf.clear();
                    }
                    "list-item" => in_list_item = true,
                    "table" => {
                        in_table = true;
                        table_rows.clear();
                    }
                    "table-row" if in_table => current_row.clear(),
                    "table-cell" if in_table => {
                        in_cell = true;
                        cell_buf.clear();
                    }
                    "p" if !in_cell => {
                        in_p = true;
                        text_buf.clear();
                    }
                    "image" if images.len() < MAX_EMBEDDED_IMAGES => {
                        if let Some(id) = handle_odf_image(&e, bytes, &entries, limits, &mut images)
                        {
                            blocks.push(DocBlock::Image { id });
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let qn = e.name();
                if local_name(qn.as_ref()) == "image"
                    && images.len() < MAX_EMBEDDED_IMAGES
                    && let Some(id) = handle_odf_image(&e, bytes, &entries, limits, &mut images)
                {
                    blocks.push(DocBlock::Image { id });
                }
            }
            Ok(Event::End(e)) => {
                depth = depth.saturating_sub(1);
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    "h" => {
                        if let Some(level) = in_h.take() {
                            let text = text_buf.trim().to_owned();
                            if !text.is_empty() {
                                outline.push(OutlineItem {
                                    title: text.clone(),
                                    page_index: Some(blocks.len()),
                                    anchor: None,
                                    children: Vec::new(),
                                });
                                blocks.push(DocBlock::Heading { level, text });
                            }
                        }
                    }
                    "p" if in_p && !in_cell => {
                        in_p = false;
                        let text = text_buf.trim().to_owned();
                        if !text.is_empty() {
                            if in_list_item {
                                blocks.push(DocBlock::ListItem { text });
                            } else {
                                blocks.push(DocBlock::Paragraph {
                                    text,
                                    bold: false,
                                    italic: false,
                                });
                            }
                        }
                    }
                    "p" if in_cell && !cell_buf.is_empty() => cell_buf.push(' '),
                    "list-item" => in_list_item = false,
                    "table-cell" if in_cell => {
                        in_cell = false;
                        current_row.push(cell_buf.trim().to_owned());
                    }
                    "table-row" if in_table => {
                        if !current_row.is_empty() {
                            table_rows.push(std::mem::take(&mut current_row));
                        }
                    }
                    "table" if in_table => {
                        in_table = false;
                        if !table_rows.is_empty() {
                            blocks.push(DocBlock::Table {
                                rows: std::mem::take(&mut table_rows),
                            });
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(t)) if in_h.is_some() || in_p || in_cell => {
                if in_cell {
                    cell_buf.push_str(&t);
                } else {
                    text_buf.push_str(&t);
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(AppError::new(
                    ErrorCategory::MalformedDocument,
                    "parse_odt",
                    e.to_string(),
                ));
            }
            _ => {}
        }
    }

    Ok(OfficeContent::Document {
        blocks,
        outline,
        headers: Vec::new(),
        footers: Vec::new(),
        images,
        page_layout: PageLayout::default(),
    })
}

fn handle_odf_image(
    e: &quick_xml::events::BytesStart<'_>,
    archive_bytes: &[u8],
    entries: &HashMap<String, ZipEntry>,
    limits: &SecurityLimits,
    images: &mut HashMap<String, Arc<DecodedImage>>,
) -> Option<String> {
    for attr in e.attributes().flatten() {
        if local_name(attr.key.as_ref()) == "href" {
            let href = attr.value.trim_start_matches('/').to_owned();
            if let Some(decoded) = decode_zip_image(archive_bytes, entries, &href, limits) {
                images.insert(href.clone(), decoded);
                return Some(href);
            }
        }
    }
    None
}

/// Lightweight, pure-safe-Rust RTF text/paragraph parser (skips font/color/info metadata groups).
fn parse_rtf(bytes: &[u8]) -> OfficeContent {
    let text = String::from_utf8_lossy(bytes);
    let mut blocks = Vec::new();
    let mut cur = String::new();
    let mut bold = false;
    let mut italic = false;
    let mut stack: Vec<(bool, bool, bool)> = Vec::new();
    let mut skip_group = false;
    let mut chars = text.chars().peekable();

    let flush = |cur: &mut String, blocks: &mut Vec<DocBlock>, bold: bool, italic: bool| {
        let trimmed = cur.trim().to_owned();
        if !trimmed.is_empty() {
            blocks.push(DocBlock::Paragraph {
                text: trimmed,
                bold,
                italic,
            });
        }
        cur.clear();
    };

    while let Some(ch) = chars.next() {
        match ch {
            '{' => {
                stack.push((bold, italic, skip_group));
                if chars.peek() == Some(&'\\') {
                    let mut look = chars.clone();
                    look.next();
                    let next_word: String = look
                        .take_while(|c| c.is_ascii_alphabetic() || *c == '*')
                        .collect();
                    if matches!(
                        next_word.as_str(),
                        "fonttbl"
                            | "colortbl"
                            | "stylesheet"
                            | "info"
                            | "pict"
                            | "header"
                            | "footer"
                            | "*"
                    ) {
                        skip_group = true;
                    }
                }
            }
            '}' => {
                if let Some((b, i, s)) = stack.pop() {
                    bold = b;
                    italic = i;
                    skip_group = s;
                }
            }
            '\\' => {
                let Some(next) = chars.next() else {
                    break;
                };
                match next {
                    '\\' | '{' | '}' => {
                        if !skip_group {
                            cur.push(next);
                        }
                    }
                    '\'' => {
                        let h1 = chars.next();
                        let h2 = chars.next();
                        if !skip_group
                            && let (Some(a), Some(b)) = (h1, h2)
                            && let Ok(byte) = u8::from_str_radix(&format!("{a}{b}"), 16)
                        {
                            cur.push(byte as char);
                        }
                    }
                    '\n' | '\r' => {
                        if !skip_group {
                            flush(&mut cur, &mut blocks, bold, italic);
                        }
                    }
                    c if c.is_ascii_alphabetic() => {
                        let mut word = String::from(c);
                        while let Some(&nc) = chars.peek() {
                            if nc.is_ascii_alphabetic() {
                                word.push(nc);
                                chars.next();
                            } else {
                                break;
                            }
                        }
                        let mut sign = 1i32;
                        if chars.peek() == Some(&'-') {
                            sign = -1;
                            chars.next();
                        }
                        let mut digits = String::new();
                        while let Some(&nc) = chars.peek() {
                            if nc.is_ascii_digit() {
                                digits.push(nc);
                                chars.next();
                            } else {
                                break;
                            }
                        }
                        if chars.peek() == Some(&' ') {
                            chars.next();
                        }
                        if !skip_group {
                            match word.as_str() {
                                "par" | "line" => flush(&mut cur, &mut blocks, bold, italic),
                                "tab" => cur.push('\t'),
                                "b" => bold = digits != "0",
                                "i" => italic = digits != "0",
                                "plain" => {
                                    bold = false;
                                    italic = false;
                                }
                                "u" => {
                                    if let Ok(n) = digits.parse::<i32>() {
                                        let code = (sign * n) as u16;
                                        if let Some(uc) = char::from_u32(code as u32) {
                                            cur.push(uc);
                                        }
                                        // Skip RTF fallback replacement char (typically '?').
                                        let _ = chars.next();
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            '\r' | '\n' => {}
            other => {
                if !skip_group {
                    cur.push(other);
                }
            }
        }
    }
    flush(&mut cur, &mut blocks, bold, italic);

    OfficeContent::Document {
        blocks,
        outline: Vec::new(),
        headers: Vec::new(),
        footers: Vec::new(),
        images: HashMap::new(),
        page_layout: PageLayout::default(),
    }
}

fn parse_pptx(bytes: &[u8], limits: &SecurityLimits) -> Result<OfficeContent> {
    let entries = index_zip(bytes, limits).map_err(map_zip_err)?;
    let mut slide_paths: Vec<String> = entries
        .keys()
        .filter(|k| k.starts_with("ppt/slides/slide") && k.ends_with(".xml"))
        .cloned()
        .collect();
    slide_paths.sort_by_key(|p| {
        p.trim_start_matches("ppt/slides/slide")
            .trim_end_matches(".xml")
            .parse::<usize>()
            .unwrap_or(usize::MAX)
    });

    let mut slides = Vec::with_capacity(slide_paths.len());
    for (idx, path) in slide_paths.iter().enumerate() {
        let Some(entry) = entries.get(path) else {
            continue;
        };
        let xml = read_entry_utf8(bytes, entry, limits).map_err(map_zip_err)?;
        let lines = extract_xml_paragraphs(&xml, "p", "t", limits)?;
        let title = lines
            .first()
            .cloned()
            .unwrap_or_else(|| format!("Slide {}", idx + 1));
        let body = if lines.len() > 1 {
            lines[1..].to_vec()
        } else {
            Vec::new()
        };

        // Attempt to read paired slide rels for embedded images & speaker notes.
        let file_name = path.rsplit('/').next().unwrap_or("");
        let rels_path = format!("ppt/slides/_rels/{file_name}.rels");
        let mut slide_images = Vec::new();
        let mut notes = None;
        if let Some(rel_entry) = entries.get(&rels_path)
            && let Ok(rel_xml) = read_entry_utf8(bytes, rel_entry, limits)
            && let Ok(rels) = parse_rels(&rel_xml, "ppt/slides", limits)
        {
            for target in rels.values() {
                if target.starts_with("ppt/media/") && slide_images.len() < 4 {
                    if let Some(img) = decode_zip_image(bytes, &entries, target, limits) {
                        slide_images.push(img);
                    }
                } else if target.starts_with("ppt/notesSlides/")
                    && let Some(ne) = entries.get(target)
                    && let Ok(nxml) = read_entry_utf8(bytes, ne, limits)
                {
                    let ntext = extract_plain_xml_text(&nxml, "t");
                    if !ntext.trim().is_empty() {
                        notes = Some(ntext);
                    }
                }
            }
        }

        slides.push(SlideData {
            number: idx + 1,
            title,
            body,
            notes,
            images: slide_images,
        });
    }

    if slides.is_empty() {
        return Err(AppError::new(
            ErrorCategory::MalformedDocument,
            "parse_pptx",
            "PPTX archive contains no readable slides",
        ));
    }
    Ok(OfficeContent::Presentation { slides })
}

fn parse_odp(bytes: &[u8], limits: &SecurityLimits) -> Result<OfficeContent> {
    let entries = index_zip(bytes, limits).map_err(map_zip_err)?;
    let content_entry = entries.get("content.xml").ok_or_else(|| {
        AppError::new(
            ErrorCategory::MalformedDocument,
            "parse_odp",
            "missing content.xml inside ODP",
        )
    })?;
    let xml = read_entry_utf8(bytes, content_entry, limits).map_err(map_zip_err)?;

    let mut reader = Reader::from_str(&xml);
    let mut slides = Vec::new();
    let mut in_page = false;
    let mut in_notes = false;
    let mut in_p = false;
    let mut cur_lines: Vec<String> = Vec::new();
    let mut cur_notes: Vec<String> = Vec::new();
    let mut cur_images: Vec<Arc<DecodedImage>> = Vec::new();
    let mut p_buf = String::new();
    let mut depth = 0usize;

    loop {
        match reader.read_event() {
            Ok(Event::DocType(_)) => return Err(reject_dtd()),
            Ok(Event::Start(e)) => {
                depth += 1;
                xml_guard(depth, limits)?;
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    "page" => {
                        in_page = true;
                        in_notes = false;
                        cur_lines.clear();
                        cur_notes.clear();
                        cur_images.clear();
                    }
                    "notes" if in_page => in_notes = true,
                    "p" if in_page => {
                        in_p = true;
                        p_buf.clear();
                    }
                    "image" if in_page && cur_images.len() < 4 => {
                        for attr in e.attributes().flatten() {
                            if local_name(attr.key.as_ref()) == "href" {
                                let href = attr.value.trim_start_matches('/');
                                if let Some(img) = decode_zip_image(bytes, &entries, href, limits) {
                                    cur_images.push(img);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let qn = e.name();
                if local_name(qn.as_ref()) == "image" && in_page && cur_images.len() < 4 {
                    for attr in e.attributes().flatten() {
                        if local_name(attr.key.as_ref()) == "href" {
                            let href = attr.value.trim_start_matches('/');
                            if let Some(img) = decode_zip_image(bytes, &entries, href, limits) {
                                cur_images.push(img);
                            }
                        }
                    }
                }
            }
            Ok(Event::End(e)) => {
                depth = depth.saturating_sub(1);
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    "p" if in_p => {
                        in_p = false;
                        let trimmed = p_buf.trim().to_owned();
                        if !trimmed.is_empty() {
                            if in_notes {
                                cur_notes.push(trimmed);
                            } else {
                                cur_lines.push(trimmed);
                            }
                        }
                    }
                    "notes" => in_notes = false,
                    "page" if in_page => {
                        in_page = false;
                        let number = slides.len() + 1;
                        let title = cur_lines
                            .first()
                            .cloned()
                            .unwrap_or_else(|| format!("Slide {number}"));
                        let body = if cur_lines.len() > 1 {
                            cur_lines[1..].to_vec()
                        } else {
                            Vec::new()
                        };
                        let notes = (!cur_notes.is_empty()).then(|| cur_notes.join("\n"));
                        slides.push(SlideData {
                            number,
                            title,
                            body,
                            notes,
                            images: std::mem::take(&mut cur_images),
                        });
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(t)) if in_p => p_buf.push_str(&t),
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(AppError::new(
                    ErrorCategory::MalformedDocument,
                    "parse_odp",
                    e.to_string(),
                ));
            }
            _ => {}
        }
    }

    if slides.is_empty() {
        return Err(AppError::new(
            ErrorCategory::MalformedDocument,
            "parse_odp",
            "ODP archive contains no readable slides",
        ));
    }
    Ok(OfficeContent::Presentation { slides })
}

fn extract_plain_xml_text(xml: &str, text_tag: &str) -> String {
    let mut reader = Reader::from_str(xml);
    let mut out = Vec::new();
    let mut in_t = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let qn = e.name();
                if local_name(qn.as_ref()) == text_tag {
                    in_t = true;
                }
            }
            Ok(Event::End(e)) => {
                let qn = e.name();
                if local_name(qn.as_ref()) == text_tag {
                    in_t = false;
                }
            }
            Ok(Event::Text(t)) if in_t => {
                let s = t.trim();
                if !s.is_empty() {
                    out.push(s.to_owned());
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out.join(" ")
}

fn extract_xml_paragraphs(
    xml: &str,
    para_tag: &str,
    text_tag: &str,
    limits: &SecurityLimits,
) -> Result<Vec<String>> {
    let mut reader = Reader::from_str(xml);
    let mut out = Vec::new();
    let mut in_p = false;
    let mut in_t = false;
    let mut cur = String::new();
    let mut depth = 0usize;
    loop {
        match reader.read_event() {
            Ok(Event::DocType(_)) => return Err(reject_dtd()),
            Ok(Event::Start(e)) => {
                depth += 1;
                xml_guard(depth, limits)?;
                let qn = e.name();
                let tag = local_name(qn.as_ref());
                if tag == para_tag {
                    in_p = true;
                    cur.clear();
                } else if in_p && tag == text_tag {
                    in_t = true;
                }
            }
            Ok(Event::End(e)) => {
                depth = depth.saturating_sub(1);
                let qn = e.name();
                let tag = local_name(qn.as_ref());
                if tag == text_tag {
                    in_t = false;
                } else if tag == para_tag && in_p {
                    in_p = false;
                    let s = cur.trim().to_owned();
                    if !s.is_empty() {
                        out.push(s);
                    }
                }
            }
            Ok(Event::Text(t)) if in_t => cur.push_str(&t),
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(AppError::new(
                    ErrorCategory::MalformedDocument,
                    "extract_xml_paragraphs",
                    e.to_string(),
                ));
            }
            _ => {}
        }
    }
    Ok(out)
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// Detects RTF, ODT, ODP, DOCX, or PPTX from header bytes (safe against non-ZIP data).
pub fn sniff_office_kind(header: &[u8]) -> Option<OfficeKind> {
    if header.starts_with(b"{\\rtf") {
        return Some(OfficeKind::Rtf);
    }
    if !header.starts_with(b"PK\x03\x04") {
        return None;
    }
    if header.len() >= 69
        && header[30..].starts_with(b"mimetypeapplication/vnd.oasis.opendocument.text")
    {
        return Some(OfficeKind::Odt);
    }
    if header.len() >= 77
        && header[30..].starts_with(b"mimetypeapplication/vnd.oasis.opendocument.presentation")
    {
        return Some(OfficeKind::Odp);
    }
    let prefix = &header[..header.len().min(4096)];
    if contains_bytes(prefix, b"word/document.xml") || contains_bytes(prefix, b"word/") {
        return Some(OfficeKind::Docx);
    }
    if contains_bytes(prefix, b"ppt/presentation.xml") || contains_bytes(prefix, b"ppt/") {
        return Some(OfficeKind::Pptx);
    }
    None
}

/// Registry factory matching DOCX, DOCM (read-only), ODT, RTF, PPTX, PPTM (read-only), and ODP.
#[derive(Debug, Default)]
pub struct OfficeFormatFactory;

impl FormatFactory for OfficeFormatFactory {
    fn id(&self) -> FormatId {
        "office"
    }

    fn display_name(&self) -> &'static str {
        "Office Document"
    }

    fn priority(&self) -> i32 {
        36
    }

    fn matches_magic(&self, header: &[u8]) -> bool {
        sniff_office_kind(header).is_some()
    }

    fn matches(&self, header: &[u8], extension_hint: Option<&str>) -> bool {
        sniff_office_kind(header).is_some() || OfficeKind::from_extension(extension_hint).is_some()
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
                "open_office",
                "cancelled before parsing",
            ));
        }
        Ok(Box::new(OfficeDocument::from_source(
            source.as_ref(),
            &SecurityLimits::default(),
        )?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zip_reader::build_test_zip;
    use omniview_document_source::MemorySource;

    #[test]
    fn parses_docx_headings_lists_tables_and_headers() {
        let doc_xml = br#"<w:document><w:body><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Project Brief</w:t></w:r></w:p><w:p><w:pPr><w:numPr/></w:pPr><w:r><w:t>First item</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:body></w:document>"#;
        let hdr_xml = br#"<w:hdr><w:p><w:r><w:t>OmniView Header</w:t></w:r></w:p></w:hdr>"#;
        let zip = build_test_zip(&[
            ("word/document.xml", doc_xml),
            ("word/header1.xml", hdr_xml),
        ]);
        let src = MemorySource::new("brief.docx", zip);
        let doc = OfficeDocument::from_source(&src, &SecurityLimits::default()).expect("docx");
        assert_eq!(doc.outline().len(), 1);
        assert_eq!(doc.outline()[0].title, "Project Brief");
        if let OfficeContent::Document {
            blocks, headers, ..
        } = &doc.content
        {
            assert_eq!(blocks.len(), 3);
            assert_eq!(headers, &["OmniView Header"]);
        } else {
            panic!("expected Document");
        }
        assert_eq!(doc.search_entries("first").len(), 1);
    }

    #[test]
    fn parses_odt_and_blocks_dtd_xxe() {
        let content = br#"<office:document-content><office:body><office:text><text:h text:outline-level="2">Section</text:h><text:p>Hello ODT</text:p></office:text></office:body></office:document-content>"#;
        let zip = build_test_zip(&[("content.xml", content)]);
        let src = MemorySource::new("notes.odt", zip);
        let doc = OfficeDocument::from_source(&src, &SecurityLimits::default()).expect("odt");
        assert_eq!(doc.outline()[0].title, "Section");
        assert_eq!(doc.search_entries("hello").len(), 1);

        let evil = br#"<!DOCTYPE x [<!ENTITY a "a">]><office:document-content/>"#;
        let evil_src = MemorySource::new("evil.odt", build_test_zip(&[("content.xml", evil)]));
        let err = OfficeDocument::from_source(&evil_src, &SecurityLimits::default())
            .expect_err("dtd blocked");
        assert_eq!(err.category(), ErrorCategory::SecurityLimit);
    }

    #[test]
    fn parses_rtf_skipping_metadata_groups() {
        let rtf = br#"{\rtf1\ansi{\fonttbl{\f0 Arial;}}Hello {\b OmniView}\par Second line}"#;
        let src = MemorySource::new("sample.rtf", rtf.to_vec());
        let doc = OfficeDocument::from_source(&src, &SecurityLimits::default()).expect("rtf");
        assert_eq!(doc.search_entries("omniview").len(), 1);
        assert_eq!(doc.search_entries("second").len(), 1);
        assert!(doc.search_entries("arial").is_empty());
    }

    #[test]
    fn parses_pptx_and_odp_slides_with_notes() {
        let s1 = br#"<p:sld><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>Intro Slide</a:t></a:r></a:p><a:p><a:r><a:t>Bullet one</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#;
        let n1 = br#"<p:notes><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>Say welcome</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:notes>"#;
        let rels = br#"<Relationships><Relationship Id="rId1" Target="../notesSlides/notesSlide1.xml"/></Relationships>"#;
        let pptx = build_test_zip(&[
            ("ppt/slides/slide1.xml", s1),
            ("ppt/notesSlides/notesSlide1.xml", n1),
            ("ppt/slides/_rels/slide1.xml.rels", rels),
        ]);
        let doc = OfficeDocument::from_source(
            &MemorySource::new("deck.pptx", pptx),
            &SecurityLimits::default(),
        )
        .expect("pptx");
        if let OfficeContent::Presentation { slides } = &doc.content {
            assert_eq!(slides.len(), 1);
            assert_eq!(slides[0].title, "Intro Slide");
            assert_eq!(slides[0].body, vec!["Bullet one"]);
            assert_eq!(slides[0].notes.as_deref(), Some("Say welcome"));
        } else {
            panic!("expected Presentation");
        }

        let odp_xml = br#"<office:document-content><office:body><office:presentation><draw:page><draw:frame><draw:text-box><text:p>ODP Title</text:p><text:p>Point A</text:p></draw:text-box></draw:frame><presentation:notes><draw:frame><draw:text-box><text:p>Presenter cue</text:p></draw:text-box></draw:frame></presentation:notes></draw:page></office:presentation></office:body></office:document-content>"#;
        let odp = OfficeDocument::from_source(
            &MemorySource::new("talk.odp", build_test_zip(&[("content.xml", odp_xml)])),
            &SecurityLimits::default(),
        )
        .expect("odp");
        assert_eq!(odp.search_entries("presenter").len(), 1);
    }

    #[test]
    fn parses_docx_rich_formatting_fonts_colors_and_page_layout() {
        let styles = br#"<w:styles><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Times New Roman"/><w:sz w:val="24"/></w:rPr></w:rPrDefault></w:docDefaults></w:styles>"#;
        let doc_xml = br#"<w:document><w:body><w:p><w:pPr><w:jc w:val="center"/><w:spacing w:before="240" w:after="120"/></w:pPr><w:r><w:t>Default </w:t></w:r><w:r><w:rPr><w:rFonts w:ascii="Georgia"/><w:sz w:val="32"/><w:b/><w:i/><w:u w:val="single"/><w:strike/><w:color w:val="C0392B"/><w:highlight w:val="yellow"/></w:rPr><w:t>Styled</w:t></w:r></w:p><w:p><w:r><w:br w:type="page"/></w:r></w:p><w:tbl><w:tr><w:tc><w:tcPr><w:shd w:fill="E0F2FE"/></w:tcPr><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1080" w:bottom="1440" w:left="1080"/></w:sectPr></w:body></w:document>"#;
        let zip = build_test_zip(&[("word/styles.xml", styles), ("word/document.xml", doc_xml)]);
        let doc = OfficeDocument::from_source(
            &MemorySource::new("styled.docx", zip),
            &SecurityLimits::default(),
        )
        .expect("styled docx");

        let OfficeContent::Document {
            blocks,
            page_layout,
            ..
        } = &doc.content
        else {
            panic!("expected Document");
        };
        assert!((page_layout.width_pt - 595.3).abs() < 0.2);
        assert!((page_layout.margin_left_pt - 54.0).abs() < 0.2);

        let DocBlock::RichParagraph { style, runs, .. } = &blocks[0] else {
            panic!("expected RichParagraph");
        };
        assert_eq!(style.align, TextAlign::Center);
        assert!((style.space_before_pt - 12.0).abs() < 0.1);
        assert!((style.space_after_pt - 6.0).abs() < 0.1);
        assert_eq!(
            runs[0].style.font_family.as_deref(),
            Some("Times New Roman")
        );
        assert_eq!(runs[0].style.font_size_pt, Some(12.0));
        assert_eq!(runs[1].style.font_family.as_deref(), Some("Georgia"));
        assert_eq!(runs[1].style.font_size_pt, Some(16.0));
        assert!(
            runs[1].style.bold
                && runs[1].style.italic
                && runs[1].style.underline
                && runs[1].style.strikethrough
        );
        assert_eq!(runs[1].style.color_rgb, Some([0xC0, 0x39, 0x2B]));
        assert_eq!(runs[1].style.highlight_rgb, Some([0xFF, 0xF5, 0x9D]));
        assert!(matches!(blocks[1], DocBlock::PageBreak));
        let DocBlock::RichTable { rows } = &blocks[2] else {
            panic!("expected RichTable");
        };
        assert_eq!(rows[0][0].shading_rgb, Some([0xE0, 0xF2, 0xFE]));
    }
}
