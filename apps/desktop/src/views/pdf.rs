//! Okular-inspired PDF reader view built on GPUI with Papers-clean paper sheets.
//!
//! Default interaction:
//! - Browser-like character-level text selection (drag across lines, double-click word,
//!   triple-click line, Ctrl+C copy, click to clear, clickable internal/external links).
//! - Area/region selection remains available via the `Area` tool.
//! - Real PDFium markup annotations (`Highlight`, `Underline`, `Strikeout`, `Squiggly`, `Note`)
//!   using exact per-line glyph quads, persisted stroke colours, and interactive Note editor.
//! - Rotation-exact coordinate transforms (`0° / 90° / 180° / 270°`) and window-wide drag capture.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    Bounds, Context, CursorStyle, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, RenderImage, ScrollDelta, ScrollEvent, ScrollHandle, canvas, div, img, prelude::*, px,
    rgb, rgba,
};
use image::{Frame, RgbaImage};
use omniview_core::TabId;
use omniview_format_pdf::{
    ANNOTATION_COLOR_PRESETS, PdfAnnotationInfo, PdfAnnotationKind, PdfDocumentInfo, PdfLinkInfo,
    PdfLinkTarget, PdfPageTextLayout, PdfRectPt, PdfRenderedPage, PdfSearchHit, PdfSelectionTarget,
    PdfSession, SelectionMode, pdf_point_to_screen_norm, screen_norm_to_pdf_point,
};

use crate::components::{badge, page_shadow};
use crate::shell::OmniViewShell;
use crate::themes::ThemeTokens;

pub const PDF_MIN_ZOOM: u16 = 25;
pub const PDF_MAX_ZOOM: u16 = 400;
pub const PDF_ZOOM_STEP: u16 = 15;
const PDF_PAGE_GAP_PX: f32 = 32.0;
const PDF_CANVAS_PAD_Y_PX: f32 = 32.0;
const PDF_THUMB_MAX_DIM_PX: u32 = 320;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PdfLayoutMode {
    #[default]
    Continuous,
    Single,
    Facing,
    Book,
}

impl PdfLayoutMode {
    pub const fn to_u8(self) -> u8 {
        match self {
            Self::Continuous => 0,
            Self::Single => 1,
            Self::Facing => 2,
            Self::Book => 3,
        }
    }

    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Single,
            2 => Self::Facing,
            3 => Self::Book,
            _ => Self::Continuous,
        }
    }
}

/// Active annotation operation (independent of [`SelectionMode`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PdfAnnotationTool {
    #[default]
    None,
    Highlight,
    Underline,
    Strikeout,
    Squiggly,
    AddText,
    StickyNote,
    Draw,
    Rect,
}

impl PdfAnnotationTool {
    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "Select",
            Self::Highlight => "Highlight",
            Self::Underline => "Underline",
            Self::Strikeout => "Strike",
            Self::Squiggly => "Squiggly",
            Self::AddText => "Add Text",
            Self::StickyNote => "Note",
            Self::Draw => "Draw",
            Self::Rect => "Rect",
        }
    }

    pub const fn tooltip(self) -> &'static str {
        match self {
            Self::None => "Selection only (no annotation created)",
            Self::Highlight => "Highlight selected text (uses Text or Area mode)",
            Self::Underline => "Underline selected text (uses Text or Area mode)",
            Self::Strikeout => "Strikethrough selected text (uses Text or Area mode)",
            Self::Squiggly => "Squiggly underline selected text (uses Text or Area mode)",
            Self::AddText => "Add Text directly onto the PDF page (click page)",
            Self::StickyNote => "Add Sticky Note popup marker (click page)",
            Self::Draw => "Freehand Ink drawing stroke (drag on page)",
            Self::Rect => "Draw Rectangle shape annotation (drag on page)",
        }
    }

    pub const fn is_markup(self) -> bool {
        matches!(
            self,
            Self::Highlight | Self::Underline | Self::Strikeout | Self::Squiggly
        )
    }

    pub const fn is_insert(self) -> bool {
        matches!(
            self,
            Self::AddText | Self::StickyNote | Self::Draw | Self::Rect
        )
    }

    pub const fn annotation_kind(self) -> Option<PdfAnnotationKind> {
        match self {
            Self::Highlight => Some(PdfAnnotationKind::Highlight),
            Self::Underline => Some(PdfAnnotationKind::Underline),
            Self::Strikeout => Some(PdfAnnotationKind::Strikeout),
            Self::Squiggly => Some(PdfAnnotationKind::Squiggly),
            Self::AddText => Some(PdfAnnotationKind::FreeText),
            Self::StickyNote => Some(PdfAnnotationKind::TextNote),
            Self::Draw => Some(PdfAnnotationKind::Ink),
            Self::Rect => Some(PdfAnnotationKind::Square),
            Self::None => None,
        }
    }

    /// Sensible default preset colour for each annotation tool.
    pub const fn default_color(self) -> [u8; 4] {
        match self {
            Self::Highlight => ANNOTATION_COLOR_PRESETS[0].1, // Yellow
            Self::Underline => ANNOTATION_COLOR_PRESETS[2].1, // Blue
            Self::Strikeout => ANNOTATION_COLOR_PRESETS[6].1, // Red
            Self::Squiggly => ANNOTATION_COLOR_PRESETS[4].1,  // Orange
            Self::AddText => [0x1E, 0x29, 0x3B, 0xFF],        // Crisp ink slate (readable on white)
            Self::StickyNote => ANNOTATION_COLOR_PRESETS[0].1, // Yellow
            Self::Draw => ANNOTATION_COLOR_PRESETS[6].1,      // Red
            Self::Rect => ANNOTATION_COLOR_PRESETS[2].1,      // Blue
            Self::None => ANNOTATION_COLOR_PRESETS[2].1,
        }
    }
}

/// State for the non-destructive **Organize Pages…** modal (extract, reorder, rotate, merge).
#[derive(Debug, Clone)]
pub struct OrganizePagesState {
    /// Ordered list of `(source_page_index, extra_rotation_deg)`.
    pub pages: Vec<(usize, u16)>,
    pub range_input: String,
    pub error: Option<String>,
}

impl OrganizePagesState {
    pub fn from_page_count(count: usize) -> Self {
        Self {
            pages: (0..count).map(|i| (i, 0)).collect(),
            range_input: if count > 0 {
                format!("1-{count}")
            } else {
                String::new()
            },
            error: None,
        }
    }
}

/// Active sticky-note / markup-comment editor dialog state.
#[derive(Debug, Clone)]
pub struct NoteEditorState {
    pub page_index: usize,
    pub annot_index: Option<usize>,
    pub kind: PdfAnnotationKind,
    pub rect_pt: PdfRectPt,
    pub text: String,
    pub color_rgba: [u8; 4],
    pub font_size_pt: f32,
}

/// Active MS-Word-style inline draggable & resizable text box for `Add Text` (`FreeText`).
#[derive(Debug, Clone)]
pub struct InlineTextBoxState {
    pub page_index: usize,
    pub annot_index: Option<usize>,
    pub rect_pt: PdfRectPt,
    pub text: String,
    pub color_rgba: [u8; 4],
    pub font_size_pt: f32,
}

/// Tracks whether an active window-root drag is selecting text/area or moving/resizing a text box.
#[derive(Debug, Clone, Copy, Default)]
pub enum PdfDragOp {
    #[default]
    Select,
    MoveTextBox {
        start_rect: PdfRectPt,
        start_pdf_pt: (f32, f32),
    },
    ResizeTextBox {
        start_rect: PdfRectPt,
        start_pdf_pt: (f32, f32),
    },
}

/// Crisp dark ink option alongside the 7 pastel presets for direct `FreeText` page text.
pub const FREETEXT_INK_SLATE: [u8; 4] = [0x1E, 0x29, 0x3B, 0xFF];

/// Interactive runtime state for an open PDF document.
pub struct LoadedPdf {
    pub session: Arc<PdfSession>,
    pub info: Arc<PdfDocumentInfo>,
    /// Last opened or successfully saved baseline path used for genuine `Discard Changes`.
    pub baseline_path: PathBuf,
    pub annotations: Vec<PdfAnnotationInfo>,
    pub dirty: bool,
    /// Bounded annotation Undo/Redo snapshot stacks (raw PDF bytes, max 16 / 64 MiB).
    pub undo_stack: Vec<Vec<u8>>,
    pub redo_stack: Vec<Vec<u8>>,
    /// Relative edit distance from baseline so Undo back to baseline clears `dirty`.
    pub dirty_depth: isize,
    /// Independent selection method (`Text` glyph selection vs `Area` rectangle selection).
    pub selection_mode: SelectionMode,
    /// Independent annotation action (`None`, markup tool, or insert tool).
    pub annot_tool: PdfAnnotationTool,
    pub active_color: [u8; 4],
    pub color_picker_open: bool,
    pub annotate_bar_open: bool,
    pub note_editor: Option<NoteEditorState>,
    pub inline_text_box: Option<InlineTextBoxState>,
    pub organize_pages: Option<OrganizePagesState>,
    pub discard_confirm_open: bool,
    pub default_text_size_pt: f32,
    pub ink_stroke_pts: Vec<(f32, f32)>,
    // Browser-like character text selection.
    pub text_sel_page: Option<usize>,
    pub text_sel_anchor: Option<usize>,
    pub text_sel_end: Option<usize>,
    // Rectangular area selection.
    pub area_sel: Option<(usize, PdfRectPt)>,
    pub selected_text_cache: Option<String>,
    // Active drag tracking (captured at window root so drags never drop).
    pub drag_op: PdfDragOp,
    pub drag_tab_id: Option<TabId>,
    pub drag_page: Option<usize>,
    pub drag_start_norm: Option<[f32; 2]>,
    pub drag_curr_norm: Option<[f32; 2]>,
    pub drag_moved: bool,
    pub page_bounds: Rc<RefCell<HashMap<usize, Bounds<Pixels>>>>,
    // Navigation & view state.
    pub current_page: usize,
    pub layout: PdfLayoutMode,
    pub rtl: bool,
    pub zoom_percent: u16,
    pub rotation_deg: u16,
    pub bookmarks: Vec<usize>,
    pub history_back: Vec<usize>,
    pub history_forward: Vec<usize>,
    // Lazy caches.
    pub rendered: HashMap<(usize, u16, u16), Arc<RenderImage>>,
    pub pending_pages: HashSet<(usize, u16, u16)>,
    pub thumbnails: HashMap<usize, Arc<RenderImage>>,
    pub pending_thumbs: HashSet<usize>,
    pub links: HashMap<usize, Vec<PdfLinkInfo>>,
    pub pending_links: HashSet<usize>,
    pub text_layouts: HashMap<usize, Arc<PdfPageTextLayout>>,
    pub pending_layouts: HashSet<usize>,
    // Search.
    pub search_query: String,
    pub search_hits: Vec<PdfSearchHit>,
    pub active_hit: usize,
    pub scroll: ScrollHandle,
}

impl LoadedPdf {
    pub fn new(session: Arc<PdfSession>, baseline_path: PathBuf) -> Self {
        let info = session.info_arc();
        let annotations = info.annotations.clone();
        Self {
            session,
            info,
            baseline_path,
            annotations,
            dirty: false,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            dirty_depth: 0,
            selection_mode: SelectionMode::Text,
            annot_tool: PdfAnnotationTool::None,
            active_color: PdfAnnotationTool::Highlight.default_color(),
            color_picker_open: false,
            annotate_bar_open: false,
            note_editor: None,
            inline_text_box: None,
            organize_pages: None,
            discard_confirm_open: false,
            default_text_size_pt: 14.0,
            ink_stroke_pts: Vec::new(),
            text_sel_page: None,
            text_sel_anchor: None,
            text_sel_end: None,
            area_sel: None,
            selected_text_cache: None,
            drag_op: PdfDragOp::Select,
            drag_tab_id: None,
            drag_page: None,
            drag_start_norm: None,
            drag_curr_norm: None,
            drag_moved: false,
            page_bounds: Rc::new(RefCell::new(HashMap::new())),
            current_page: 0,
            layout: PdfLayoutMode::Continuous,
            rtl: false,
            zoom_percent: 100,
            rotation_deg: 0,
            bookmarks: Vec::new(),
            history_back: Vec::new(),
            history_forward: Vec::new(),
            rendered: HashMap::new(),
            pending_pages: HashSet::new(),
            thumbnails: HashMap::new(),
            pending_thumbs: HashSet::new(),
            links: HashMap::new(),
            pending_links: HashSet::new(),
            text_layouts: HashMap::new(),
            pending_layouts: HashSet::new(),
            search_query: String::new(),
            search_hits: Vec::new(),
            active_hit: 0,
            scroll: ScrollHandle::new(),
        }
    }

    /// Returns the effective selection mode (always `Text` when annotation mode is closed).
    pub fn effective_selection_mode(&self) -> SelectionMode {
        if self.annotate_bar_open {
            self.selection_mode
        } else {
            SelectionMode::Text
        }
    }

    /// Returns the effective annotation tool (`None` when annotation mode is closed).
    pub fn effective_annot_tool(&self) -> PdfAnnotationTool {
        if self.annotate_bar_open {
            self.annot_tool
        } else {
            PdfAnnotationTool::None
        }
    }

    pub fn set_selection_mode(&mut self, mode: SelectionMode) {
        self.selection_mode = mode;
        self.color_picker_open = false;
    }

    pub fn set_annot_tool(&mut self, tool: PdfAnnotationTool) {
        if self.annot_tool == tool && tool != PdfAnnotationTool::None {
            self.annot_tool = PdfAnnotationTool::None;
        } else {
            self.annot_tool = tool;
            if tool.annotation_kind().is_some() {
                self.active_color = tool.default_color();
            }
        }
        self.color_picker_open = false;
    }

    /// Finds an existing `FreeText` annotation under `(px_pt, py_pt)` on `page_index`.
    pub fn freetext_at(
        &self,
        page_index: usize,
        px_pt: f32,
        py_pt: f32,
    ) -> Option<PdfAnnotationInfo> {
        self.annotations
            .iter()
            .rev()
            .find(|a| {
                a.page_index == page_index
                    && a.kind == "FreeText"
                    && px_pt >= a.rect_pt.left - 4.0
                    && px_pt <= a.rect_pt.right + 4.0
                    && py_pt >= a.rect_pt.bottom - 4.0
                    && py_pt <= a.rect_pt.top + 4.0
            })
            .cloned()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Captures a bounded PDF snapshot before an annotation mutation so Undo/Redo truly restores PDFium.
    pub fn push_undo_snapshot(&mut self) {
        const MAX_UNDO_STEPS: usize = 16;
        const MAX_UNDO_BYTES: usize = 64 * 1024 * 1024;
        let Ok(bytes) = self.session.save_bytes() else {
            return;
        };
        if bytes.len() > MAX_UNDO_BYTES / 2 {
            return;
        }
        self.redo_stack.clear();
        self.undo_stack.push(bytes);
        while self.undo_stack.len() > MAX_UNDO_STEPS
            || self.undo_stack.iter().map(Vec::len).sum::<usize>() > MAX_UNDO_BYTES
        {
            self.undo_stack.remove(0);
        }
    }

    /// Marks that an annotation mutation just succeeded.
    pub fn record_mutation_done(&mut self) {
        self.dirty_depth += 1;
        self.dirty = self.dirty_depth != 0;
    }

    /// Restores the previous PDF annotation state from `undo_stack`.
    pub fn undo_annotation(&mut self) -> Result<&'static str, String> {
        let Some(prev) = self.undo_stack.pop() else {
            return Err("Nothing to undo".to_owned());
        };
        let current = self.session.save_bytes().map_err(|e| e.to_string())?;
        let annots = self
            .session
            .replace_bytes(prev)
            .map_err(|e| e.to_string())?;
        self.redo_stack.push(current);
        self.annotations = annots;
        self.dirty_depth -= 1;
        self.dirty = self.dirty_depth != 0;
        self.rendered.clear();
        self.pending_pages.clear();
        self.thumbnails.clear();
        self.pending_thumbs.clear();
        Ok("Undid annotation change")
    }

    /// Re-applies the next PDF annotation state from `redo_stack`.
    pub fn redo_annotation(&mut self) -> Result<&'static str, String> {
        let Some(next) = self.redo_stack.pop() else {
            return Err("Nothing to redo".to_owned());
        };
        let current = self.session.save_bytes().map_err(|e| e.to_string())?;
        let annots = self
            .session
            .replace_bytes(next)
            .map_err(|e| e.to_string())?;
        self.undo_stack.push(current);
        self.annotations = annots;
        self.dirty_depth += 1;
        self.dirty = self.dirty_depth != 0;
        self.rendered.clear();
        self.pending_pages.clear();
        self.thumbnails.clear();
        self.pending_thumbs.clear();
        Ok("Redid annotation change")
    }

    /// Commits the active inline `FreeText` box directly to the PDF session.
    pub fn commit_inline_text_box(&mut self) -> Result<Option<&'static str>, String> {
        let Some(tb) = self.inline_text_box.take() else {
            return Ok(None);
        };
        let trimmed = tb.text.trim();
        if trimmed.is_empty() {
            return Ok(Some("Text box cancelled (empty)"));
        }
        self.default_text_size_pt = tb.font_size_pt.clamp(8.0, 72.0);
        self.push_undo_snapshot();
        let res = match tb.annot_index {
            Some(idx) => self.session.update_annotation_full(
                tb.page_index,
                idx,
                Some(tb.text),
                Some(tb.color_rgba),
                Some(tb.font_size_pt),
                Some(tb.rect_pt),
            ),
            None => self.session.add_annotation_with_style(
                tb.page_index,
                PdfAnnotationKind::FreeText,
                vec![tb.rect_pt],
                tb.text,
                tb.color_rgba,
                Some(tb.font_size_pt),
            ),
        };
        match res {
            Ok(updated) => {
                self.annotations = updated;
                self.record_mutation_done();
                self.invalidate_page_images(tb.page_index);
                Ok(Some(if tb.annot_index.is_some() {
                    "Updated text box (unsaved)"
                } else {
                    "Added text on page (unsaved)"
                }))
            }
            Err(err) => {
                self.undo_stack.pop();
                Err(err.to_string())
            }
        }
    }

    /// Builds a clean default bounding box for placing a new inline `FreeText` box.
    pub fn default_inline_box_rect(
        &self,
        page_index: usize,
        anchor_x: f32,
        anchor_y: f32,
    ) -> PdfRectPt {
        let (pw, ph) = self.page_dims_pt(page_index);
        let w = 210.0_f32.min((pw - 16.0).max(80.0));
        let h = 64.0_f32.min((ph - 16.0).max(36.0));
        let left = anchor_x.clamp(8.0, (pw - w - 8.0).max(8.0));
        let top = anchor_y.clamp(h + 8.0, (ph - 8.0).max(h + 8.0));
        PdfRectPt {
            left,
            bottom: (top - h).max(8.0),
            right: (left + w).min(pw - 8.0),
            top,
        }
    }

    pub fn clear_selection(&mut self) {
        self.text_sel_page = None;
        self.text_sel_anchor = None;
        self.text_sel_end = None;
        self.area_sel = None;
        self.selected_text_cache = None;
    }

    pub fn invalidate_page_images(&mut self, page_index: usize) {
        self.rendered.retain(|(idx, _, _), _| *idx != page_index);
        self.pending_pages.retain(|(idx, _, _)| *idx != page_index);
        self.thumbnails.remove(&page_index);
        self.pending_thumbs.remove(&page_index);
    }

    /// Replaces the live PDF session with a freshly opened baseline session (Discard Changes).
    pub fn restore_from_session(&mut self, session: Arc<PdfSession>) {
        self.info = session.info_arc();
        self.annotations = self.info.annotations.clone();
        self.session = session;
        self.dirty = false;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.dirty_depth = 0;
        self.note_editor = None;
        self.inline_text_box = None;
        self.organize_pages = None;
        self.discard_confirm_open = false;
        self.drag_op = PdfDragOp::Select;
        self.ink_stroke_pts.clear();
        self.clear_selection();
        self.rendered.clear();
        self.pending_pages.clear();
        self.thumbnails.clear();
        self.pending_thumbs.clear();
        self.links.clear();
        self.pending_links.clear();
        self.text_layouts.clear();
        self.pending_layouts.clear();
        let max = self.page_count().saturating_sub(1);
        self.current_page = self.current_page.min(max);
    }

    pub fn copy_text(&self) -> (String, &'static str) {
        if let Some(ref sel) = self.selected_text_cache
            && !sel.trim().is_empty()
        {
            return (sel.clone(), "Copied selection");
        }
        let text = self
            .session
            .extract_page_text(self.current_page)
            .unwrap_or_default();
        (text, "Copied page text")
    }

    pub fn page_count(&self) -> usize {
        self.info.page_count
    }

    pub fn page_label(&self, index: usize) -> String {
        self.info
            .pages
            .get(index)
            .and_then(|p| p.label.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("{}", index + 1))
    }

    pub fn go_to_page(&mut self, page_index: usize, record_history: bool) {
        let max = self.page_count().saturating_sub(1);
        let target = page_index.min(max);
        if target != self.current_page {
            if record_history {
                self.history_back.push(self.current_page);
                if self.history_back.len() > 50 {
                    self.history_back.remove(0);
                }
                self.history_forward.clear();
            }
            self.current_page = target;
        }
        self.scroll_to_page(target);
    }

    pub fn go_back(&mut self) {
        if let Some(prev) = self.history_back.pop() {
            self.history_forward.push(self.current_page);
            self.current_page = prev;
            self.scroll_to_page(prev);
        }
    }

    pub fn go_forward(&mut self) {
        if let Some(next) = self.history_forward.pop() {
            self.history_back.push(self.current_page);
            self.current_page = next;
            self.scroll_to_page(next);
        }
    }

    pub fn scroll_to_page(&self, page_index: usize) {
        if self.layout == PdfLayoutMode::Single {
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
            return;
        }
        let scale = (f32::from(self.zoom_percent) / 100.0) * (96.0 / 72.0);
        let mut y = PDF_CANVAS_PAD_Y_PX;
        for row in self.visible_rows() {
            if row.contains(&page_index) {
                let target_y = (y - 20.0).max(0.0);
                self.scroll.set_offset(gpui::point(px(0.), px(-target_y)));
                return;
            }
            let row_h = row
                .iter()
                .map(|&idx| {
                    let (w, h) = self
                        .info
                        .pages
                        .get(idx)
                        .map(|p| (p.width_pt, p.height_pt))
                        .unwrap_or((612.0, 792.0));
                    let (_, rh) = rotated_dims(w, h, self.rotation_deg);
                    (rh * scale).max(60.0) + 2.0
                })
                .fold(0.0_f32, f32::max);
            y += row_h + PDF_PAGE_GAP_PX;
        }
    }

    pub fn toggle_bookmark(&mut self, page_index: usize) -> bool {
        if let Some(pos) = self.bookmarks.iter().position(|&p| p == page_index) {
            self.bookmarks.remove(pos);
            false
        } else {
            self.bookmarks.push(page_index);
            self.bookmarks.sort_unstable();
            true
        }
    }

    pub fn zoom_in(&mut self) {
        self.zoom_percent = (self.zoom_percent + PDF_ZOOM_STEP).min(PDF_MAX_ZOOM);
    }

    pub fn zoom_out(&mut self) {
        self.zoom_percent = self
            .zoom_percent
            .saturating_sub(PDF_ZOOM_STEP)
            .max(PDF_MIN_ZOOM);
    }

    pub fn reset_zoom(&mut self) {
        self.zoom_percent = 100;
    }

    pub fn fit_width(&mut self, viewport_w_px: f32) {
        let Some(p) = self.info.pages.get(self.current_page) else {
            return;
        };
        let (pw, _) = rotated_dims(p.width_pt, p.height_pt, self.rotation_deg);
        let available = (viewport_w_px - 80.0).max(200.0);
        let pct = ((available / (pw * (96.0 / 72.0))) * 100.0).round() as u16;
        self.zoom_percent = pct.clamp(PDF_MIN_ZOOM, PDF_MAX_ZOOM);
    }

    pub fn fit_page(&mut self, viewport_w_px: f32, viewport_h_px: f32) {
        let Some(p) = self.info.pages.get(self.current_page) else {
            return;
        };
        let (pw, ph) = rotated_dims(p.width_pt, p.height_pt, self.rotation_deg);
        let scale_w = (viewport_w_px - 80.0).max(200.0) / (pw * (96.0 / 72.0));
        let scale_h = (viewport_h_px - 64.0).max(200.0) / (ph * (96.0 / 72.0));
        let pct = (scale_w.min(scale_h) * 100.0).round() as u16;
        self.zoom_percent = pct.clamp(PDF_MIN_ZOOM, PDF_MAX_ZOOM);
    }

    pub fn rotate_cw(&mut self) {
        self.rotation_deg = (self.rotation_deg + 90) % 360;
    }

    pub fn rotate_ccw(&mut self) {
        self.rotation_deg = (self.rotation_deg + 270) % 360;
    }

    pub fn update_search(&mut self, query: String) {
        self.search_query = query;
        self.active_hit = 0;
        let trimmed = self.search_query.trim();
        if trimmed.is_empty() {
            self.search_hits.clear();
        } else {
            self.search_hits = self.session.search(trimmed).unwrap_or_default();
            if let Some(first) = self.search_hits.first() {
                let pg = first.page_index;
                self.go_to_page(pg, false);
            }
        }
    }

    pub fn visible_rows(&self) -> Vec<Vec<usize>> {
        let total = self.page_count();
        if total == 0 {
            return Vec::new();
        }
        match self.layout {
            PdfLayoutMode::Single => vec![vec![self.current_page.min(total - 1)]],
            PdfLayoutMode::Continuous => (0..total).map(|i| vec![i]).collect(),
            PdfLayoutMode::Facing => {
                let mut rows = Vec::new();
                let mut i = 0;
                while i < total {
                    let mut pair = vec![i];
                    if i + 1 < total {
                        pair.push(i + 1);
                    }
                    if self.rtl {
                        pair.reverse();
                    }
                    rows.push(pair);
                    i += 2;
                }
                rows
            }
            PdfLayoutMode::Book => {
                let mut rows = vec![vec![0]];
                let mut i = 1;
                while i < total {
                    let mut pair = vec![i];
                    if i + 1 < total {
                        pair.push(i + 1);
                    }
                    if self.rtl {
                        pair.reverse();
                    }
                    rows.push(pair);
                    i += 2;
                }
                rows
            }
        }
    }

    pub fn pages_to_prefetch(&self) -> Vec<usize> {
        let total = self.page_count();
        if total == 0 {
            return Vec::new();
        }
        if total <= 16 {
            return (0..total).collect();
        }
        let start = self.current_page.saturating_sub(2);
        let end = (self.current_page + 5).min(total);
        (start..end).collect()
    }

    pub fn best_cached_page(
        &self,
        page_idx: usize,
        zoom: u16,
        rot: u16,
    ) -> Option<Arc<RenderImage>> {
        if let Some(exact) = self.rendered.get(&(page_idx, zoom, rot)) {
            return Some(Arc::clone(exact));
        }
        self.rendered
            .iter()
            .filter(|((idx, _z, r), _)| *idx == page_idx && *r == rot)
            .min_by_key(|((_, z, _), _)| z.abs_diff(zoom))
            .map(|(_, img)| Arc::clone(img))
            .or_else(|| {
                if rot.is_multiple_of(360) {
                    self.thumbnails.get(&page_idx).cloned()
                } else {
                    None
                }
            })
    }

    fn page_dims_pt(&self, page_idx: usize) -> (f32, f32) {
        self.info
            .pages
            .get(page_idx)
            .map(|p| (p.width_pt, p.height_pt))
            .unwrap_or((612.0, 792.0))
    }

    fn ensure_layout_sync(&mut self, page_idx: usize) -> Option<Arc<PdfPageTextLayout>> {
        if let Some(l) = self.text_layouts.get(&page_idx) {
            return Some(Arc::clone(l));
        }
        if let Ok(layout) = self.session.page_text_layout(page_idx) {
            let arc = Arc::new(layout);
            self.text_layouts.insert(page_idx, Arc::clone(&arc));
            return Some(arc);
        }
        None
    }
}

/// Converts PDFium's native BGRA buffer directly into a GPUI [`RenderImage`].
pub fn bgra_to_render_image(page: &PdfRenderedPage) -> Option<Arc<RenderImage>> {
    let buffer = RgbaImage::from_raw(page.width, page.height, page.bgra.clone())?;
    let frame = Frame::new(buffer);
    Some(Arc::new(RenderImage::new(vec![frame])))
}

pub fn rotated_dims(w_pt: f32, h_pt: f32, rotation_deg: u16) -> (f32, f32) {
    match rotation_deg % 360 {
        90 | 270 => (h_pt.max(1.0), w_pt.max(1.0)),
        _ => (w_pt.max(1.0), h_pt.max(1.0)),
    }
}

/// Triggers async background page, link, text-layout, and thumbnail loads for the active PDF.
pub fn schedule_pdf_prefetches(
    shell: &mut OmniViewShell,
    tab_id: TabId,
    cx: &mut Context<OmniViewShell>,
) {
    let Some(pdf) = shell
        .state
        .contents
        .get_mut(&tab_id)
        .and_then(|c| c.as_pdf_mut())
    else {
        return;
    };

    let zoom = pdf.zoom_percent;
    let rot = pdf.rotation_deg;
    let session = Arc::clone(&pdf.session);

    if pdf.rendered.len() > 32 {
        pdf.rendered.retain(|(idx, z, r), _| {
            *z == zoom && *r == rot && idx.abs_diff(pdf.current_page) <= 4
        });
    }

    let pages = pdf.pages_to_prefetch();
    let mut to_render = Vec::new();
    let mut to_links = Vec::new();
    let mut to_layouts = Vec::new();
    for p in pages {
        let key = (p, zoom, rot);
        if !pdf.rendered.contains_key(&key) && pdf.pending_pages.insert(key) {
            to_render.push(p);
        }
        if !pdf.links.contains_key(&p) && pdf.pending_links.insert(p) {
            to_links.push(p);
        }
        if !pdf.text_layouts.contains_key(&p) && pdf.pending_layouts.insert(p) {
            to_layouts.push(p);
        }
    }

    let total = pdf.page_count();
    let mut to_thumbs = Vec::new();
    for idx in 0..total.min(12) {
        if !pdf.thumbnails.contains_key(&idx) && pdf.pending_thumbs.insert(idx) {
            to_thumbs.push(idx);
        }
    }
    let near_start = pdf.current_page.saturating_sub(3);
    let near_end = (pdf.current_page + 6).min(total);
    for idx in near_start..near_end {
        if !pdf.thumbnails.contains_key(&idx) && pdf.pending_thumbs.insert(idx) {
            to_thumbs.push(idx);
        }
    }

    for page_index in to_render {
        let sess = Arc::clone(&session);
        let key = (page_index, zoom, rot);
        cx.spawn(async move |this, cx| {
            let rendered = cx
                .background_executor()
                .spawn(async move { sess.render_page(page_index, zoom, rot).ok() })
                .await;
            let image = rendered.as_deref().and_then(bgra_to_render_image);
            let _ = this.update(cx, |shell, cx| {
                if let Some(pdf) = shell
                    .state
                    .contents
                    .get_mut(&tab_id)
                    .and_then(|c| c.as_pdf_mut())
                {
                    pdf.pending_pages.remove(&key);
                    if let Some(img_arc) = image {
                        pdf.rendered.insert(key, img_arc);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    for page_index in to_links {
        let sess = Arc::clone(&session);
        cx.spawn(async move |this, cx| {
            let links = cx
                .background_executor()
                .spawn(async move { sess.page_links(page_index).unwrap_or_default() })
                .await;
            let _ = this.update(cx, |shell, cx| {
                if let Some(pdf) = shell
                    .state
                    .contents
                    .get_mut(&tab_id)
                    .and_then(|c| c.as_pdf_mut())
                {
                    pdf.pending_links.remove(&page_index);
                    pdf.links.insert(page_index, links);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    for page_index in to_layouts {
        let sess = Arc::clone(&session);
        cx.spawn(async move |this, cx| {
            let layout = cx
                .background_executor()
                .spawn(async move { sess.page_text_layout(page_index).ok().map(Arc::new) })
                .await;
            let _ = this.update(cx, |shell, _cx| {
                if let Some(pdf) = shell
                    .state
                    .contents
                    .get_mut(&tab_id)
                    .and_then(|c| c.as_pdf_mut())
                {
                    pdf.pending_layouts.remove(&page_index);
                    if let Some(l) = layout {
                        pdf.text_layouts.insert(page_index, l);
                    }
                }
            });
        })
        .detach();
    }

    for page_index in to_thumbs {
        let sess = Arc::clone(&session);
        cx.spawn(async move |this, cx| {
            let thumb = cx
                .background_executor()
                .spawn(async move { sess.render_thumbnail(page_index, PDF_THUMB_MAX_DIM_PX).ok() })
                .await;
            let image = thumb.as_deref().and_then(bgra_to_render_image);
            let _ = this.update(cx, |shell, cx| {
                if let Some(pdf) = shell
                    .state
                    .contents
                    .get_mut(&tab_id)
                    .and_then(|c| c.as_pdf_mut())
                {
                    pdf.pending_thumbs.remove(&page_index);
                    if let Some(img_arc) = image {
                        pdf.thumbnails.insert(page_index, img_arc);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

/// Window-root mouse-move handler so PDF drags never drop outside a page or over links.
pub fn handle_pdf_mouse_move(
    shell: &mut OmniViewShell,
    ev: &MouseMoveEvent,
    cx: &mut Context<OmniViewShell>,
) -> bool {
    let Some(pdf) = shell.state.active_pdf_mut() else {
        return false;
    };
    let Some(page_idx) = pdf.drag_page else {
        return false;
    };
    let Some(bounds) = pdf.page_bounds.borrow().get(&page_idx).copied() else {
        return false;
    };
    let bw = f32::from(bounds.size.width).max(1.0);
    let bh = f32::from(bounds.size.height).max(1.0);
    let nx = ((f32::from(ev.position.x - bounds.origin.x)) / bw).clamp(0.0, 1.0);
    let ny = ((f32::from(ev.position.y - bounds.origin.y)) / bh).clamp(0.0, 1.0);

    if let Some([sx, sy]) = pdf.drag_start_norm
        && ((nx - sx).abs() > 0.005 || (ny - sy).abs() > 0.005)
    {
        pdf.drag_moved = true;
    }
    pdf.drag_curr_norm = Some([nx, ny]);

    let (pw, ph) = pdf.page_dims_pt(page_idx);
    let (cur_x_pt, cur_y_pt) = screen_norm_to_pdf_point(nx, ny, pw, ph, pdf.rotation_deg);

    // Handle live dragging/resizing of the inline MS-Word-style FreeText box!
    match pdf.drag_op {
        PdfDragOp::MoveTextBox {
            start_rect,
            start_pdf_pt: (sx, sy),
        } => {
            let w = (start_rect.right - start_rect.left).max(72.0);
            let h = (start_rect.top - start_rect.bottom).max(28.0);
            let dx = cur_x_pt - sx;
            let dy = cur_y_pt - sy;
            let left = (start_rect.left + dx).clamp(4.0, (pw - w - 4.0).max(4.0));
            let bottom = (start_rect.bottom + dy).clamp(4.0, (ph - h - 4.0).max(4.0));
            if let Some(ref mut tb) = pdf.inline_text_box {
                tb.rect_pt = PdfRectPt {
                    left,
                    bottom,
                    right: left + w,
                    top: bottom + h,
                };
            }
            pdf.drag_moved = true;
            cx.notify();
            return true;
        }
        PdfDragOp::ResizeTextBox {
            start_rect,
            start_pdf_pt: (sx, sy),
        } => {
            let dx = cur_x_pt - sx;
            let dy = cur_y_pt - sy;
            let right = (start_rect.right + dx).clamp(start_rect.left + 72.0, (pw - 4.0).max(76.0));
            let bottom = (start_rect.bottom + dy).clamp(4.0, start_rect.top - 28.0);
            if let Some(ref mut tb) = pdf.inline_text_box {
                tb.rect_pt = PdfRectPt {
                    left: start_rect.left,
                    bottom,
                    right,
                    top: start_rect.top,
                };
            }
            pdf.drag_moved = true;
            cx.notify();
            return true;
        }
        PdfDragOp::Select => {}
    }

    // Live freehand Ink drawing capture or Rectangle shape preview!
    let sel_mode = pdf.effective_selection_mode();
    let tool = pdf.effective_annot_tool();
    if tool == PdfAnnotationTool::Draw {
        let should_push = pdf
            .ink_stroke_pts
            .last()
            .is_none_or(|&(lx, ly)| (cur_x_pt - lx).hypot(cur_y_pt - ly) >= 2.0);
        if should_push {
            pdf.ink_stroke_pts.push((cur_x_pt, cur_y_pt));
        }
        pdf.drag_moved = true;
        cx.notify();
        return true;
    }

    // Live browser-like text selection preview while dragging (works for pure selection AND every markup tool in Text mode!).
    if sel_mode == SelectionMode::Text
        && !tool.is_insert()
        && pdf.drag_moved
        && let (Some(anchor), Some(layout)) = (
            pdf.text_sel_anchor,
            pdf.text_layouts.get(&page_idx).cloned(),
        )
        && let Some(end_idx) = layout.nearest_char_index(cur_x_pt, cur_y_pt, 48.0)
    {
        pdf.text_sel_page = Some(page_idx);
        pdf.text_sel_end = Some(end_idx);
        pdf.selected_text_cache = Some(layout.text_for_range(anchor, end_idx));
    }
    cx.notify();
    true
}

/// Window-root mouse-up handler finalizing text/area selection and applying shared markup targets.
pub fn handle_pdf_mouse_up(
    shell: &mut OmniViewShell,
    _ev: &MouseUpEvent,
    cx: &mut Context<OmniViewShell>,
) -> bool {
    let Some(active_tab_id) = shell.state.active_tab().map(|t| t.id) else {
        return false;
    };
    let finish = {
        let Some(pdf) = shell.state.active_pdf_mut() else {
            return false;
        };
        let Some(page_idx) = pdf.drag_page.take() else {
            return false;
        };
        let drag_op = std::mem::take(&mut pdf.drag_op);
        let tab_id = pdf.drag_tab_id.take().unwrap_or(active_tab_id);
        let start = pdf.drag_start_norm.take();
        let end = pdf.drag_curr_norm.take();
        let moved = pdf.drag_moved;
        pdf.drag_moved = false;
        if !matches!(drag_op, PdfDragOp::Select) {
            return true;
        }
        let (Some([sx, sy]), Some([ex, ey])) = (start, end) else {
            return true;
        };
        (
            tab_id,
            page_idx,
            pdf.effective_selection_mode(),
            pdf.effective_annot_tool(),
            pdf.active_color,
            pdf.rotation_deg,
            [sx, sy],
            [ex, ey],
            moved,
        )
    };

    let (tab_id, page_idx, sel_mode, tool, color, rot, [sx, sy], [ex, ey], moved) = finish;

    // Tiny click without drag: handle hyperlink click (in pure selection mode) or clear previous selection.
    if !moved {
        let link_target = {
            let Some(pdf) = shell.state.active_pdf() else {
                return true;
            };
            let (pw, ph) = pdf.page_dims_pt(page_idx);
            let (px_pt, py_pt) = screen_norm_to_pdf_point(sx, sy, pw, ph, rot);
            pdf.links.get(&page_idx).and_then(|ls| {
                ls.iter()
                    .find(|l| {
                        px_pt >= l.rect_pt.left
                            && px_pt <= l.rect_pt.right
                            && py_pt >= l.rect_pt.bottom
                            && py_pt <= l.rect_pt.top
                    })
                    .map(|l| l.target.clone())
            })
        };

        if tool == PdfAnnotationTool::None
            && sel_mode == SelectionMode::Text
            && let Some(target) = link_target
        {
            match target {
                PdfLinkTarget::InternalPage(dest) => {
                    if let Some(p) = shell.state.active_pdf_mut() {
                        p.go_to_page(dest, true);
                    }
                    schedule_pdf_prefetches(shell, tab_id, cx);
                }
                PdfLinkTarget::ExternalUrl(url) => {
                    cx.open_url(&url);
                    shell.state.status_notice = Some("Opened link in system browser".to_owned());
                }
                PdfLinkTarget::Blocked(_) => {
                    shell.state.status_notice = Some("Blocked unsafe PDF link scheme".to_owned());
                }
            }
            cx.notify();
            return true;
        }

        if let Some(pdf) = shell.state.active_pdf_mut()
            && sel_mode == SelectionMode::Text
            && pdf.text_sel_anchor.is_some()
            && pdf.text_sel_end == pdf.text_sel_anchor
        {
            // Keep double/triple click selection; only clear on single click.
            pdf.clear_selection();
        }
        cx.notify();
        return true;
    }

    if tool == PdfAnnotationTool::Draw {
        let mut created = false;
        if let Some(pdf) = shell.state.active_pdf_mut() {
            let pts = std::mem::take(&mut pdf.ink_stroke_pts);
            if pts.len() >= 2 {
                pdf.push_undo_snapshot();
                match pdf.session.add_ink_annotation(page_idx, pts, color, 2.5) {
                    Ok(updated) => {
                        pdf.annotations = updated;
                        pdf.record_mutation_done();
                        pdf.invalidate_page_images(page_idx);
                        created = true;
                        shell.state.status_notice = Some(format!(
                            "Added Ink drawing on page {} (Save As to keep)",
                            page_idx + 1
                        ));
                    }
                    Err(err) => {
                        pdf.undo_stack.pop();
                        shell.state.status_notice = Some(err.to_string());
                    }
                }
            }
        }
        if created {
            schedule_pdf_prefetches(shell, tab_id, cx);
        }
        cx.notify();
        return true;
    }

    if tool == PdfAnnotationTool::Rect {
        let mut created = false;
        if let Some(pdf) = shell.state.active_pdf_mut() {
            let (pw, ph) = pdf.page_dims_pt(page_idx);
            let (x0, y0) = screen_norm_to_pdf_point(sx, sy, pw, ph, rot);
            let (x1, y1) = screen_norm_to_pdf_point(ex, ey, pw, ph, rot);
            let rect = PdfRectPt {
                left: x0.min(x1),
                bottom: y0.min(y1),
                right: x0.max(x1),
                top: y0.max(y1),
            };
            if (rect.right - rect.left) >= 4.0 && (rect.top - rect.bottom) >= 4.0 {
                pdf.push_undo_snapshot();
                match pdf.session.add_annotation(
                    page_idx,
                    PdfAnnotationKind::Square,
                    vec![rect],
                    String::new(),
                    color,
                ) {
                    Ok(updated) => {
                        pdf.annotations = updated;
                        pdf.record_mutation_done();
                        pdf.invalidate_page_images(page_idx);
                        created = true;
                        shell.state.status_notice = Some(format!(
                            "Added Rectangle on page {} (Save As to keep)",
                            page_idx + 1
                        ));
                    }
                    Err(err) => {
                        pdf.undo_stack.pop();
                        shell.state.status_notice = Some(err.to_string());
                    }
                }
            }
        }
        if created {
            schedule_pdf_prefetches(shell, tab_id, cx);
        }
        cx.notify();
        return true;
    }

    if tool.is_insert() {
        cx.notify();
        return true;
    }

    // Build ONE shared `PdfSelectionTarget` according to `SelectionMode` (Text vs Area).
    let mut created = false;
    if let Some(pdf) = shell.state.active_pdf_mut() {
        let (pw, ph) = pdf.page_dims_pt(page_idx);
        let (x0, y0) = screen_norm_to_pdf_point(sx, sy, pw, ph, rot);
        let (x1, y1) = screen_norm_to_pdf_point(ex, ey, pw, ph, rot);
        let drag_rect = PdfRectPt {
            left: x0.min(x1),
            right: x0.max(x1),
            bottom: y0.min(y1),
            top: y0.max(y1),
        };

        let target: Option<PdfSelectionTarget> = match sel_mode {
            SelectionMode::Text => {
                let anchor_end = pdf.text_sel_anchor.zip(pdf.text_sel_end);
                pdf.ensure_layout_sync(page_idx).and_then(|layout| {
                    let (a, b) = anchor_end.or_else(|| {
                        let a = layout.nearest_char_index(x0, y0, 36.0)?;
                        let b = layout.nearest_char_index(x1, y1, 36.0)?;
                        Some((a, b))
                    })?;
                    layout.target_from_char_range(page_idx, a, b)
                })
            }
            SelectionMode::Area => pdf
                .ensure_layout_sync(page_idx)
                .and_then(|layout| layout.target_in_rect(page_idx, drag_rect)),
        };

        if tool == PdfAnnotationTool::None {
            // Pure selection mode: update visual selection & copy buffer.
            match sel_mode {
                SelectionMode::Text => {
                    if let Some(ref sel) = pdf.selected_text_cache {
                        let count = sel.trim().chars().count();
                        shell.state.status_notice = if count > 0 {
                            Some(format!("Selected {count} chars — Ctrl+C to copy"))
                        } else {
                            None
                        };
                    }
                }
                SelectionMode::Area => {
                    pdf.clear_selection();
                    pdf.area_sel = Some((page_idx, drag_rect));
                    if let Some(t) = target {
                        let count = t.text.trim().chars().count();
                        pdf.selected_text_cache = if count > 0 { Some(t.text) } else { None };
                        shell.state.status_notice = Some(if count > 0 {
                            format!("Selected region ({count} chars) — Ctrl+C to copy")
                        } else {
                            "No selectable text in region".to_owned()
                        });
                    } else {
                        shell.state.status_notice = Some("No selectable text in region".to_owned());
                    }
                }
            }
        } else if let Some(kind) = tool.annotation_kind()
            && kind.is_markup()
        {
            match target {
                None => {
                    pdf.clear_selection();
                    shell.state.status_notice = Some(match sel_mode {
                        SelectionMode::Text => {
                            "No selectable text found — drag directly across text".to_owned()
                        }
                        SelectionMode::Area => "No selectable text inside selected area".to_owned(),
                    });
                }
                Some(ref sel_target) => {
                    pdf.push_undo_snapshot();
                    match pdf.session.apply_markup(sel_target, kind, color) {
                        Ok(updated) => {
                            pdf.annotations = updated;
                            pdf.record_mutation_done();
                            pdf.clear_selection();
                            pdf.invalidate_page_images(page_idx);
                            created = true;
                            shell.state.status_notice = Some(format!(
                                "Added {} on page {} (Save As to keep)",
                                kind.label(),
                                page_idx + 1
                            ));
                        }
                        Err(err) => {
                            pdf.undo_stack.pop();
                            shell.state.status_notice = Some(err.to_string());
                        }
                    }
                }
            }
        }
    }
    if created {
        schedule_pdf_prefetches(shell, tab_id, cx);
    }

    cx.notify();
    true
}

/// Renders the scrollable PDF page canvas on the neutral desk surface.
pub fn render_pdf_view(
    tab_id: TabId,
    pdf: &LoadedPdf,
    tokens: ThemeTokens,
    cx: &mut Context<OmniViewShell>,
) -> impl IntoElement + use<> {
    let rows = pdf.visible_rows();
    let zoom = pdf.zoom_percent;
    let rot = pdf.rotation_deg;
    let active_hit_page_rect = pdf.search_hits.get(pdf.active_hit).cloned();

    let row_els: Vec<gpui::AnyElement> = rows
        .into_iter()
        .map(|row| {
            let page_els: Vec<gpui::AnyElement> = row
                .into_iter()
                .map(|page_idx| {
                    render_single_page_sheet(
                        tab_id,
                        pdf,
                        page_idx,
                        zoom,
                        rot,
                        active_hit_page_rect.as_ref(),
                        tokens,
                        cx,
                    )
                })
                .collect();
            div()
                .flex_none()
                .min_w_full()
                .flex()
                .items_start()
                .justify_center()
                .gap_6()
                .children(page_els)
                .into_any_element()
        })
        .collect();

    div()
        .id("pdf-view-container")
        .flex()
        .flex_1()
        .w_full()
        .h_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .overflow_hidden()
        .bg(tokens.window_background)
        .on_scroll(cx.listener(move |this, event: &ScrollEvent, _w, cx| {
            if !event.modifiers.control {
                return;
            }
            let dy = match event.delta {
                ScrollDelta::Lines(pt) => pt.y,
                ScrollDelta::Pixels(pt) => f32::from(pt.y),
            };
            if dy > 0.0 {
                if let Some(pdf) = this.state.active_pdf_mut() {
                    pdf.zoom_in();
                }
                schedule_pdf_prefetches(this, tab_id, cx);
                cx.notify();
            } else if dy < 0.0 {
                if let Some(pdf) = this.state.active_pdf_mut() {
                    pdf.zoom_out();
                }
                schedule_pdf_prefetches(this, tab_id, cx);
                cx.notify();
            }
        }))
        .child(
            div()
                .relative()
                .size_full()
                .child(
                    div()
                        .id("pdf-scroll")
                        .size_full()
                        .overflow_y_scroll()
                        .overflow_x_scroll()
                        .track_scroll(&pdf.scroll)
                        .child(
                            div()
                                .min_w_full()
                                .flex()
                                .flex_col()
                                .items_center()
                                .px_10()
                                .py_8()
                                .gap_8()
                                .children(row_els),
                        ),
                )
                .child(crate::components::scrollbar::vertical_scrollbar(
                    "pdf-scrollbar",
                    &pdf.scroll,
                    tokens,
                )),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_single_page_sheet(
    tab_id: TabId,
    pdf: &LoadedPdf,
    page_idx: usize,
    zoom: u16,
    rot: u16,
    active_hit: Option<&PdfSearchHit>,
    tokens: ThemeTokens,
    cx: &mut Context<OmniViewShell>,
) -> gpui::AnyElement {
    let (base_w_pt, base_h_pt) = pdf.page_dims_pt(page_idx);
    let (rot_w_pt, rot_h_pt) = rotated_dims(base_w_pt, base_h_pt, rot);
    let scale = (f32::from(zoom) / 100.0) * (96.0 / 72.0);
    let disp_w = (rot_w_pt * scale).max(60.0);
    let disp_h = (rot_h_pt * scale).max(60.0);

    let rendered = pdf.best_cached_page(page_idx, zoom, rot);
    let is_current = page_idx == pdf.current_page;
    let sel_mode = pdf.effective_selection_mode();
    let annot_tool = pdf.effective_annot_tool();
    let bounds_map = Rc::clone(&pdf.page_bounds);

    let mut overlays: Vec<gpui::AnyElement> = Vec::new();

    // 1. Rotation-aware search match highlights.
    for hit in pdf.search_hits.iter().filter(|h| h.page_index == page_idx) {
        let is_active = active_hit.is_some_and(|a| a == hit);
        let bg = if is_active {
            rgba(0x1e647866)
        } else {
            rgba(0xffe66d66)
        };
        for r in &hit.rects_pt {
            let [nx, ny, nw, nh] = r.to_normalized_rotated(base_w_pt, base_h_pt, rot);
            overlays.push(
                div()
                    .absolute()
                    .left(px(nx * disp_w))
                    .top(px(ny * disp_h))
                    .w(px((nw * disp_w).max(2.0)))
                    .h(px((nh * disp_h).max(2.0)))
                    .rounded(px(2.))
                    .bg(bg)
                    .into_any_element(),
            );
        }
    }

    // 2. Browser-like per-line text selection highlights (tinted by active markup colour in annotation mode!).
    let sel_bg = if annot_tool.is_markup() {
        let ac = pdf.active_color;
        rgba(((ac[0] as u32) << 24) | ((ac[1] as u32) << 16) | ((ac[2] as u32) << 8) | 0x66)
    } else {
        rgba(0x3b82f655)
    };
    if pdf.text_sel_page == Some(page_idx)
        && let (Some(a), Some(b), Some(layout)) = (
            pdf.text_sel_anchor,
            pdf.text_sel_end,
            pdf.text_layouts.get(&page_idx),
        )
    {
        for r in layout.line_rects_for_range(a, b) {
            let [nx, ny, nw, nh] = r.to_normalized_rotated(base_w_pt, base_h_pt, rot);
            overlays.push(
                div()
                    .absolute()
                    .left(px(nx * disp_w))
                    .top(px(ny * disp_h))
                    .w(px((nw * disp_w).max(2.0)))
                    .h(px((nh * disp_h).max(2.0)))
                    .rounded(px(2.))
                    .bg(sel_bg)
                    .into_any_element(),
            );
        }
    }

    // 3. Area selection overlay.
    if let Some((sp, r)) = pdf.area_sel
        && sp == page_idx
    {
        let [nx, ny, nw, nh] = r.to_normalized_rotated(base_w_pt, base_h_pt, rot);
        overlays.push(
            div()
                .absolute()
                .left(px(nx * disp_w))
                .top(px(ny * disp_h))
                .w(px((nw * disp_w).max(2.0)))
                .h(px((nh * disp_h).max(2.0)))
                .border_1()
                .border_color(tokens.accent)
                .bg(rgba(0x1e647828))
                .into_any_element(),
        );
    }

    // 4. Live rectangular drag preview (Area mode OR Rect shape tool!).
    if (sel_mode == SelectionMode::Area || annot_tool == PdfAnnotationTool::Rect)
        && !matches!(
            annot_tool,
            PdfAnnotationTool::AddText | PdfAnnotationTool::StickyNote | PdfAnnotationTool::Draw
        )
        && pdf.drag_page == Some(page_idx)
        && let (Some([sx, sy]), Some([cx_n, cy_n])) = (pdf.drag_start_norm, pdf.drag_curr_norm)
    {
        let [nx, ny, nw, nh] = [
            sx.min(cx_n),
            sy.min(cy_n),
            (cx_n - sx).abs(),
            (cy_n - sy).abs(),
        ];
        let ac = pdf.active_color;
        let border_rgb = if annot_tool.is_markup() {
            rgb(((ac[0] as u32) << 16) | ((ac[1] as u32) << 8) | (ac[2] as u32))
        } else {
            tokens.accent
        };
        let fill = if annot_tool.is_markup() {
            rgba(((ac[0] as u32) << 24) | ((ac[1] as u32) << 16) | ((ac[2] as u32) << 8) | 0x38)
        } else {
            rgba(0x1e647828)
        };
        overlays.push(
            div()
                .absolute()
                .left(px(nx * disp_w))
                .top(px(ny * disp_h))
                .w(px((nw * disp_w).max(2.0)))
                .h(px((nh * disp_h).max(2.0)))
                .border_1()
                .border_color(border_rgb)
                .bg(fill)
                .into_any_element(),
        );
    }

    // 4b. Live freehand Ink stroke preview dots.
    if annot_tool == PdfAnnotationTool::Draw
        && pdf.drag_page == Some(page_idx)
        && !pdf.ink_stroke_pts.is_empty()
    {
        let ac = pdf.active_color;
        let dot_rgb = rgb(((ac[0] as u32) << 16) | ((ac[1] as u32) << 8) | (ac[2] as u32));
        for &(ix, iy) in &pdf.ink_stroke_pts {
            let [nx, ny] = pdf_point_to_screen_norm(ix, iy, base_w_pt, base_h_pt, rot);
            overlays.push(
                div()
                    .absolute()
                    .left(px(nx * disp_w - 2.0))
                    .top(px(ny * disp_h - 2.0))
                    .size(px(4.))
                    .rounded(px(2.))
                    .bg(dot_rgb)
                    .into_any_element(),
            );
        }
    }

    // 4c. Interactive coloured Sticky Note pin overlays (so notes reflect chosen colour & open on click!).
    for annot in pdf
        .annotations
        .iter()
        .filter(|a| a.page_index == page_idx && a.kind == "Text")
    {
        let [nx, ny, _nw, _nh] = annot
            .rect_pt
            .to_normalized_rotated(base_w_pt, base_h_pt, rot);
        let pin_color = annot.color_rgba.unwrap_or(ANNOTATION_COLOR_PRESETS[0].1);
        let pin_rgb =
            ((pin_color[0] as u32) << 16) | ((pin_color[1] as u32) << 8) | (pin_color[2] as u32);
        let annot_idx = annot.annot_index;
        let annot_rect = annot.rect_pt;
        let annot_text = annot.contents.clone();
        let tip_text = if annot_text.trim().is_empty() {
            "Sticky Note (click to edit)".to_owned()
        } else {
            let short: String = annot_text.trim().chars().take(80).collect();
            format!("{short} — click to edit")
        };
        overlays.push(
            div()
                .id(("sticky-pin", page_idx * 10_000 + annot_idx))
                .absolute()
                .left(px((nx * disp_w - 2.0).clamp(0.0, (disp_w - 24.0).max(0.0))))
                .top(px((ny * disp_h - 2.0).clamp(0.0, (disp_h - 24.0).max(0.0))))
                .size(px(22.))
                .rounded(px(6.))
                .bg(rgb(pin_rgb))
                .border_1()
                .border_color(rgba(0x00000044))
                .shadow(page_shadow(tokens))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(0x1e293b))
                .cursor_pointer()
                .tooltip(move |_w, cx| {
                    crate::components::text_tooltip(tip_text.clone(), tokens, cx)
                })
                .on_mouse_down(MouseButton::Left, |_ev, _w, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _ev, _w, cx| {
                    cx.stop_propagation();
                    if let Some(p) = this.state.active_pdf_mut() {
                        p.inline_text_box = None;
                        p.note_editor = Some(NoteEditorState {
                            page_index: page_idx,
                            annot_index: Some(annot_idx),
                            kind: PdfAnnotationKind::TextNote,
                            rect_pt: annot_rect,
                            text: annot_text.clone(),
                            color_rgba: pin_color,
                            font_size_pt: p.default_text_size_pt,
                        });
                    }
                    cx.notify();
                }))
                .child("✎")
                .into_any_element(),
        );
    }

    // 5. MS-Word-style live inline draggable & resizable FreeText box on this page!
    if let Some(ref tb) = pdf.inline_text_box
        && tb.page_index == page_idx
    {
        overlays.push(render_inline_text_box(
            tab_id, tb, base_w_pt, base_h_pt, disp_w, disp_h, scale, rot, tokens, cx,
        ));
    }

    let cursor_style = if annot_tool == PdfAnnotationTool::AddText {
        CursorStyle::IBeam
    } else if annot_tool == PdfAnnotationTool::StickyNote || sel_mode == SelectionMode::Area {
        CursorStyle::Crosshair
    } else {
        CursorStyle::IBeam
    };

    let content = match rendered {
        Some(image) => img(image).w(px(disp_w)).h(px(disp_h)).into_any_element(),
        None => div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .text_color(rgb(0x888888))
            .child(format!("Rendering page {}…", page_idx + 1))
            .into_any_element(),
    };

    div()
        .id(("pdf-page", page_idx))
        .relative()
        .flex_none()
        .w(px(disp_w))
        .h(px(disp_h))
        .rounded(px(4.))
        .bg(rgb(0xffffff))
        .shadow(page_shadow(tokens))
        .border_1()
        .border_color(if is_current {
            tokens.accent
        } else {
            tokens.border_subtle
        })
        .overflow_hidden()
        .cursor(cursor_style)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                let Some(pdf) = this.state.active_pdf_mut() else {
                    return;
                };
                pdf.current_page = page_idx;
                let Some(bounds) = pdf.page_bounds.borrow().get(&page_idx).copied() else {
                    return;
                };
                let bw = f32::from(bounds.size.width).max(1.0);
                let bh = f32::from(bounds.size.height).max(1.0);
                let nx = ((f32::from(ev.position.x - bounds.origin.x)) / bw).clamp(0.0, 1.0);
                let ny = ((f32::from(ev.position.y - bounds.origin.y)) / bh).clamp(0.0, 1.0);
                let (pw, ph) = pdf.page_dims_pt(page_idx);
                let (px_pt, py_pt) = screen_norm_to_pdf_point(nx, ny, pw, ph, pdf.rotation_deg);

                let sel_mode = pdf.effective_selection_mode();
                let annot_tool = pdf.effective_annot_tool();

                // Clicking outside an active inline text box commits it cleanly first!
                if pdf.inline_text_box.is_some() {
                    let (msg, prefetch) = match pdf.commit_inline_text_box() {
                        Ok(Some(m)) => (Some(m.to_owned()), true),
                        Err(e) => (Some(e), false),
                        Ok(None) => (None, false),
                    };
                    if annot_tool == PdfAnnotationTool::AddText {
                        if let Some(existing) = pdf.freetext_at(page_idx, px_pt, py_pt) {
                            pdf.inline_text_box = Some(InlineTextBoxState {
                                page_index: page_idx,
                                annot_index: Some(existing.annot_index),
                                rect_pt: existing.rect_pt,
                                text: existing.contents,
                                color_rgba: existing.color_rgba.unwrap_or(FREETEXT_INK_SLATE),
                                font_size_pt: existing
                                    .font_size_pt
                                    .unwrap_or(pdf.default_text_size_pt),
                            });
                        } else {
                            let box_rect = pdf.default_inline_box_rect(page_idx, px_pt, py_pt);
                            pdf.inline_text_box = Some(InlineTextBoxState {
                                page_index: page_idx,
                                annot_index: None,
                                rect_pt: box_rect,
                                text: String::new(),
                                color_rgba: pdf.active_color,
                                font_size_pt: pdf.default_text_size_pt,
                            });
                        }
                    }
                    if let Some(m) = msg {
                        this.state.status_notice = Some(m);
                    }
                    if prefetch {
                        schedule_pdf_prefetches(this, tab_id, cx);
                    }
                    cx.notify();
                    return;
                }

                // Sticky Note opens the compact modal dialog.
                if annot_tool == PdfAnnotationTool::StickyNote {
                    let note_rect = PdfRectPt {
                        left: px_pt,
                        bottom: (py_pt - 24.0).max(0.0),
                        right: (px_pt + 24.0).min(pw),
                        top: py_pt,
                    };
                    pdf.note_editor = Some(NoteEditorState {
                        page_index: page_idx,
                        annot_index: None,
                        kind: PdfAnnotationKind::TextNote,
                        rect_pt: note_rect,
                        text: String::new(),
                        color_rgba: pdf.active_color,
                        font_size_pt: pdf.default_text_size_pt,
                    });
                    cx.notify();
                    return;
                }

                // Add Text opens (or edits an existing) MS-Word-style inline text box on the page!
                if annot_tool == PdfAnnotationTool::AddText {
                    if let Some(existing) = pdf.freetext_at(page_idx, px_pt, py_pt) {
                        pdf.inline_text_box = Some(InlineTextBoxState {
                            page_index: page_idx,
                            annot_index: Some(existing.annot_index),
                            rect_pt: existing.rect_pt,
                            text: existing.contents,
                            color_rgba: existing.color_rgba.unwrap_or(FREETEXT_INK_SLATE),
                            font_size_pt: existing.font_size_pt.unwrap_or(pdf.default_text_size_pt),
                        });
                    } else {
                        let box_rect = pdf.default_inline_box_rect(page_idx, px_pt, py_pt);
                        pdf.inline_text_box = Some(InlineTextBoxState {
                            page_index: page_idx,
                            annot_index: None,
                            rect_pt: box_rect,
                            text: String::new(),
                            color_rgba: pdf.active_color,
                            font_size_pt: pdf.default_text_size_pt,
                        });
                    }
                    cx.notify();
                    return;
                }

                // Begin freehand Ink stroke capture.
                if annot_tool == PdfAnnotationTool::Draw {
                    pdf.ink_stroke_pts.clear();
                    pdf.ink_stroke_pts.push((px_pt, py_pt));
                    pdf.drag_op = PdfDragOp::Select;
                    pdf.drag_tab_id = Some(tab_id);
                    pdf.drag_page = Some(page_idx);
                    pdf.drag_start_norm = Some([nx, ny]);
                    pdf.drag_curr_norm = Some([nx, ny]);
                    pdf.drag_moved = false;
                    cx.notify();
                    return;
                }

                // Double/triple click browser-like word or line selection in Text mode!
                if sel_mode == SelectionMode::Text
                    && ev.click_count >= 2
                    && let Some(layout) = pdf.ensure_layout_sync(page_idx)
                    && let Some(hit) = layout.nearest_char_index(px_pt, py_pt, 28.0)
                {
                    let range = if ev.click_count >= 3 {
                        layout.line_range_at(hit)
                    } else {
                        layout.word_range_at(hit)
                    };
                    if let Some((start, end)) = range {
                        if let Some(kind) = annot_tool.annotation_kind()
                            && kind.is_markup()
                            && let Some(target) =
                                layout.target_from_char_range(page_idx, start, end)
                        {
                            let color = pdf.active_color;
                            pdf.push_undo_snapshot();
                            match pdf.session.apply_markup(&target, kind, color) {
                                Ok(updated) => {
                                    pdf.annotations = updated;
                                    pdf.record_mutation_done();
                                    pdf.clear_selection();
                                    pdf.invalidate_page_images(page_idx);
                                    this.state.status_notice = Some(format!(
                                        "Added {} on page {} (Save As to keep)",
                                        kind.label(),
                                        page_idx + 1
                                    ));
                                    schedule_pdf_prefetches(this, tab_id, cx);
                                    cx.notify();
                                    return;
                                }
                                Err(err) => {
                                    pdf.undo_stack.pop();
                                    let msg = err.to_string();
                                    this.state.status_notice = Some(msg);
                                    cx.notify();
                                    return;
                                }
                            }
                        }
                        let txt = layout.text_for_range(start, end);
                        pdf.area_sel = None;
                        pdf.text_sel_page = Some(page_idx);
                        pdf.text_sel_anchor = Some(start);
                        pdf.text_sel_end = Some(end);
                        pdf.selected_text_cache = Some(txt.clone());
                        this.state.status_notice = Some(format!(
                            "Selected {} chars — Ctrl+C to copy",
                            txt.trim().chars().count()
                        ));
                        cx.notify();
                        return;
                    }
                }

                // Begin drag (tracked at window root via handle_pdf_mouse_move / up).
                if sel_mode == SelectionMode::Text {
                    let anchor = pdf
                        .ensure_layout_sync(page_idx)
                        .and_then(|l| l.nearest_char_index(px_pt, py_pt, 28.0));
                    pdf.area_sel = None;
                    pdf.text_sel_anchor = anchor;
                    pdf.text_sel_end = anchor;
                    pdf.text_sel_page = anchor.map(|_| page_idx);
                    pdf.selected_text_cache = None;
                } else {
                    pdf.text_sel_page = None;
                    pdf.text_sel_anchor = None;
                    pdf.text_sel_end = None;
                }

                pdf.drag_tab_id = Some(tab_id);
                pdf.drag_page = Some(page_idx);
                pdf.drag_start_norm = Some([nx, ny]);
                pdf.drag_curr_norm = Some([nx, ny]);
                pdf.drag_moved = false;
                cx.notify();
            }),
        )
        .child(
            canvas(
                move |bounds, _w, _cx| {
                    bounds_map.borrow_mut().insert(page_idx, bounds);
                },
                |_bounds, _state, _w, _cx| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .child(content)
        .children(overlays)
        .when(pdf.bookmarks.contains(&page_idx), |this| {
            this.child(div().absolute().top(px(8.)).right(px(8.)).child(badge(
                "★",
                tokens.accent,
                tokens.on_accent,
            )))
        })
        .into_any_element()
}

/// Renders an MS-Word-style inline draggable, resizable, live-typed text box over the PDF page.
#[allow(clippy::too_many_arguments)]
fn render_inline_text_box(
    tab_id: TabId,
    tb: &InlineTextBoxState,
    base_w_pt: f32,
    base_h_pt: f32,
    disp_w: f32,
    disp_h: f32,
    scale: f32,
    rot: u16,
    tokens: ThemeTokens,
    cx: &mut Context<OmniViewShell>,
) -> gpui::AnyElement {
    let page_idx = tb.page_index;
    let rect_pt = tb.rect_pt;
    let [nx, ny, nw, nh] = rect_pt.to_normalized_rotated(base_w_pt, base_h_pt, rot);
    let left_px = nx * disp_w;
    let top_px = ny * disp_h;
    let box_w_px = (nw * disp_w).max(96.0);
    let box_h_px = (nh * disp_h).max(38.0);
    let toolbar_top = if top_px >= 28.0 {
        -26.0
    } else {
        box_h_px + 2.0
    };
    let text_rgb_u32 = ((tb.color_rgba[0] as u32) << 16)
        | ((tb.color_rgba[1] as u32) << 8)
        | (tb.color_rgba[2] as u32);
    let text_empty = tb.text.is_empty();
    let display_text = if text_empty {
        "Type here…".to_owned()
    } else {
        format!("{}▏", tb.text)
    };
    let font_px = (tb.font_size_pt * scale).clamp(10.0, 72.0);
    let font_size_pt = tb.font_size_pt;
    let annot_idx_opt = tb.annot_index;

    let micro_bar = div()
        .id("ft-inline-bar")
        .absolute()
        .left_0()
        .top(px(toolbar_top))
        .flex()
        .items_center()
        .gap_1()
        .h(px(24.))
        .px_1p5()
        .rounded(px(5.))
        .bg(tokens.paper)
        .border_1()
        .border_color(tokens.accent)
        .shadow(page_shadow(tokens))
        .on_mouse_down(MouseButton::Left, |_ev, _w, cx| cx.stop_propagation())
        .child(
            div()
                .id("ft-move-handle")
                .px_1()
                .text_xs()
                .text_color(tokens.text_secondary)
                .cursor(CursorStyle::OpenHand)
                .tooltip(move |_w, cx| {
                    crate::components::text_tooltip("Drag to move text box", tokens, cx)
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                        cx.stop_propagation();
                        if let Some(pdf) = this.state.active_pdf_mut()
                            && let Some(bounds) = pdf.page_bounds.borrow().get(&page_idx).copied()
                            && let Some(ref curr) = pdf.inline_text_box
                        {
                            let bw = f32::from(bounds.size.width).max(1.0);
                            let bh = f32::from(bounds.size.height).max(1.0);
                            let mx =
                                (f32::from(ev.position.x - bounds.origin.x) / bw).clamp(0.0, 1.0);
                            let my =
                                (f32::from(ev.position.y - bounds.origin.y) / bh).clamp(0.0, 1.0);
                            let (pw, ph) = pdf.page_dims_pt(page_idx);
                            let start_pdf_pt =
                                screen_norm_to_pdf_point(mx, my, pw, ph, pdf.rotation_deg);
                            pdf.drag_op = PdfDragOp::MoveTextBox {
                                start_rect: curr.rect_pt,
                                start_pdf_pt,
                            };
                            pdf.drag_tab_id = Some(tab_id);
                            pdf.drag_page = Some(page_idx);
                            pdf.drag_moved = false;
                        }
                    }),
                )
                .child("⋮⋮"),
        )
        .child(
            div()
                .id("ft-inline-dec")
                .px_1()
                .rounded(px(3.))
                .text_xs()
                .text_color(tokens.text_primary)
                .cursor_pointer()
                .hover(|s| s.bg(tokens.surface_raised))
                .on_click(cx.listener(|this, _ev, _w, cx| {
                    cx.stop_propagation();
                    if let Some(pdf) = this.state.active_pdf_mut()
                        && let Some(ref mut tb) = pdf.inline_text_box
                    {
                        tb.font_size_pt = (tb.font_size_pt - 2.0).max(8.0);
                    }
                    cx.notify();
                }))
                .child("−"),
        )
        .child(
            div()
                .text_xs()
                .text_color(tokens.text_secondary)
                .child(format!("{font_size_pt:.0}pt")),
        )
        .child(
            div()
                .id("ft-inline-inc")
                .px_1()
                .rounded(px(3.))
                .text_xs()
                .text_color(tokens.text_primary)
                .cursor_pointer()
                .hover(|s| s.bg(tokens.surface_raised))
                .on_click(cx.listener(|this, _ev, _w, cx| {
                    cx.stop_propagation();
                    if let Some(pdf) = this.state.active_pdf_mut()
                        && let Some(ref mut tb) = pdf.inline_text_box
                    {
                        tb.font_size_pt = (tb.font_size_pt + 2.0).min(72.0);
                    }
                    cx.notify();
                }))
                .child("+"),
        )
        .child(
            div()
                .id("ft-inline-color")
                .size(px(12.))
                .rounded(px(6.))
                .bg(rgb(text_rgb_u32))
                .border_1()
                .border_color(tokens.border_subtle)
                .cursor_pointer()
                .tooltip(move |_w, cx| {
                    crate::components::text_tooltip("Cycle text colour", tokens, cx)
                })
                .on_click(cx.listener(|this, _ev, _w, cx| {
                    cx.stop_propagation();
                    if let Some(pdf) = this.state.active_pdf_mut()
                        && let Some(ref mut tb) = pdf.inline_text_box
                    {
                        let mut palette: Vec<[u8; 4]> = vec![FREETEXT_INK_SLATE];
                        palette.extend(ANNOTATION_COLOR_PRESETS.iter().map(|(_, c)| *c));
                        let next = palette
                            .iter()
                            .position(|c| c[..3] == tb.color_rgba[..3])
                            .map(|i| (i + 1) % palette.len())
                            .unwrap_or(0);
                        tb.color_rgba = palette[next];
                    }
                    cx.notify();
                })),
        )
        .child(
            div()
                .id("ft-inline-done")
                .px_1p5()
                .rounded(px(3.))
                .bg(tokens.accent)
                .text_xs()
                .text_color(tokens.on_accent)
                .cursor_pointer()
                .tooltip(move |_w, cx| {
                    crate::components::text_tooltip("Save text box (Ctrl+Enter)", tokens, cx)
                })
                .on_click(cx.listener(move |this, _ev, _w, cx| {
                    cx.stop_propagation();
                    if let Some(pdf) = this.state.active_pdf_mut() {
                        match pdf.commit_inline_text_box() {
                            Ok(Some(msg)) => {
                                this.state.status_notice = Some(msg.to_owned());
                                schedule_pdf_prefetches(this, tab_id, cx);
                            }
                            Err(err) => {
                                this.state.status_notice = Some(err);
                            }
                            Ok(None) => {}
                        }
                    }
                    cx.notify();
                }))
                .child("✓"),
        )
        .child(
            div()
                .id("ft-inline-cancel")
                .px_1()
                .rounded(px(3.))
                .text_xs()
                .text_color(tokens.danger)
                .cursor_pointer()
                .hover(|s| s.bg(tokens.surface_raised))
                .tooltip(move |_w, cx| {
                    crate::components::text_tooltip(
                        if annot_idx_opt.is_some() {
                            "Delete text box"
                        } else {
                            "Cancel text box"
                        },
                        tokens,
                        cx,
                    )
                })
                .on_click(cx.listener(move |this, _ev, _w, cx| {
                    cx.stop_propagation();
                    let mut deleted = false;
                    if let Some(pdf) = this.state.active_pdf_mut() {
                        if let Some(idx) = annot_idx_opt {
                            pdf.push_undo_snapshot();
                            match pdf.session.delete_annotation(page_idx, idx) {
                                Ok(updated) => {
                                    pdf.annotations = updated;
                                    pdf.record_mutation_done();
                                    pdf.invalidate_page_images(page_idx);
                                    deleted = true;
                                }
                                Err(_) => {
                                    pdf.undo_stack.pop();
                                }
                            }
                        }
                        pdf.inline_text_box = None;
                    }
                    if deleted {
                        this.state.status_notice = Some("Deleted text box (unsaved)".to_owned());
                        schedule_pdf_prefetches(this, tab_id, cx);
                    }
                    cx.notify();
                }))
                .child("×"),
        );

    let resize_handle = div()
        .id("ft-resize-handle")
        .absolute()
        .right(px(-3.))
        .bottom(px(-3.))
        .size(px(12.))
        .rounded(px(2.))
        .bg(tokens.accent)
        .border_1()
        .border_color(tokens.paper)
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .tooltip(move |_w, cx| {
            crate::components::text_tooltip("Drag to resize text box", tokens, cx)
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                cx.stop_propagation();
                if let Some(pdf) = this.state.active_pdf_mut()
                    && let Some(bounds) = pdf.page_bounds.borrow().get(&page_idx).copied()
                    && let Some(ref curr) = pdf.inline_text_box
                {
                    let bw = f32::from(bounds.size.width).max(1.0);
                    let bh = f32::from(bounds.size.height).max(1.0);
                    let mx = (f32::from(ev.position.x - bounds.origin.x) / bw).clamp(0.0, 1.0);
                    let my = (f32::from(ev.position.y - bounds.origin.y) / bh).clamp(0.0, 1.0);
                    let (pw, ph) = pdf.page_dims_pt(page_idx);
                    let start_pdf_pt = screen_norm_to_pdf_point(mx, my, pw, ph, pdf.rotation_deg);
                    pdf.drag_op = PdfDragOp::ResizeTextBox {
                        start_rect: curr.rect_pt,
                        start_pdf_pt,
                    };
                    pdf.drag_tab_id = Some(tab_id);
                    pdf.drag_page = Some(page_idx);
                    pdf.drag_moved = false;
                }
            }),
        );

    div()
        .id("ft-inline-box")
        .absolute()
        .left(px(left_px))
        .top(px(top_px))
        .w(px(box_w_px))
        .h(px(box_h_px))
        .border_1()
        .border_color(tokens.accent)
        .bg(rgba(0xffffffc8))
        .rounded(px(2.))
        .on_mouse_down(MouseButton::Left, |_ev, _w, cx| cx.stop_propagation())
        .child(micro_bar)
        .child(
            div()
                .size_full()
                .p_1p5()
                .overflow_hidden()
                .text_size(px(font_px))
                .text_color(if text_empty {
                    tokens.text_disabled
                } else {
                    rgb(text_rgb_u32)
                })
                .child(display_text),
        )
        .child(resize_handle)
        .into_any_element()
}
