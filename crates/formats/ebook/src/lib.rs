//! UI-independent offline **EPUB**, **FB2**, and **HTML** reader engine for OmniView.
//!
//! Pure safe Rust (`unsafe_code = "deny"`). Zero network access, JavaScript disabled,
//! DTD/DOCTYPE blocked, archive traversal and decompression-bomb limits enforced via
//! `omniview-document-security`.

mod html_parser;
mod zip_reader;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use omniview_core::{AppError, ErrorCategory, Result};
use omniview_document_jobs::CancellationToken;
use omniview_document_model::{
    DocumentCapabilities, DocumentMetadata, FormatId, OpenedDocument, OutlineItem, SearchMatch,
};
use omniview_document_registry::FormatFactory;
use omniview_document_security::{
    SecurityLimits, check_document_size, resolve_safe_local_relative, validate_archive_entry_path,
};
use omniview_document_source::DocumentSource;
use omniview_format_media::{DecodedImage, decode_image_bytes};
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::html_parser::parse_html;
use crate::zip_reader::{ZipEntry, ZipError, index_zip, read_entry_bytes, read_entry_utf8};

const MAX_EMBEDDED_IMAGES: usize = 64;
const MAX_SINGLE_IMAGE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_CHAPTERS: usize = 512;

/// Supported ebook and offline web document formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EbookKind {
    Epub,
    Fb2,
    Html,
}

impl EbookKind {
    pub fn from_extension(ext: Option<&str>) -> Option<Self> {
        match ext.map(|e| e.to_ascii_lowercase()).as_deref() {
            Some("epub") => Some(Self::Epub),
            Some("fb2") => Some(Self::Fb2),
            Some("html" | "htm" | "xhtml") => Some(Self::Html),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Epub => "EPUB",
            Self::Fb2 => "FB2",
            Self::Html => "HTML",
        }
    }
}

/// Inline styled text span within a paragraph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineRun {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub underline: bool,
    pub strike: bool,
    pub link: Option<String>,
}

/// Structured content block within a chapter or HTML document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BookBlock {
    Heading {
        level: u8,
        text: String,
    },
    Paragraph {
        runs: Vec<InlineRun>,
    },
    Blockquote {
        text: String,
    },
    CodeBlock {
        code: String,
    },
    ListItem {
        ordered: bool,
        index: usize,
        text: String,
    },
    Table {
        rows: Vec<Vec<String>>,
    },
    Image {
        src: String,
        alt: String,
        asset_id: Option<String>,
        blocked_remote: bool,
    },
    Rule,
}

impl BookBlock {
    fn plain_text(&self) -> String {
        match self {
            Self::Heading { text, .. }
            | Self::Blockquote { text }
            | Self::ListItem { text, .. } => text.clone(),
            Self::Paragraph { runs } => runs.iter().map(|r| r.text.as_str()).collect(),
            Self::CodeBlock { code } => code.clone(),
            Self::Table { rows } => rows
                .iter()
                .map(|r| r.join(" "))
                .collect::<Vec<_>>()
                .join(" "),
            Self::Image { alt, .. } => alt.clone(),
            Self::Rule => String::new(),
        }
    }
}

/// Single readable chapter (spine item in EPUB, `<section>` in FB2, or page in HTML).
#[derive(Debug, Clone)]
pub struct BookChapter {
    pub title: String,
    pub blocks: Vec<BookBlock>,
    pub word_count: usize,
}

impl BookChapter {
    fn new(title: String, blocks: Vec<BookBlock>) -> Self {
        let word_count = blocks
            .iter()
            .map(|b| b.plain_text().split_whitespace().count())
            .sum();
        Self {
            title,
            blocks,
            word_count,
        }
    }
}

/// Parsed offline ebook or static HTML document.
#[derive(Debug)]
pub struct EbookDocument {
    pub kind: EbookKind,
    pub metadata: DocumentMetadata,
    pub title: String,
    pub author: Option<String>,
    pub language: Option<String>,
    pub chapters: Vec<BookChapter>,
    pub outline: Vec<OutlineItem>,
    pub images: HashMap<String, Arc<DecodedImage>>,
    pub blocked_scripts: usize,
    pub blocked_remote_assets: usize,
}

impl EbookDocument {
    /// Opens an EPUB, FB2, or offline HTML document from a [`DocumentSource`].
    pub fn from_source(
        source: &dyn DocumentSource,
        base_dir: Option<&Path>,
        limits: &SecurityLimits,
    ) -> Result<Self> {
        if let Some(len) = source.byte_len() {
            check_document_size(limits, len)?;
        }
        let mut reader = source.open_read()?;
        let mut bytes =
            Vec::with_capacity(source.byte_len().unwrap_or(0).min(16 * 1024 * 1024) as usize);
        std::io::Read::read_to_end(
            &mut std::io::Read::take(&mut reader, limits.max_document_bytes.saturating_add(1)),
            &mut bytes,
        )
        .map_err(|e| AppError::new(ErrorCategory::Io, "read_ebook", format!("read failed: {e}")))?;
        check_document_size(limits, bytes.len() as u64)?;

        let ext = source.extension_hint();
        let kind = sniff_kind(&bytes, ext).ok_or_else(|| {
            AppError::new(
                ErrorCategory::UnsupportedFormat,
                "open_ebook",
                "unrecognized ebook or HTML document",
            )
        })?;
        let fallback_title = source
            .display_name()
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("Untitled")
            .to_owned();

        let mut doc = match kind {
            EbookKind::Epub => parse_epub(&bytes, &fallback_title, limits)?,
            EbookKind::Fb2 => parse_fb2(&bytes, &fallback_title, limits)?,
            EbookKind::Html => parse_offline_html(&bytes, &fallback_title, base_dir, limits)?,
        };
        doc.metadata.byte_len = Some(bytes.len() as u64);
        doc.metadata.page_count = Some(doc.chapters.len());
        Ok(doc)
    }

    /// Searches across all chapters case-insensitively, returning `(chapter_index, excerpt)`.
    pub fn search_entries(&self, query: &str) -> Vec<(usize, String)> {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let mut hits = Vec::new();
        for (ch_idx, chapter) in self.chapters.iter().enumerate() {
            for block in &chapter.blocks {
                let text = block.plain_text();
                if text.to_ascii_lowercase().contains(&q) {
                    let snippet = truncate_chars(&text, 80);
                    hits.push((ch_idx, snippet));
                    if hits.len() >= 500 {
                        return hits;
                    }
                }
            }
        }
        hits
    }

    pub fn total_words(&self) -> usize {
        self.chapters.iter().map(|c| c.word_count).sum()
    }
}

impl OpenedDocument for EbookDocument {
    fn format_id(&self) -> FormatId {
        "ebook"
    }

    fn metadata(&self) -> &DocumentMetadata {
        &self.metadata
    }

    fn capabilities(&self) -> DocumentCapabilities {
        DocumentCapabilities {
            paginated: false,
            reflowable: true,
            tabular: false,
            searchable: true,
            selectable_text: true,
            has_outline: !self.outline.is_empty(),
            supports_password: false,
        }
    }

    fn outline(&self) -> Vec<OutlineItem> {
        self.outline.clone()
    }

    fn search(&self, query: &str) -> Result<Vec<SearchMatch>> {
        Ok(self
            .search_entries(query)
            .into_iter()
            .map(|(ch_idx, excerpt)| SearchMatch {
                page_index: Some(ch_idx),
                excerpt,
                byte_offset: None,
            })
            .collect())
    }
}

/// Registry factory for EPUB, FB2, and offline HTML files.
#[derive(Debug, Default)]
pub struct EbookFormatFactory;

impl FormatFactory for EbookFormatFactory {
    fn id(&self) -> FormatId {
        "ebook"
    }

    fn display_name(&self) -> &'static str {
        "Ebook / HTML"
    }

    fn priority(&self) -> i32 {
        38
    }

    fn matches_magic(&self, header: &[u8]) -> bool {
        sniff_magic_kind(header).is_some()
    }

    fn matches(&self, header: &[u8], extension_hint: Option<&str>) -> bool {
        sniff_kind(header, extension_hint).is_some()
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
                "open_ebook",
                "cancelled before parsing",
            ));
        }
        Ok(Box::new(EbookDocument::from_source(
            source.as_ref(),
            None,
            &SecurityLimits::default(),
        )?))
    }
}

fn sniff_magic_kind(header: &[u8]) -> Option<EbookKind> {
    if header.starts_with(b"PK\x03\x04")
        && header.len() >= 58
        && header[30..].starts_with(b"mimetypeapplication/epub+zip")
    {
        return Some(EbookKind::Epub);
    }
    let trim_start = header
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(header.len());
    let sample = &header[trim_start..header.len().min(trim_start + 128)];
    let lower = String::from_utf8_lossy(sample).to_ascii_lowercase();
    if lower.starts_with("<fictionbook") || lower.contains("<fictionbook") {
        Some(EbookKind::Fb2)
    } else if lower.starts_with("<!doctype html") || lower.starts_with("<html") {
        Some(EbookKind::Html)
    } else {
        None
    }
}

fn sniff_kind(header: &[u8], ext: Option<&str>) -> Option<EbookKind> {
    sniff_magic_kind(header).or_else(|| EbookKind::from_extension(ext))
}

// ---------------------------------------------------------------------------
// EPUB 2 / EPUB 3 parser
// ---------------------------------------------------------------------------

fn parse_epub(
    bytes: &[u8],
    fallback_title: &str,
    limits: &SecurityLimits,
) -> Result<EbookDocument> {
    let entries = index_zip(bytes, limits).map_err(map_zip_err)?;
    let opf_path = find_opf_path(bytes, &entries, limits)?;
    let opf_entry = entries.get(&opf_path).ok_or_else(|| {
        AppError::new(
            ErrorCategory::MalformedDocument,
            "parse_epub",
            format!("OPF package file not found: {opf_path}"),
        )
    })?;
    let opf_xml = read_entry_utf8(bytes, opf_entry, limits).map_err(map_zip_err)?;
    let opf_dir = parent_zip_dir(&opf_path);

    let (title_opt, author, language, manifest, spine) = parse_opf(&opf_xml, limits)?;
    let title = title_opt.unwrap_or_else(|| fallback_title.to_owned());

    // Resolve optional NCX / EPUB3 nav titles for friendlier TOC labels.
    let mut toc_titles: HashMap<String, String> = HashMap::new();
    for (_id, href, media_type) in manifest.values() {
        let full = resolve_zip_path(&opf_dir, href);
        if media_type.contains("ncx")
            && let Some(entry) = entries.get(&full)
            && let Ok(ncx_xml) = read_entry_utf8(bytes, entry, limits)
        {
            collect_ncx_titles(&ncx_xml, &parent_zip_dir(&full), &mut toc_titles);
        }
    }

    let mut chapters = Vec::new();
    let mut outline = Vec::new();
    let mut images: HashMap<String, Arc<DecodedImage>> = HashMap::new();
    let mut blocked_scripts = 0usize;
    let mut blocked_remote_assets = 0usize;

    for idref in spine.iter().take(MAX_CHAPTERS) {
        let Some((_id, href, _media)) = manifest.get(idref) else {
            continue;
        };
        let full_path = resolve_zip_path(&opf_dir, href);
        let Some(entry) = entries.get(&full_path) else {
            continue;
        };
        let Ok(xhtml) = read_entry_utf8(bytes, entry, limits) else {
            continue;
        };
        let mut parsed = parse_html(&xhtml, limits.max_xml_depth);
        blocked_scripts += parsed.blocked_scripts;
        blocked_remote_assets += parsed.blocked_remote_assets;

        let ch_dir = parent_zip_dir(&full_path);
        for block in &mut parsed.blocks {
            if let BookBlock::Image {
                src,
                asset_id,
                blocked_remote: false,
                ..
            } = block
                && images.len() < MAX_EMBEDDED_IMAGES
            {
                let img_path = resolve_zip_path(&ch_dir, src);
                if validate_archive_entry_path(&img_path).is_ok()
                    && let Some(img_entry) = entries.get(&img_path)
                    && img_entry.uncompressed_size <= MAX_SINGLE_IMAGE_BYTES
                    && let Ok(raw) = read_entry_bytes(bytes, img_entry, limits)
                    && let Ok(decoded) = decode_image_bytes(&raw, 0, limits)
                {
                    let key = img_path;
                    images
                        .entry(key.clone())
                        .or_insert_with(|| Arc::new(decoded));
                    *asset_id = Some(key);
                }
            }
        }

        let heading_title = parsed.blocks.iter().find_map(|b| match b {
            BookBlock::Heading { text, .. } => Some(text.clone()),
            _ => None,
        });
        let chapter_title = toc_titles
            .get(&full_path)
            .cloned()
            .or(heading_title)
            .or(parsed.title)
            .unwrap_or_else(|| format!("Chapter {}", chapters.len() + 1));

        let ch_idx = chapters.len();
        outline.push(OutlineItem {
            title: chapter_title.clone(),
            page_index: Some(ch_idx),
            anchor: None,
            children: Vec::new(),
        });
        chapters.push(BookChapter::new(chapter_title, parsed.blocks));
    }

    if chapters.is_empty() {
        return Err(AppError::new(
            ErrorCategory::MalformedDocument,
            "parse_epub",
            "EPUB archive contains no readable spine chapters",
        ));
    }

    Ok(EbookDocument {
        kind: EbookKind::Epub,
        metadata: DocumentMetadata {
            title: Some(title.clone()),
            author: author.clone(),
            subject: language.clone(),
            page_count: Some(chapters.len()),
            byte_len: None,
            is_encrypted: false,
        },
        title,
        author,
        language,
        chapters,
        outline,
        images,
        blocked_scripts,
        blocked_remote_assets,
    })
}

fn find_opf_path(
    bytes: &[u8],
    entries: &HashMap<String, ZipEntry>,
    limits: &SecurityLimits,
) -> Result<String> {
    if let Some(entry) = entries.get("META-INF/container.xml") {
        let xml = read_entry_utf8(bytes, entry, limits).map_err(map_zip_err)?;
        let mut reader = Reader::from_str(&xml);
        loop {
            match reader.read_event() {
                Ok(Event::DocType(_)) => return Err(reject_dtd()),
                Ok(Event::Empty(e)) | Ok(Event::Start(e)) => {
                    let qn = e.name();
                    if local_name(qn.as_ref()) == "rootfile" {
                        for attr in e.attributes().flatten() {
                            if local_name(attr.key.as_ref()) == "full-path" {
                                let path = attr.value.into_owned();
                                validate_archive_entry_path(&path)?;
                                return Ok(path);
                            }
                        }
                    }
                }
                Ok(Event::Eof) => break,
                Err(e) => {
                    return Err(AppError::new(
                        ErrorCategory::MalformedDocument,
                        "parse_epub",
                        e.to_string(),
                    ));
                }
                _ => {}
            }
        }
    }
    entries
        .keys()
        .find(|k| k.to_ascii_lowercase().ends_with(".opf"))
        .cloned()
        .ok_or_else(|| {
            AppError::new(
                ErrorCategory::MalformedDocument,
                "parse_epub",
                "missing OPF package descriptor in EPUB",
            )
        })
}

type OpfParsed = (
    Option<String>,
    Option<String>,
    Option<String>,
    HashMap<String, (String, String, String)>,
    Vec<String>,
);

fn parse_opf(xml: &str, limits: &SecurityLimits) -> Result<OpfParsed> {
    let mut reader = Reader::from_str(xml);
    let mut title = None;
    let mut author = None;
    let mut language = None;
    let mut manifest = HashMap::new();
    let mut spine = Vec::new();
    let mut active_meta: Option<&'static str> = None;
    let mut depth = 0usize;

    loop {
        match reader.read_event() {
            Ok(Event::DocType(_)) => return Err(reject_dtd()),
            Ok(Event::Start(e)) => {
                depth += 1;
                if depth > limits.max_xml_depth {
                    return Err(AppError::new(
                        ErrorCategory::SecurityLimit,
                        "parse_epub",
                        "XML nesting depth exceeded",
                    ));
                }
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    "title" => active_meta = Some("title"),
                    "creator" => active_meta = Some("creator"),
                    "language" => active_meta = Some("language"),
                    "item" => {
                        let mut id = String::new();
                        let mut href = String::new();
                        let mut mt = String::new();
                        for attr in e.attributes().flatten() {
                            match local_name(attr.key.as_ref()) {
                                "id" => id = attr.value.into_owned(),
                                "href" => href = attr.value.into_owned(),
                                "media-type" => mt = attr.value.into_owned(),
                                _ => {}
                            }
                        }
                        if !id.is_empty() && !href.is_empty() {
                            manifest.insert(id.clone(), (id, href, mt));
                        }
                    }
                    "itemref" => {
                        for attr in e.attributes().flatten() {
                            if local_name(attr.key.as_ref()) == "idref" {
                                spine.push(attr.value.into_owned());
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    "item" => {
                        let mut id = String::new();
                        let mut href = String::new();
                        let mut mt = String::new();
                        for attr in e.attributes().flatten() {
                            match local_name(attr.key.as_ref()) {
                                "id" => id = attr.value.into_owned(),
                                "href" => href = attr.value.into_owned(),
                                "media-type" => mt = attr.value.into_owned(),
                                _ => {}
                            }
                        }
                        if !id.is_empty() && !href.is_empty() {
                            manifest.insert(id.clone(), (id, href, mt));
                        }
                    }
                    "itemref" => {
                        for attr in e.attributes().flatten() {
                            if local_name(attr.key.as_ref()) == "idref" {
                                spine.push(attr.value.into_owned());
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(t)) => {
                let val = t.trim();
                if !val.is_empty() {
                    match active_meta {
                        Some("title") if title.is_none() => title = Some(val.to_owned()),
                        Some("creator") if author.is_none() => author = Some(val.to_owned()),
                        Some("language") if language.is_none() => language = Some(val.to_owned()),
                        _ => {}
                    }
                }
            }
            Ok(Event::End(_)) => {
                depth = depth.saturating_sub(1);
                active_meta = None;
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(AppError::new(
                    ErrorCategory::MalformedDocument,
                    "parse_epub",
                    e.to_string(),
                ));
            }
            _ => {}
        }
    }
    Ok((title, author, language, manifest, spine))
}

fn collect_ncx_titles(xml: &str, ncx_dir: &str, out: &mut HashMap<String, String>) {
    let mut reader = Reader::from_str(xml);
    let mut in_text = false;
    let mut cur_label = String::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let qn = e.name();
                if local_name(qn.as_ref()) == "text" {
                    in_text = true;
                    cur_label.clear();
                } else if local_name(qn.as_ref()) == "content" {
                    for attr in e.attributes().flatten() {
                        if local_name(attr.key.as_ref()) == "src" && !cur_label.is_empty() {
                            let clean = attr.value.split('#').next().unwrap_or("");
                            let resolved = resolve_zip_path(ncx_dir, clean);
                            out.entry(resolved).or_insert_with(|| cur_label.clone());
                        }
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                let qn = e.name();
                if local_name(qn.as_ref()) == "content" {
                    for attr in e.attributes().flatten() {
                        if local_name(attr.key.as_ref()) == "src" && !cur_label.is_empty() {
                            let clean = attr.value.split('#').next().unwrap_or("");
                            let resolved = resolve_zip_path(ncx_dir, clean);
                            out.entry(resolved).or_insert_with(|| cur_label.clone());
                        }
                    }
                }
            }
            Ok(Event::Text(t)) if in_text => cur_label.push_str(&t),
            Ok(Event::End(e)) => {
                let qn = e.name();
                if local_name(qn.as_ref()) == "text" {
                    in_text = false;
                    cur_label = cur_label.trim().to_owned();
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// FictionBook 2 (FB2) parser
// ---------------------------------------------------------------------------

fn parse_fb2(bytes: &[u8], fallback_title: &str, limits: &SecurityLimits) -> Result<EbookDocument> {
    let xml = std::str::from_utf8(bytes).map_err(|_| {
        AppError::new(
            ErrorCategory::MalformedDocument,
            "parse_fb2",
            "FB2 file is not valid UTF-8",
        )
    })?;

    let mut reader = Reader::from_str(xml);
    let mut title = None;
    let mut author_parts: Vec<String> = Vec::new();
    let mut language = None;
    let mut chapters: Vec<BookChapter> = Vec::new();
    let mut outline: Vec<OutlineItem> = Vec::new();
    let mut images: HashMap<String, Arc<DecodedImage>> = HashMap::new();

    let mut in_title_info = false;
    let mut in_body = false;
    let mut in_section_title = false;
    let mut in_p = false;
    let mut in_poem_line = false;
    let mut in_binary_id: Option<String> = None;
    let mut binary_buf = String::new();
    let mut meta_tag: Option<&'static str> = None;

    let mut cur_chapter_title = String::new();
    let mut cur_blocks: Vec<BookBlock> = Vec::new();
    let mut cur_runs: Vec<InlineRun> = Vec::new();
    let mut bold = false;
    let mut italic = false;
    let mut depth = 0usize;

    let finish_section = |chapters: &mut Vec<BookChapter>,
                          outline: &mut Vec<OutlineItem>,
                          cur_title: &mut String,
                          cur_blocks: &mut Vec<BookBlock>| {
        if cur_blocks.is_empty() && cur_title.is_empty() {
            return;
        }
        let ch_title = if cur_title.trim().is_empty() {
            format!("Chapter {}", chapters.len() + 1)
        } else {
            cur_title.trim().to_owned()
        };
        let ch_idx = chapters.len();
        outline.push(OutlineItem {
            title: ch_title.clone(),
            page_index: Some(ch_idx),
            anchor: None,
            children: Vec::new(),
        });
        chapters.push(BookChapter::new(ch_title, std::mem::take(cur_blocks)));
        cur_title.clear();
    };

    loop {
        match reader.read_event() {
            Ok(Event::DocType(_)) => return Err(reject_dtd()),
            Ok(Event::Start(e)) => {
                depth += 1;
                if depth > limits.max_xml_depth {
                    return Err(AppError::new(
                        ErrorCategory::SecurityLimit,
                        "parse_fb2",
                        "XML nesting depth exceeded",
                    ));
                }
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    "title-info" => in_title_info = true,
                    "book-title" if in_title_info => meta_tag = Some("title"),
                    "first-name" | "last-name" if in_title_info => meta_tag = Some("author"),
                    "lang" if in_title_info => meta_tag = Some("lang"),
                    "body" => in_body = true,
                    "section" if in_body => {
                        finish_section(
                            &mut chapters,
                            &mut outline,
                            &mut cur_chapter_title,
                            &mut cur_blocks,
                        );
                    }
                    "title" if in_body => in_section_title = true,
                    "subtitle" if in_body => {
                        in_p = true;
                        cur_runs.clear();
                    }
                    "p" | "cite" if in_body => {
                        in_p = true;
                        cur_runs.clear();
                    }
                    "v" if in_body => {
                        in_poem_line = true;
                        cur_runs.clear();
                    }
                    "strong" => bold = true,
                    "emphasis" => italic = true,
                    "image" if in_body => {
                        if let Some(id) = fb2_image_id(&e) {
                            cur_blocks.push(BookBlock::Image {
                                src: id.clone(),
                                alt: String::new(),
                                asset_id: Some(id),
                                blocked_remote: false,
                            });
                        }
                    }
                    "binary" => {
                        for attr in e.attributes().flatten() {
                            if local_name(attr.key.as_ref()) == "id" {
                                in_binary_id = Some(attr.value.into_owned());
                                binary_buf.clear();
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let qn = e.name();
                if local_name(qn.as_ref()) == "image"
                    && in_body
                    && let Some(id) = fb2_image_id(&e)
                {
                    cur_blocks.push(BookBlock::Image {
                        src: id.clone(),
                        alt: String::new(),
                        asset_id: Some(id),
                        blocked_remote: false,
                    });
                } else if local_name(qn.as_ref()) == "empty-line" && in_body {
                    cur_blocks.push(BookBlock::Rule);
                }
            }
            Ok(Event::Text(t)) => {
                if in_binary_id.is_some() {
                    binary_buf.push_str(&t);
                } else if let Some(tag) = meta_tag {
                    let v = t.trim();
                    if !v.is_empty() {
                        match tag {
                            "title" if title.is_none() => title = Some(v.to_owned()),
                            "author" => author_parts.push(v.to_owned()),
                            "lang" if language.is_none() => language = Some(v.to_owned()),
                            _ => {}
                        }
                    }
                } else if in_section_title && in_p {
                    if !cur_chapter_title.is_empty() {
                        cur_chapter_title.push(' ');
                    }
                    cur_chapter_title.push_str(t.trim());
                } else if in_p || in_poem_line {
                    cur_runs.push(InlineRun {
                        text: t.to_string(),
                        bold,
                        italic,
                        code: false,
                        underline: false,
                        strike: false,
                        link: None,
                    });
                }
            }
            Ok(Event::End(e)) => {
                depth = depth.saturating_sub(1);
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    "title-info" => in_title_info = false,
                    "book-title" | "first-name" | "last-name" | "lang" => meta_tag = None,
                    "body" => {
                        finish_section(
                            &mut chapters,
                            &mut outline,
                            &mut cur_chapter_title,
                            &mut cur_blocks,
                        );
                        in_body = false;
                    }
                    "section" if in_body => {
                        finish_section(
                            &mut chapters,
                            &mut outline,
                            &mut cur_chapter_title,
                            &mut cur_blocks,
                        );
                    }
                    "title" if in_body => in_section_title = false,
                    "subtitle" if in_p => {
                        in_p = false;
                        let text: String = cur_runs.iter().map(|r| r.text.as_str()).collect();
                        let t = text.trim().to_owned();
                        if !t.is_empty() {
                            cur_blocks.push(BookBlock::Heading { level: 2, text: t });
                        }
                        cur_runs.clear();
                    }
                    "p" | "cite" if in_p => {
                        in_p = false;
                        if !in_section_title && !cur_runs.is_empty() {
                            let plain: String = cur_runs.iter().map(|r| r.text.as_str()).collect();
                            if !plain.trim().is_empty() {
                                if local_name(qn.as_ref()) == "cite" {
                                    cur_blocks.push(BookBlock::Blockquote {
                                        text: plain.trim().to_owned(),
                                    });
                                } else {
                                    cur_blocks.push(BookBlock::Paragraph {
                                        runs: std::mem::take(&mut cur_runs),
                                    });
                                }
                            }
                        }
                        cur_runs.clear();
                    }
                    "v" if in_poem_line => {
                        in_poem_line = false;
                        let plain: String = cur_runs.iter().map(|r| r.text.as_str()).collect();
                        if !plain.trim().is_empty() {
                            cur_blocks.push(BookBlock::Blockquote {
                                text: plain.trim().to_owned(),
                            });
                        }
                        cur_runs.clear();
                    }
                    "strong" => bold = false,
                    "emphasis" => italic = false,
                    "binary" => {
                        if let Some(id) = in_binary_id.take()
                            && images.len() < MAX_EMBEDDED_IMAGES
                            && let Some(raw) = decode_base64(&binary_buf)
                            && let Ok(decoded) = decode_image_bytes(&raw, 0, limits)
                        {
                            images.insert(id, Arc::new(decoded));
                        }
                        binary_buf.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(AppError::new(
                    ErrorCategory::MalformedDocument,
                    "parse_fb2",
                    e.to_string(),
                ));
            }
            _ => {}
        }
    }

    if chapters.is_empty() {
        return Err(AppError::new(
            ErrorCategory::MalformedDocument,
            "parse_fb2",
            "FB2 document contains no readable sections",
        ));
    }

    let final_title = title.unwrap_or_else(|| fallback_title.to_owned());
    let author = (!author_parts.is_empty()).then(|| author_parts.join(" "));
    Ok(EbookDocument {
        kind: EbookKind::Fb2,
        metadata: DocumentMetadata {
            title: Some(final_title.clone()),
            author: author.clone(),
            subject: language.clone(),
            page_count: Some(chapters.len()),
            byte_len: None,
            is_encrypted: false,
        },
        title: final_title,
        author,
        language,
        chapters,
        outline,
        images,
        blocked_scripts: 0,
        blocked_remote_assets: 0,
    })
}

fn fb2_image_id(e: &quick_xml::events::BytesStart<'_>) -> Option<String> {
    for attr in e.attributes().flatten() {
        if local_name(attr.key.as_ref()) == "href" {
            let v = attr.value.into_owned();
            return Some(v.trim_start_matches('#').to_owned());
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Offline HTML parser
// ---------------------------------------------------------------------------

fn parse_offline_html(
    bytes: &[u8],
    fallback_title: &str,
    base_dir: Option<&Path>,
    limits: &SecurityLimits,
) -> Result<EbookDocument> {
    let html = String::from_utf8_lossy(bytes);
    let mut parsed = parse_html(&html, limits.max_xml_depth);

    let mut images: HashMap<String, Arc<DecodedImage>> = HashMap::new();
    if let Some(dir) = base_dir {
        for block in &mut parsed.blocks {
            if let BookBlock::Image {
                src,
                asset_id,
                blocked_remote: false,
                ..
            } = block
                && images.len() < MAX_EMBEDDED_IMAGES
                && let Ok(resolved) = resolve_safe_local_relative(dir, src)
                && let Ok(raw) = std::fs::read(&resolved)
                && raw.len() as u64 <= limits.max_archive_entry_bytes
                && let Ok(decoded) = decode_image_bytes(&raw, 0, limits)
            {
                let key = src.clone();
                images
                    .entry(key.clone())
                    .or_insert_with(|| Arc::new(decoded));
                *asset_id = Some(key);
            }
        }
    }

    let mut outline = Vec::new();
    for block in &parsed.blocks {
        if let BookBlock::Heading { text, .. } = block {
            outline.push(OutlineItem {
                title: text.clone(),
                page_index: Some(0),
                anchor: None,
                children: Vec::new(),
            });
        }
    }

    let title = parsed.title.unwrap_or_else(|| fallback_title.to_owned());
    let chapter = BookChapter::new(title.clone(), parsed.blocks);
    Ok(EbookDocument {
        kind: EbookKind::Html,
        metadata: DocumentMetadata {
            title: Some(title.clone()),
            author: None,
            subject: None,
            page_count: Some(1),
            byte_len: None,
            is_encrypted: false,
        },
        title,
        author: None,
        language: None,
        chapters: vec![chapter],
        outline,
        images,
        blocked_scripts: parsed.blocked_scripts,
        blocked_remote_assets: parsed.blocked_remote_assets,
    })
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn parent_zip_dir(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((dir, _)) => dir.to_owned(),
        None => String::new(),
    }
}

fn resolve_zip_path(base_dir: &str, href: &str) -> String {
    let clean_href = href.split('#').next().unwrap_or(href);
    let combined = if base_dir.is_empty() || clean_href.starts_with('/') {
        clean_href.trim_start_matches('/').to_owned()
    } else {
        format!("{base_dir}/{clean_href}")
    };
    let mut parts: Vec<&str> = Vec::new();
    for seg in combined.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn local_name(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, l)| l)
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_owned()
    } else {
        let mut out: String = s.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

fn reject_dtd() -> AppError {
    AppError::new(
        ErrorCategory::SecurityLimit,
        "xml_dtd_blocked",
        "DOCTYPE/DTD declarations are blocked for security",
    )
}

fn map_zip_err(err: ZipError) -> AppError {
    let category = match err {
        ZipError::SecurityLimit(_) => ErrorCategory::SecurityLimit,
        _ => ErrorCategory::MalformedDocument,
    };
    AppError::new(category, "epub_zip", err.to_string())
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut buf = Vec::with_capacity(input.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            buf.push(((acc >> bits) & 0xFF) as u8);
        }
    }
    Some(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zip_reader::build_test_zip;
    use omniview_document_source::MemorySource;

    #[test]
    fn parses_epub_spine_toc_formatting_and_blocks_scripts() {
        let container = br#"<?xml version="1.0"?><container version="1.0"><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#;
        let opf = br#"<?xml version="1.0"?><package><metadata><dc:title>Sample Book</dc:title><dc:creator>Ada Lovelace</dc:creator><dc:language>en</dc:language></metadata><manifest><item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/><item id="ch2" href="ch2.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="ch1"/><itemref idref="ch2"/></spine></package>"#;
        let ch1 = br#"<html><body><h1>Chapter One</h1><p>Hello <b>bold</b> world.</p><script>alert(1)</script><img src="https://evil.example/track.png" alt="tracker"/></body></html>"#;
        let ch2 = br#"<html><body><h1>Chapter Two</h1><p>Final chapter text.</p></body></html>"#;
        let zip = build_test_zip(&[
            ("META-INF/container.xml", container),
            ("OEBPS/content.opf", opf),
            ("OEBPS/ch1.xhtml", ch1),
            ("OEBPS/ch2.xhtml", ch2),
        ]);
        let src = MemorySource::new("sample.epub", zip);
        let doc = EbookDocument::from_source(&src, None, &SecurityLimits::default()).expect("epub");
        assert_eq!(doc.title, "Sample Book");
        assert_eq!(doc.author.as_deref(), Some("Ada Lovelace"));
        assert_eq!(doc.chapters.len(), 2);
        assert_eq!(doc.outline.len(), 2);
        assert_eq!(doc.blocked_scripts, 1);
        assert_eq!(doc.blocked_remote_assets, 1);
        assert_eq!(doc.search_entries("final").len(), 1);
    }

    #[test]
    fn parses_fb2_metadata_sections_and_blocks_dtd() {
        let fb2 = br#"<?xml version="1.0"?><FictionBook><description><title-info><book-title>Star Voyage</book-title><author><first-name>Jane</first-name><last-name>Doe</last-name></author><lang>en</lang></title-info></description><body><section><title><p>Departure</p></title><p>Engines engaged.</p><cite>To infinity.</cite></section></body></FictionBook>"#;
        let src = MemorySource::new("voyage.fb2", fb2.to_vec());
        let doc = EbookDocument::from_source(&src, None, &SecurityLimits::default()).expect("fb2");
        assert_eq!(doc.title, "Star Voyage");
        assert_eq!(doc.author.as_deref(), Some("Jane Doe"));
        assert_eq!(doc.chapters.len(), 1);
        assert_eq!(doc.chapters[0].title, "Departure");
        assert_eq!(doc.search_entries("engines").len(), 1);

        let dtd_fb2 =
            br#"<!DOCTYPE FictionBook [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><FictionBook/>"#;
        let bad = MemorySource::new("bad.fb2", dtd_fb2.to_vec());
        let err = EbookDocument::from_source(&bad, None, &SecurityLimits::default())
            .expect_err("DTD must be rejected");
        assert_eq!(err.category(), ErrorCategory::SecurityLimit);
    }

    #[test]
    fn parses_offline_html_blocks_js_and_remote_assets() {
        let html = br#"<!doctype html><html><head><title>Offline Guide</title><link rel="stylesheet" href="https://cdn.example/a.css"><script>steal()</script></head><body><h1>Welcome</h1><p>Safe <em>local</em> content with <a href="javascript:alert(1)">bad</a> and <a href="https://example.org">ok</a>.</p><pre>let x = 1;</pre><table><tr><th>K</th><th>V</th></tr><tr><td>a</td><td>b</td></tr></table><img src="https://tracker.example/p.gif" alt="pixel"/></body></html>"#;
        let src = MemorySource::new("guide.html", html.to_vec());
        let doc = EbookDocument::from_source(&src, None, &SecurityLimits::default()).expect("html");
        assert_eq!(doc.title, "Offline Guide");
        assert_eq!(doc.blocked_scripts, 1);
        assert_eq!(doc.blocked_remote_assets, 2);
        assert!(doc.outline.iter().any(|o| o.title == "Welcome"));
        assert_eq!(doc.search_entries("local").len(), 1);
    }
}
