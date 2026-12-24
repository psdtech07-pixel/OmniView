//! UI-independent PDF engine powered by late-bound PDFium (`pdfium-render`).
//!
//! PDFium is owned exclusively on a dedicated worker thread per [`PdfSession`],
//! rendering directly into BGRA pixel buffers (matching GPUI's `RenderImage`)
//! backed by a byte-bounded [`LruByteCache`]. Passwords are zeroized and never logged.

mod worker;

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use omniview_core::{AppError, ErrorCategory, Result};
use omniview_document_jobs::CancellationToken;
use omniview_document_model::{
    DocumentCapabilities, DocumentMetadata, FormatId, OpenedDocument, OutlineItem, SearchMatch,
};
use omniview_document_registry::FormatFactory;
use omniview_document_security::{
    SecurityLimits, check_document_size, validate_archive_entry_path,
};
use omniview_document_source::DocumentSource;
use zeroize::Zeroizing;

pub const PDF_MAGIC: &[u8] = b"%PDF-";
/// Default byte budget for cached rendered pages/thumbnails per open PDF (128 MiB).
pub const DEFAULT_RENDER_CACHE_BYTES: usize = 128 * 1024 * 1024;
/// Upper pixel-dimension clamp to guard against hostile giant-page allocations.
pub const MAX_RENDER_DIM_PX: u32 = 4096;

/// Typed errors emitted by the PDF engine.
#[derive(Debug, Clone, thiserror::Error)]
pub enum PdfError {
    #[error("PDFium native library (libpdfium) was not found")]
    LibraryNotFound,
    #[error("PDF document is encrypted and requires a password")]
    PasswordRequired,
    #[error("Incorrect password for encrypted PDF")]
    WrongPassword,
    #[error("Invalid or corrupted PDF document: {0}")]
    InvalidDocument(String),
    #[error("Page index {0} is out of range")]
    PageOutOfRange(usize),
    #[error("Failed to render PDF page: {0}")]
    RenderFailed(String),
    #[error("PDF security limit exceeded: {0}")]
    SecurityLimit(String),
    #[error("PDF worker thread stopped unexpectedly")]
    WorkerClosed,
}

impl PdfError {
    pub fn into_app_error(self, op: &'static str) -> AppError {
        let category = match self {
            Self::PasswordRequired => ErrorCategory::PasswordRequired,
            Self::WrongPassword => ErrorCategory::InvalidPassword,
            Self::SecurityLimit(_) => ErrorCategory::SecurityLimit,
            Self::LibraryNotFound => ErrorCategory::UnsupportedFormat,
            _ => ErrorCategory::MalformedDocument,
        };
        AppError::new(category, op, self.to_string())
    }
}

/// PDF rectangle in native PDF point coordinates (origin at bottom-left).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PdfRectPt {
    pub left: f32,
    pub bottom: f32,
    pub right: f32,
    pub top: f32,
}

/// Preset annotation colours shared across toolbar, note editor, and sidebar.
pub const ANNOTATION_COLOR_PRESETS: &[(&str, [u8; 4])] = &[
    ("Yellow", [0xFF, 0xE6, 0x6D, 0xFF]),
    ("Green", [0x8B, 0xE9, 0xA5, 0xFF]),
    ("Blue", [0x78, 0xBF, 0xFF, 0xFF]),
    ("Pink", [0xFF, 0x9B, 0xC2, 0xFF]),
    ("Orange", [0xFF, 0xB8, 0x6C, 0xFF]),
    ("Purple", [0xC6, 0xA0, 0xF6, 0xFF]),
    ("Red", [0xFF, 0x77, 0x77, 0xFF]),
];

impl PdfRectPt {
    /// Converts to normalized `[0.0, 1.0]` rectangle with top-left origin for `0°` pages.
    pub fn to_normalized_top_left(self, page_w_pt: f32, page_h_pt: f32) -> [f32; 4] {
        self.to_normalized_rotated(page_w_pt, page_h_pt, 0)
    }

    /// Converts a PDF-point rectangle (bottom-left origin) to normalized top-left screen
    /// coordinates `[x, y, w, h]` accounting for clockwise page rotation (`0/90/180/270`).
    pub fn to_normalized_rotated(
        self,
        page_w_pt: f32,
        page_h_pt: f32,
        rotation_deg: u16,
    ) -> [f32; 4] {
        let corners = [
            pdf_point_to_screen_norm(self.left, self.bottom, page_w_pt, page_h_pt, rotation_deg),
            pdf_point_to_screen_norm(self.right, self.bottom, page_w_pt, page_h_pt, rotation_deg),
            pdf_point_to_screen_norm(self.right, self.top, page_w_pt, page_h_pt, rotation_deg),
            pdf_point_to_screen_norm(self.left, self.top, page_w_pt, page_h_pt, rotation_deg),
        ];
        let min_x = corners.iter().map(|c| c[0]).fold(1.0_f32, f32::min);
        let max_x = corners.iter().map(|c| c[0]).fold(0.0_f32, f32::max);
        let min_y = corners.iter().map(|c| c[1]).fold(1.0_f32, f32::min);
        let max_y = corners.iter().map(|c| c[1]).fold(0.0_f32, f32::max);
        [
            min_x,
            min_y,
            (max_x - min_x).max(0.0),
            (max_y - min_y).max(0.0),
        ]
    }
}

/// Converts a PDF-point coordinate (bottom-left origin) into normalized `[0..1]` top-left
/// display coordinates for clockwise rotation (`0/90/180/270`).
pub fn pdf_point_to_screen_norm(
    x_pt: f32,
    y_pt: f32,
    page_w_pt: f32,
    page_h_pt: f32,
    rotation_deg: u16,
) -> [f32; 2] {
    let w = page_w_pt.max(1.0);
    let h = page_h_pt.max(1.0);
    let u = (x_pt / w).clamp(0.0, 1.0);
    let v = (y_pt / h).clamp(0.0, 1.0);
    match rotation_deg % 360 {
        90 => [v, u],
        180 => [1.0 - u, v],
        270 => [1.0 - v, 1.0 - u],
        _ => [u, 1.0 - v],
    }
}

/// Converts normalized `[0..1]` top-left display coordinates into PDF point coordinates
/// (bottom-left origin) for clockwise rotation (`0/90/180/270`).
pub fn screen_norm_to_pdf_point(
    nx: f32,
    ny: f32,
    page_w_pt: f32,
    page_h_pt: f32,
    rotation_deg: u16,
) -> (f32, f32) {
    let w = page_w_pt.max(1.0);
    let h = page_h_pt.max(1.0);
    let x = nx.clamp(0.0, 1.0);
    let y = ny.clamp(0.0, 1.0);
    match rotation_deg % 360 {
        90 => (y * w, x * h),
        180 => ((1.0 - x) * w, y * h),
        270 => ((1.0 - y) * w, (1.0 - x) * h),
        _ => (x * w, (1.0 - y) * h),
    }
}

/// Single character glyph box extracted from PDFium for browser-like text selection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PdfTextCharBox {
    pub ch: char,
    pub rect_pt: PdfRectPt,
}

/// Shared selection mode controlling how users capture PDF text targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SelectionMode {
    #[default]
    Text,
    Area,
}

/// Shared selection target passed from either Text or Area selection into markup tools.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfSelectionTarget {
    pub mode: SelectionMode,
    pub page_index: usize,
    pub text: String,
    pub line_rects_pt: Vec<PdfRectPt>,
    pub region_rect_pt: Option<PdfRectPt>,
}

/// Per-page reading-order glyph layout supporting drag, word, line, and area selection.
#[derive(Debug, Clone, Default)]
pub struct PdfPageTextLayout {
    pub chars: Vec<PdfTextCharBox>,
}

impl PdfPageTextLayout {
    /// Finds the character index closest to `(x_pt, y_pt)` inside a generous hit tolerance.
    pub fn nearest_char_index(&self, x_pt: f32, y_pt: f32, max_dist_pt: f32) -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        for (idx, c) in self.chars.iter().enumerate() {
            if c.ch == '\r' || c.ch == '\n' {
                continue;
            }
            let r = c.rect_pt;
            let cx = if x_pt < r.left {
                r.left - x_pt
            } else if x_pt > r.right {
                x_pt - r.right
            } else {
                0.0
            };
            let cy = if y_pt < r.bottom {
                r.bottom - y_pt
            } else if y_pt > r.top {
                y_pt - r.top
            } else {
                0.0
            };
            // Strongly prefer matching the same line vertically.
            let score = cx + cy * 3.0;
            if score <= max_dist_pt && best.is_none_or(|(_, b)| score < b) {
                best = Some((idx, score));
            }
        }
        best.map(|(i, _)| i)
    }

    /// Expands a character index to its enclosing word `(start, end_inclusive)`.
    pub fn word_range_at(&self, index: usize) -> Option<(usize, usize)> {
        let ch = self.chars.get(index)?.ch;
        let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '-' || c == '\'';
        if !is_word(ch) {
            return Some((index, index));
        }
        let mut start = index;
        while start > 0 && is_word(self.chars[start - 1].ch) {
            start -= 1;
        }
        let mut end = index;
        while end + 1 < self.chars.len() && is_word(self.chars[end + 1].ch) {
            end += 1;
        }
        Some((start, end))
    }

    /// Expands a character index to its enclosing visual line `(start, end_inclusive)`.
    pub fn line_range_at(&self, index: usize) -> Option<(usize, usize)> {
        let base = self.chars.get(index)?;
        let base_mid_y = (base.rect_pt.top + base.rect_pt.bottom) * 0.5;
        let base_h = (base.rect_pt.top - base.rect_pt.bottom).abs().max(6.0);
        let same_line = |c: &PdfTextCharBox| {
            if c.ch == '\n' || c.ch == '\r' {
                return false;
            }
            let mid = (c.rect_pt.top + c.rect_pt.bottom) * 0.5;
            (mid - base_mid_y).abs() <= base_h * 0.75
        };
        let mut start = index;
        while start > 0 && same_line(&self.chars[start - 1]) {
            start -= 1;
        }
        let mut end = index;
        while end + 1 < self.chars.len() && same_line(&self.chars[end + 1]) {
            end += 1;
        }
        Some((start, end))
    }

    /// Extracts reading-order text between inclusive character indices `a` and `b`.
    pub fn text_for_range(&self, a: usize, b: usize) -> String {
        if self.chars.is_empty() {
            return String::new();
        }
        let start = a.min(b).min(self.chars.len() - 1);
        let end = a.max(b).min(self.chars.len() - 1);
        let mut out = String::with_capacity(end - start + 1);
        for c in &self.chars[start..=end] {
            if c.ch != '\r' {
                out.push(c.ch);
            }
        }
        out
    }

    /// Merges selected character boxes into crisp per-line rectangles for rendering & PDF quads.
    pub fn line_rects_for_range(&self, a: usize, b: usize) -> Vec<PdfRectPt> {
        if self.chars.is_empty() {
            return Vec::new();
        }
        let start = a.min(b).min(self.chars.len() - 1);
        let end = a.max(b).min(self.chars.len() - 1);
        let mut rects: Vec<PdfRectPt> = Vec::new();
        for c in &self.chars[start..=end] {
            if c.ch == '\r' || c.ch == '\n' {
                continue;
            }
            let r = c.rect_pt;
            let w = (r.right - r.left).abs();
            let h = (r.top - r.bottom).abs();
            if w <= 0.01 && h <= 0.01 {
                continue;
            }
            let mid_y = (r.top + r.bottom) * 0.5;
            if let Some(last) = rects.last_mut() {
                let last_mid_y = (last.top + last.bottom) * 0.5;
                let last_h = (last.top - last.bottom).abs().max(h).max(6.0);
                // Merge into same line when vertically aligned and horizontally nearby.
                if (mid_y - last_mid_y).abs() <= last_h * 0.65
                    && r.left >= last.left - 4.0
                    && r.left <= last.right + last_h * 2.5
                {
                    last.left = last.left.min(r.left);
                    last.right = last.right.max(r.right);
                    last.bottom = last.bottom.min(r.bottom);
                    last.top = last.top.max(r.top);
                    continue;
                }
            }
            rects.push(r);
        }
        rects
    }

    /// Builds a shared [`PdfSelectionTarget`] from an inclusive reading-order char range.
    pub fn target_from_char_range(
        &self,
        page_index: usize,
        a: usize,
        b: usize,
    ) -> Option<PdfSelectionTarget> {
        let line_rects_pt = self.line_rects_for_range(a, b);
        if line_rects_pt.is_empty() {
            return None;
        }
        let text = self.text_for_range(a, b);
        Some(PdfSelectionTarget {
            mode: SelectionMode::Text,
            page_index,
            text,
            line_rects_pt,
            region_rect_pt: None,
        })
    }

    /// Builds a shared [`PdfSelectionTarget`] for all selectable glyphs intersecting `region`.
    ///
    /// Returns `None` when no selectable text falls inside the rectangle so markup tools never
    /// fall back to arbitrary generic rectangles.
    pub fn target_in_rect(
        &self,
        page_index: usize,
        region: PdfRectPt,
    ) -> Option<PdfSelectionTarget> {
        let rx0 = region.left.min(region.right);
        let rx1 = region.left.max(region.right);
        let ry0 = region.bottom.min(region.top);
        let ry1 = region.bottom.max(region.top);
        if (rx1 - rx0).abs() < 0.5 || (ry1 - ry0).abs() < 0.5 {
            return None;
        }

        let mut matched_chars: Vec<PdfTextCharBox> = Vec::new();
        for c in &self.chars {
            if c.ch == '\r' || c.ch == '\n' {
                continue;
            }
            let r = c.rect_pt;
            let w = (r.right - r.left).abs();
            let h = (r.top - r.bottom).abs();
            if w <= 0.01 && h <= 0.01 {
                continue;
            }
            // Match by glyph center inside region (feels natural when dragging across lines).
            let cx = (r.left + r.right) * 0.5;
            let cy = (r.bottom + r.top) * 0.5;
            if cx >= rx0 && cx <= rx1 && cy >= ry0 && cy <= ry1 {
                matched_chars.push(*c);
            }
        }
        if matched_chars.is_empty() {
            return None;
        }

        let text: String = matched_chars.iter().map(|c| c.ch).collect();
        let temp_layout = PdfPageTextLayout {
            chars: matched_chars,
        };
        let line_rects_pt = temp_layout.line_rects_for_range(0, temp_layout.chars.len() - 1);
        if line_rects_pt.is_empty() {
            return None;
        }

        Some(PdfSelectionTarget {
            mode: SelectionMode::Area,
            page_index,
            text,
            line_rects_pt,
            region_rect_pt: Some(PdfRectPt {
                left: rx0,
                bottom: ry0,
                right: rx1,
                top: ry1,
            }),
        })
    }
}

/// Dimensions and optional printed label for a single PDF page.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfPageInfo {
    pub index: usize,
    pub width_pt: f32,
    pub height_pt: f32,
    pub label: Option<String>,
}

/// Document permission flags reported by PDFium.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PdfPermissions {
    pub can_print: bool,
    pub can_copy: bool,
    pub can_modify: bool,
    pub can_annotate: bool,
}

/// Metadata for an embedded file attachment inside a PDF.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfAttachmentInfo {
    pub index: usize,
    pub name: String,
    pub byte_len: u64,
}

/// Supported annotation types created by OmniView's Phase D2/D3 review tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfAnnotationKind {
    Highlight,
    Underline,
    Strikeout,
    Squiggly,
    TextNote,
    FreeText,
    Square,
    Ink,
}

impl PdfAnnotationKind {
    /// Returns `true` for text-markup annotations that consume a [`PdfSelectionTarget`].
    pub const fn is_markup(self) -> bool {
        matches!(
            self,
            Self::Highlight | Self::Underline | Self::Strikeout | Self::Squiggly
        )
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Highlight => "Highlight",
            Self::Underline => "Underline",
            Self::Strikeout => "Strikeout",
            Self::Squiggly => "Squiggly",
            Self::TextNote => "Sticky Note",
            Self::FreeText => "Text",
            Self::Square => "Rectangle",
            Self::Ink => "Ink",
        }
    }
}

/// Parses a 1-based page range specification like `"1, 3-5, 2"` into 0-based page indices.
pub fn parse_page_spec(
    spec: &str,
    total_pages: usize,
) -> std::result::Result<Vec<usize>, PdfError> {
    if total_pages == 0 {
        return Err(PdfError::InvalidDocument("PDF has no pages".to_owned()));
    }
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(PdfError::InvalidDocument(
            "Enter at least one page number (e.g. 1-3, 5)".to_owned(),
        ));
    }
    let mut out = Vec::new();
    for part in trimmed.split(',') {
        let token = part.trim();
        if token.is_empty() {
            continue;
        }
        if let Some((a_s, b_s)) = token.split_once('-') {
            let a = a_s
                .trim()
                .parse::<usize>()
                .map_err(|_| PdfError::InvalidDocument(format!("Invalid page range: {token}")))?;
            let b = b_s
                .trim()
                .parse::<usize>()
                .map_err(|_| PdfError::InvalidDocument(format!("Invalid page range: {token}")))?;
            if a == 0 || b == 0 || a > total_pages || b > total_pages {
                return Err(PdfError::InvalidDocument(format!(
                    "Page range {token} is out of bounds (1..={total_pages})"
                )));
            }
            if a <= b {
                for p in a..=b {
                    out.push(p - 1);
                }
            } else {
                for p in (b..=a).rev() {
                    out.push(p - 1);
                }
            }
        } else {
            let p = token
                .parse::<usize>()
                .map_err(|_| PdfError::InvalidDocument(format!("Invalid page number: {token}")))?;
            if p == 0 || p > total_pages {
                return Err(PdfError::InvalidDocument(format!(
                    "Page {p} is out of bounds (1..={total_pages})"
                )));
            }
            out.push(p - 1);
        }
    }
    if out.is_empty() {
        return Err(PdfError::InvalidDocument(
            "Enter at least one valid page number".to_owned(),
        ));
    }
    Ok(out)
}

/// Summary of a PDF annotation (plus `annot_index` for edit/delete, persisted colour & font size).
#[derive(Debug, Clone, PartialEq)]
pub struct PdfAnnotationInfo {
    pub page_index: usize,
    pub annot_index: usize,
    pub kind: String,
    pub contents: String,
    pub color_rgba: Option<[u8; 4]>,
    pub font_size_pt: Option<f32>,
    pub rect_pt: PdfRectPt,
}

/// Classified destination for a PDF hyperlink.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfLinkTarget {
    InternalPage(usize),
    ExternalUrl(String),
    Blocked(String),
}

/// Hyperlink box on a PDF page.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfLinkInfo {
    pub rect_pt: PdfRectPt,
    pub target: PdfLinkTarget,
}

/// Search match containing page index, excerpt, and PDF-point highlight rectangles.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfSearchHit {
    pub page_index: usize,
    pub excerpt: String,
    pub rects_pt: Vec<PdfRectPt>,
}

/// Rendered page bitmap in straight BGRA byte order (matches GPUI `RenderImage`).
#[derive(Clone)]
pub struct PdfRenderedPage {
    pub page_index: usize,
    pub width: u32,
    pub height: u32,
    pub rotation_deg: u16,
    pub bgra: Vec<u8>,
}

impl std::fmt::Debug for PdfRenderedPage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PdfRenderedPage")
            .field("page_index", &self.page_index)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("rotation_deg", &self.rotation_deg)
            .field("bgra_bytes", &self.bgra.len())
            .finish()
    }
}

/// Immutable structural summary returned when a PDF finishes opening.
#[derive(Debug, Clone)]
pub struct PdfDocumentInfo {
    pub metadata: DocumentMetadata,
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub creator: Option<String>,
    pub page_count: usize,
    pub pages: Vec<PdfPageInfo>,
    pub permissions: PdfPermissions,
    pub outline: Vec<OutlineItem>,
    pub attachments: Vec<PdfAttachmentInfo>,
    pub annotations: Vec<PdfAnnotationInfo>,
}

/// Thread-safe handle to a live PDF document owned by the shared PDFium engine thread.
pub struct PdfSession {
    doc_id: u64,
    info: Arc<PdfDocumentInfo>,
    tx: &'static mpsc::Sender<worker::EngineCommand>,
}

impl std::fmt::Debug for PdfSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PdfSession")
            .field("doc_id", &self.doc_id)
            .field("page_count", &self.info.page_count)
            .finish()
    }
}

impl Drop for PdfSession {
    fn drop(&mut self) {
        let _ = self.tx.send(worker::EngineCommand::Close {
            doc_id: self.doc_id,
        });
    }
}

impl PdfSession {
    /// Opens a PDF from a local path (with optional zeroized password) on the shared engine thread.
    pub fn open_path(
        path: PathBuf,
        password: Option<Zeroizing<String>>,
        limits: SecurityLimits,
    ) -> std::result::Result<Self, PdfError> {
        let byte_len = std::fs::metadata(&path)
            .map_err(|e| PdfError::InvalidDocument(e.to_string()))?
            .len();
        check_document_size(&limits, byte_len)
            .map_err(|e| PdfError::SecurityLimit(e.to_string()))?;
        let display_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("document.pdf")
            .to_owned();
        Self::open_via_engine(
            worker::OpenInput::Path(path),
            display_name,
            byte_len,
            password,
        )
    }

    /// Opens a PDF from an in-memory byte buffer (ideal for tests and future Android SAF streams).
    pub fn open_bytes(
        bytes: Vec<u8>,
        display_name: String,
        password: Option<Zeroizing<String>>,
        limits: SecurityLimits,
    ) -> std::result::Result<Self, PdfError> {
        let byte_len = bytes.len() as u64;
        check_document_size(&limits, byte_len)
            .map_err(|e| PdfError::SecurityLimit(e.to_string()))?;
        Self::open_via_engine(
            worker::OpenInput::Bytes(bytes),
            display_name,
            byte_len,
            password,
        )
    }

    fn open_via_engine(
        input: worker::OpenInput,
        display_name: String,
        byte_len: u64,
        password: Option<Zeroizing<String>>,
    ) -> std::result::Result<Self, PdfError> {
        let tx = worker::engine_sender()?;
        let doc_id = worker::next_doc_id();
        let (reply, rx) = mpsc::channel();
        tx.send(worker::EngineCommand::Open {
            doc_id,
            input,
            display_name,
            byte_len,
            password,
            reply,
        })
        .map_err(|_| PdfError::WorkerClosed)?;

        let info = rx.recv().map_err(|_| PdfError::WorkerClosed)??;
        Ok(Self {
            doc_id,
            info: Arc::new(info),
            tx,
        })
    }

    pub fn info(&self) -> &PdfDocumentInfo {
        &self.info
    }

    pub fn info_arc(&self) -> Arc<PdfDocumentInfo> {
        Arc::clone(&self.info)
    }

    pub fn render_page(
        &self,
        page_index: usize,
        scale_percent: u16,
        rotation_deg: u16,
    ) -> std::result::Result<Arc<PdfRenderedPage>, PdfError> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(worker::EngineCommand::RenderPage {
                doc_id: self.doc_id,
                page_index,
                scale_percent: scale_percent.clamp(25, 400),
                rotation_deg: rotation_deg % 360,
                reply,
            })
            .map_err(|_| PdfError::WorkerClosed)?;
        rx.recv().map_err(|_| PdfError::WorkerClosed)?
    }

    pub fn render_thumbnail(
        &self,
        page_index: usize,
        max_dim_px: u32,
    ) -> std::result::Result<Arc<PdfRenderedPage>, PdfError> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(worker::EngineCommand::RenderThumbnail {
                doc_id: self.doc_id,
                page_index,
                max_dim_px: max_dim_px.clamp(32, 512),
                reply,
            })
            .map_err(|_| PdfError::WorkerClosed)?;
        rx.recv().map_err(|_| PdfError::WorkerClosed)?
    }

    pub fn extract_page_text(&self, page_index: usize) -> std::result::Result<String, PdfError> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(worker::EngineCommand::ExtractPageText {
                doc_id: self.doc_id,
                page_index,
                reply,
            })
            .map_err(|_| PdfError::WorkerClosed)?;
        rx.recv().map_err(|_| PdfError::WorkerClosed)?
    }

    /// Extracts text whose bounds fall inside `rect_pt` (PDF point coordinates).
    pub fn extract_text_in_rect(
        &self,
        page_index: usize,
        rect_pt: PdfRectPt,
    ) -> std::result::Result<String, PdfError> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(worker::EngineCommand::ExtractTextInRect {
                doc_id: self.doc_id,
                page_index,
                rect_pt,
                reply,
            })
            .map_err(|_| PdfError::WorkerClosed)?;
        rx.recv().map_err(|_| PdfError::WorkerClosed)?
    }

    /// Extracts reading-order character boxes for browser-like text selection.
    pub fn page_text_layout(
        &self,
        page_index: usize,
    ) -> std::result::Result<PdfPageTextLayout, PdfError> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(worker::EngineCommand::PageTextLayout {
                doc_id: self.doc_id,
                page_index,
                reply,
            })
            .map_err(|_| PdfError::WorkerClosed)?;
        rx.recv().map_err(|_| PdfError::WorkerClosed)?
    }

    /// Adds a markup, sticky-note, or FreeText annotation to `page_index`, invalidates cached
    /// bitmaps, and returns the refreshed document annotations list.
    pub fn add_annotation(
        &self,
        page_index: usize,
        kind: PdfAnnotationKind,
        rects_pt: Vec<PdfRectPt>,
        contents: String,
        color_rgba: [u8; 4],
    ) -> std::result::Result<Vec<PdfAnnotationInfo>, PdfError> {
        self.add_annotation_with_style(page_index, kind, rects_pt, contents, color_rgba, None)
    }

    /// Adds an annotation with optional font size (used for `FreeText` direct page text).
    pub fn add_annotation_with_style(
        &self,
        page_index: usize,
        kind: PdfAnnotationKind,
        rects_pt: Vec<PdfRectPt>,
        contents: String,
        color_rgba: [u8; 4],
        font_size_pt: Option<f32>,
    ) -> std::result::Result<Vec<PdfAnnotationInfo>, PdfError> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(worker::EngineCommand::AddAnnotation {
                doc_id: self.doc_id,
                page_index,
                kind,
                rects_pt,
                contents,
                color_rgba,
                font_size_pt,
                reply,
            })
            .map_err(|_| PdfError::WorkerClosed)?;
        rx.recv().map_err(|_| PdfError::WorkerClosed)?
    }

    /// Applies any text-markup annotation (`Highlight`, `Underline`, `Strikeout`, `Squiggly`)
    /// to a shared [`PdfSelectionTarget`] produced by either Text or Area selection.
    pub fn apply_markup(
        &self,
        target: &PdfSelectionTarget,
        kind: PdfAnnotationKind,
        color_rgba: [u8; 4],
    ) -> std::result::Result<Vec<PdfAnnotationInfo>, PdfError> {
        if !kind.is_markup() {
            return Err(PdfError::InvalidDocument(
                "apply_markup requires a text-markup annotation kind".to_owned(),
            ));
        }
        if target.line_rects_pt.is_empty() {
            return Err(PdfError::InvalidDocument(
                "No selectable text found for markup annotation".to_owned(),
            ));
        }
        self.add_annotation(
            target.page_index,
            kind,
            target.line_rects_pt.clone(),
            String::new(),
            color_rgba,
        )
    }

    /// Updates an existing annotation's text, colour, and/or font size directly inside PDFium.
    pub fn update_annotation(
        &self,
        page_index: usize,
        annot_index: usize,
        contents: Option<String>,
        color_rgba: Option<[u8; 4]>,
    ) -> std::result::Result<Vec<PdfAnnotationInfo>, PdfError> {
        self.update_annotation_with_style(page_index, annot_index, contents, color_rgba, None)
    }

    /// Updates an annotation's contents, colour, font size (`FreeText`), and/or bounding rect
    /// (for moving or resizing a `FreeText` box directly on the page).
    pub fn update_annotation_with_style(
        &self,
        page_index: usize,
        annot_index: usize,
        contents: Option<String>,
        color_rgba: Option<[u8; 4]>,
        font_size_pt: Option<f32>,
    ) -> std::result::Result<Vec<PdfAnnotationInfo>, PdfError> {
        self.update_annotation_full(
            page_index,
            annot_index,
            contents,
            color_rgba,
            font_size_pt,
            None,
        )
    }

    /// Updates an annotation's contents, colour, font size, and/or bounding rect (`FreeText`).
    pub fn update_annotation_full(
        &self,
        page_index: usize,
        annot_index: usize,
        contents: Option<String>,
        color_rgba: Option<[u8; 4]>,
        font_size_pt: Option<f32>,
        rect_pt: Option<PdfRectPt>,
    ) -> std::result::Result<Vec<PdfAnnotationInfo>, PdfError> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(worker::EngineCommand::UpdateAnnotation {
                doc_id: self.doc_id,
                page_index,
                annot_index,
                contents,
                color_rgba,
                font_size_pt,
                rect_pt,
                reply,
            })
            .map_err(|_| PdfError::WorkerClosed)?;
        rx.recv().map_err(|_| PdfError::WorkerClosed)?
    }

    /// Deletes annotation `annot_index` on `page_index`, invalidates cached bitmaps,
    /// and returns the refreshed document annotations list.
    pub fn delete_annotation(
        &self,
        page_index: usize,
        annot_index: usize,
    ) -> std::result::Result<Vec<PdfAnnotationInfo>, PdfError> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(worker::EngineCommand::DeleteAnnotation {
                doc_id: self.doc_id,
                page_index,
                annot_index,
                reply,
            })
            .map_err(|_| PdfError::WorkerClosed)?;
        rx.recv().map_err(|_| PdfError::WorkerClosed)?
    }

    /// Adds a freehand Ink drawing stroke annotation on `page_index` (points in PDF coordinates).
    pub fn add_ink_annotation(
        &self,
        page_index: usize,
        points_pt: Vec<(f32, f32)>,
        color_rgba: [u8; 4],
        stroke_width_pt: f32,
    ) -> std::result::Result<Vec<PdfAnnotationInfo>, PdfError> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(worker::EngineCommand::AddInkAnnotation {
                doc_id: self.doc_id,
                page_index,
                points_pt,
                color_rgba,
                stroke_width_pt: stroke_width_pt.clamp(1.0, 24.0),
                reply,
            })
            .map_err(|_| PdfError::WorkerClosed)?;
        rx.recv().map_err(|_| PdfError::WorkerClosed)?
    }

    /// Exports an extracted, reordered, subsetted, and/or permanently rotated copy of this PDF
    /// to `dest_path` atomically (never modifies the original open file).
    pub fn export_pages(
        &self,
        page_indices: Vec<usize>,
        extra_rotations_deg: Vec<u16>,
        dest_path: &Path,
    ) -> Result<()> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(worker::EngineCommand::ExportPages {
                doc_id: self.doc_id,
                page_indices,
                extra_rotations_deg,
                reply,
            })
            .map_err(|_| PdfError::WorkerClosed.into_app_error("export_pages"))?;
        let bytes = rx
            .recv()
            .map_err(|_| PdfError::WorkerClosed.into_app_error("export_pages"))?
            .map_err(|e| e.into_app_error("export_pages"))?;
        write_atomic_pdf(dest_path, &bytes, "export_pages")
    }

    /// Merges this PDF with one or more additional local PDF files into `dest_path` atomically.
    pub fn merge_with_paths(&self, other_paths: Vec<PathBuf>, dest_path: &Path) -> Result<()> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(worker::EngineCommand::MergeWithPaths {
                doc_id: self.doc_id,
                other_paths,
                reply,
            })
            .map_err(|_| PdfError::WorkerClosed.into_app_error("merge_pdfs"))?;
        let bytes = rx
            .recv()
            .map_err(|_| PdfError::WorkerClosed.into_app_error("merge_pdfs"))?
            .map_err(|e| e.into_app_error("merge_pdfs"))?;
        write_atomic_pdf(dest_path, &bytes, "merge_pdfs")
    }

    /// Serializes the current live PDF bytes in memory (used for annotation Undo/Redo snapshots).
    pub fn save_bytes(&self) -> std::result::Result<Vec<u8>, PdfError> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(worker::EngineCommand::SaveBytes {
                doc_id: self.doc_id,
                reply,
            })
            .map_err(|_| PdfError::WorkerClosed)?;
        rx.recv().map_err(|_| PdfError::WorkerClosed)?
    }

    /// Replaces the live PDF document bytes in place on the shared worker (for Undo/Redo),
    /// invalidating cached bitmaps and returning the refreshed annotation list.
    pub fn replace_bytes(
        &self,
        bytes: Vec<u8>,
    ) -> std::result::Result<Vec<PdfAnnotationInfo>, PdfError> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(worker::EngineCommand::ReplaceBytes {
                doc_id: self.doc_id,
                bytes,
                reply,
            })
            .map_err(|_| PdfError::WorkerClosed)?;
        rx.recv().map_err(|_| PdfError::WorkerClosed)?
    }

    /// Saves the current PDF (including annotations) atomically via a temporary file.
    pub fn save_as(&self, dest_path: &Path) -> Result<()> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(worker::EngineCommand::SaveBytes {
                doc_id: self.doc_id,
                reply,
            })
            .map_err(|_| PdfError::WorkerClosed.into_app_error("save_pdf"))?;
        let bytes = rx
            .recv()
            .map_err(|_| PdfError::WorkerClosed.into_app_error("save_pdf"))?
            .map_err(|e| e.into_app_error("save_pdf"))?;
        write_atomic_pdf(dest_path, &bytes, "save_pdf")
    }

    pub fn page_links(&self, page_index: usize) -> std::result::Result<Vec<PdfLinkInfo>, PdfError> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(worker::EngineCommand::PageLinks {
                doc_id: self.doc_id,
                page_index,
                reply,
            })
            .map_err(|_| PdfError::WorkerClosed)?;
        rx.recv().map_err(|_| PdfError::WorkerClosed)?
    }

    pub fn search(&self, query: &str) -> std::result::Result<Vec<PdfSearchHit>, PdfError> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(worker::EngineCommand::Search {
                doc_id: self.doc_id,
                query: query.to_owned(),
                reply,
            })
            .map_err(|_| PdfError::WorkerClosed)?;
        rx.recv().map_err(|_| PdfError::WorkerClosed)?
    }

    /// Safely extracts an embedded attachment into `dest_dir` with path traversal protection.
    pub fn extract_attachment(&self, index: usize, dest_dir: &Path) -> Result<PathBuf> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(worker::EngineCommand::ExtractAttachment {
                doc_id: self.doc_id,
                index,
                reply,
            })
            .map_err(|_| PdfError::WorkerClosed.into_app_error("extract_attachment"))?;
        let (raw_name, bytes) = rx
            .recv()
            .map_err(|_| PdfError::WorkerClosed.into_app_error("extract_attachment"))?
            .map_err(|e| e.into_app_error("extract_attachment"))?;

        validate_archive_entry_path(&raw_name)?;
        let file_name = Path::new(&raw_name).file_name().ok_or_else(|| {
            AppError::new(
                ErrorCategory::SecurityLimit,
                "extract_attachment",
                "attachment filename is invalid",
            )
        })?;
        std::fs::create_dir_all(dest_dir).map_err(|e| {
            AppError::new(
                ErrorCategory::Io,
                "extract_attachment",
                format!("failed to create destination folder: {e}"),
            )
        })?;
        let target = dest_dir.join(file_name);
        std::fs::write(&target, bytes).map_err(|e| {
            AppError::new(
                ErrorCategory::Io,
                "extract_attachment",
                format!("failed to write attachment: {e}"),
            )
        })?;
        Ok(target)
    }
}

/// Atomically writes PDF bytes to `dest_path` using a sibling temporary file + sync + rename.
fn write_atomic_pdf(dest_path: &Path, bytes: &[u8], op: &'static str) -> Result<()> {
    let parent = dest_path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| {
        AppError::new(
            ErrorCategory::Io,
            op,
            format!("failed to prepare output folder: {e}"),
        )
    })?;
    let tmp_name = format!(
        ".{}.omniview-{}.tmp",
        dest_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("output.pdf"),
        std::process::id()
    );
    let tmp_path = parent.join(tmp_name);
    let write_res = (|| -> std::io::Result<()> {
        use std::io::Write;
        let mut file = std::fs::File::create(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp_path, dest_path)?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(AppError::new(
            ErrorCategory::Io,
            op,
            format!("failed to write PDF atomically: {e}"),
        ));
    }
    Ok(())
}

/// Checks if a byte slice starts with the standard `%PDF-` header.
pub fn is_pdf_magic(header: &[u8]) -> bool {
    header.starts_with(PDF_MAGIC)
}

/// Discovers a local `libpdfium` shared library without mutating system paths.
pub fn locate_pdfium_library() -> Option<PathBuf> {
    if let Some(env_path) = std::env::var_os("OMNIVIEW_PDFIUM_PATH") {
        let p = PathBuf::from(env_path);
        if p.is_file() {
            return Some(p);
        }
    }

    let lib_name = if cfg!(target_os = "windows") {
        "pdfium.dll"
    } else if cfg!(target_os = "macos") {
        "libpdfium.dylib"
    } else {
        "libpdfium.so"
    };

    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for candidate in [
            dir.join(lib_name),
            dir.join("bin").join(lib_name),
            dir.join("lib").join(lib_name),
            dir.join("vendor").join("pdfium").join("bin").join(lib_name),
            dir.join("vendor").join("pdfium").join("lib").join(lib_name),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    for rel in ["vendor/pdfium/bin", "vendor/pdfium/lib"] {
        let cwd_candidate = PathBuf::from(rel).join(lib_name);
        if cwd_candidate.is_file() {
            return Some(cwd_candidate);
        }
    }

    for rel in ["../../../vendor/pdfium/bin", "../../../vendor/pdfium/lib"] {
        let manifest_candidate = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(rel)
            .join(lib_name);
        if manifest_candidate.is_file() {
            return Some(manifest_candidate);
        }
    }

    None
}

/// Thin [`OpenedDocument`] adapter for registry integration.
pub struct PdfOpenedDocument {
    session: PdfSession,
}

impl std::fmt::Debug for PdfOpenedDocument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PdfOpenedDocument")
            .field("page_count", &self.session.info().page_count)
            .finish()
    }
}

impl OpenedDocument for PdfOpenedDocument {
    fn format_id(&self) -> FormatId {
        "pdf"
    }

    fn metadata(&self) -> &DocumentMetadata {
        &self.session.info().metadata
    }

    fn capabilities(&self) -> DocumentCapabilities {
        DocumentCapabilities {
            paginated: true,
            reflowable: false,
            tabular: false,
            searchable: true,
            selectable_text: self.session.info().permissions.can_copy,
            has_outline: !self.session.info().outline.is_empty(),
            supports_password: true,
        }
    }

    fn outline(&self) -> Vec<OutlineItem> {
        self.session.info().outline.clone()
    }

    fn search(&self, query: &str) -> Result<Vec<SearchMatch>> {
        let hits = self
            .session
            .search(query)
            .map_err(|e| e.into_app_error("pdf_search"))?;
        Ok(hits
            .into_iter()
            .map(|h| SearchMatch {
                page_index: Some(h.page_index),
                excerpt: h.excerpt,
                byte_offset: None,
            })
            .collect())
    }
}

/// Registry factory matching PDF files by `%PDF-` magic header or `.pdf` extension.
#[derive(Debug, Default)]
pub struct PdfFormatFactory;

impl FormatFactory for PdfFormatFactory {
    fn id(&self) -> FormatId {
        "pdf"
    }

    fn display_name(&self) -> &'static str {
        "PDF Document"
    }

    fn priority(&self) -> i32 {
        120
    }

    fn matches_magic(&self, header: &[u8]) -> bool {
        is_pdf_magic(header)
    }

    fn matches(&self, header: &[u8], extension_hint: Option<&str>) -> bool {
        is_pdf_magic(header) || extension_hint.is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
    }

    fn open(
        &self,
        source: Arc<dyn DocumentSource>,
        password: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Box<dyn OpenedDocument>> {
        if cancel.is_cancelled() {
            return Err(AppError::new(
                ErrorCategory::Cancelled,
                "open_pdf",
                "PDF open cancelled",
            ));
        }
        let mut reader = source.open_read()?;
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut reader, &mut bytes).map_err(|e| {
            AppError::new(
                ErrorCategory::Io,
                "open_pdf",
                format!("failed to read PDF source: {e}"),
            )
        })?;
        let pw = password.map(|s| Zeroizing::new(s.to_owned()));
        let session = PdfSession::open_bytes(
            bytes,
            source.display_name().to_owned(),
            pw,
            SecurityLimits::default(),
        )
        .map_err(|e| e.into_app_error("open_pdf"))?;
        Ok(Box::new(PdfOpenedDocument { session }))
    }
}
