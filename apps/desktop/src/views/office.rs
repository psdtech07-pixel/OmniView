//! Serene GPUI views for Office & OpenDocument files (`DOCX`, `ODT`, `RTF`, `PPTX`, `ODP`).
//!
//! - **Document formats (`DOCX`/`ODT`/`RTF`):**
//!   - **`Original` view (default for `DOCX`/`ODT`):** renders via the isolated `wordcraft-bridge`
//!     helper to a cached PDF displayed inside OmniView's PDFium viewer.
//!   - **`Simple` view (and `RTF`):** OmniView's serene theme-aware reading sheet.
//! - **Presentation formats (`PPTX`/`ODP`):**
//!   - **`PPTX` `Original` view:** renders via the isolated `deckcraft-bridge` helper to a cached
//!     PDF displayed inside OmniView's PDFium viewer.
//!   - **`ODP` & `Simple` view:** crisp 16:9 built-in slide stage with soft elevation shadow,
//!     keyboard/toolbar navigation, embedded images, and toggleable speaker notes (`ODP` Original
//!     conversion is not yet supported upstream by DeckCraft / `craft-odf`).

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    Context, FontStyle, FontWeight, IntoElement, RenderImage, ScrollHandle, StrikethroughStyle,
    StyledText, TextAlign as GpuiTextAlign, TextRun, UnderlineStyle, div, font, img, prelude::*,
    px, rgb, rgba,
};
use omniview_format_office::{
    DocBlock, OfficeContent, OfficeDocument, OfficeKind, TextAlign, TextRunData,
};

use crate::components::page_shadow;
use crate::shell::OmniViewShell;
use crate::themes::ThemeTokens;
use crate::views::media::decoded_to_render_image;
use crate::views::pdf::LoadedPdf;

/// Presentation mode for Office documents (`DOCX`/`ODT`/`RTF`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OfficeViewMode {
    /// Preserves original fonts, colours, alignment, spacing, shading, and page margins.
    #[default]
    Original,
    /// Theme-aware calm reading view inspired by GNOME Papers.
    Simple,
}

impl OfficeViewMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Original => "Original",
            Self::Simple => "Simple",
        }
    }
}

/// Runtime state of the WordCraft PDFium backend for DOCX Original view.
pub enum DocxPdfState {
    Idle,
    Loading,
    Ready(Box<LoadedPdf>),
    Failed(String),
}

/// Interactive runtime state for an open Office document or slide deck.
pub struct LoadedOffice {
    pub doc: OfficeDocument,
    pub view_mode: OfficeViewMode,
    pub docx_pdf: DocxPdfState,
    pub current_slide: usize,
    pub show_notes: bool,
    pub zoom_percent: u16,
    pub search_query: String,
    pub search_hits: Vec<(usize, String)>,
    pub active_hit: usize,
    pub doc_images: HashMap<String, Arc<RenderImage>>,
    pub slide_images: Vec<Vec<Arc<RenderImage>>>,
    pub scroll: ScrollHandle,
}

impl LoadedOffice {
    pub fn from_document(doc: OfficeDocument) -> Self {
        let mut doc_images = HashMap::new();
        let mut slide_images = Vec::new();
        match &doc.content {
            OfficeContent::Document { images, .. } => {
                for (id, frame) in images {
                    if let Some(ri) = decoded_to_render_image(frame) {
                        doc_images.insert(id.clone(), ri);
                    }
                }
            }
            OfficeContent::Presentation { slides } => {
                for s in slides {
                    let imgs: Vec<Arc<RenderImage>> = s
                        .images
                        .iter()
                        .filter_map(|f| decoded_to_render_image(f))
                        .collect();
                    slide_images.push(imgs);
                }
            }
        }
        Self {
            doc,
            view_mode: OfficeViewMode::Original,
            docx_pdf: DocxPdfState::Idle,
            current_slide: 0,
            show_notes: true,
            zoom_percent: 100,
            search_query: String::new(),
            search_hits: Vec::new(),
            active_hit: 0,
            doc_images,
            slide_images,
            scroll: ScrollHandle::new(),
        }
    }

    pub fn kind(&self) -> OfficeKind {
        self.doc.kind
    }

    /// True for Office formats rendered via WordCraft PDFium in `Original` view (`DOCX`, `ODT`).
    pub fn uses_wordcraft(&self) -> bool {
        matches!(self.doc.kind, OfficeKind::Docx | OfficeKind::Odt)
    }

    /// True for presentations rendered via DeckCraft PDFium in `Original` view (`PPTX`).
    /// Note: ODP is not yet supported by DeckCraft or `craft-odf`.
    pub fn uses_deckcraft(&self) -> bool {
        matches!(self.doc.kind, OfficeKind::Pptx)
    }

    /// True when `Original` view is backed by a PDFium-rendered helper PDF (`DOCX`, `ODT`, `PPTX`).
    pub fn uses_pdf_original_view(&self) -> bool {
        self.uses_wordcraft() || self.uses_deckcraft()
    }

    pub fn is_presentation(&self) -> bool {
        self.doc.kind.is_presentation()
    }

    pub fn slide_count(&self) -> usize {
        match &self.doc.content {
            OfficeContent::Presentation { slides } => slides.len(),
            OfficeContent::Document { .. } => 0,
        }
    }

    pub fn go_to_slide(&mut self, index: usize) {
        let max = self.slide_count().saturating_sub(1);
        self.current_slide = index.min(max);
    }

    pub fn step_slide(&mut self, delta: isize) {
        let max = self.slide_count().saturating_sub(1) as isize;
        self.current_slide = (self.current_slide as isize + delta).clamp(0, max) as usize;
    }

    pub fn zoom_in(&mut self) {
        self.zoom_percent = (self.zoom_percent + 10).min(200);
    }

    pub fn zoom_out(&mut self) {
        self.zoom_percent = self.zoom_percent.saturating_sub(10).max(60);
    }

    pub fn reset_zoom(&mut self) {
        self.zoom_percent = 100;
    }

    pub fn update_search(&mut self, query: String) {
        self.search_query = query;
        self.active_hit = 0;
        self.search_hits = self.doc.search_entries(&self.search_query);
        if self.is_presentation()
            && let Some(&(slide_idx, _)) = self.search_hits.first()
        {
            self.go_to_slide(slide_idx);
        }
    }

    pub fn next_hit(&mut self) {
        if self.search_hits.is_empty() {
            return;
        }
        self.active_hit = (self.active_hit + 1) % self.search_hits.len();
        if self.is_presentation() {
            let idx = self.search_hits[self.active_hit].0;
            self.go_to_slide(idx);
        }
    }

    pub fn prev_hit(&mut self) {
        if self.search_hits.is_empty() {
            return;
        }
        self.active_hit = if self.active_hit == 0 {
            self.search_hits.len() - 1
        } else {
            self.active_hit - 1
        };
        if self.is_presentation() {
            let idx = self.search_hits[self.active_hit].0;
            self.go_to_slide(idx);
        }
    }

    pub fn copy_text(&self) -> (String, &'static str) {
        match &self.doc.content {
            OfficeContent::Document { blocks, .. } => {
                let mut parts = Vec::new();
                for b in blocks {
                    match b {
                        DocBlock::Heading { text, .. }
                        | DocBlock::Paragraph { text, .. }
                        | DocBlock::RichParagraph { text, .. }
                        | DocBlock::ListItem { text } => parts.push(text.clone()),
                        DocBlock::Table { rows } => {
                            for r in rows {
                                parts.push(r.join("\t"));
                            }
                        }
                        DocBlock::RichTable { rows } => {
                            for r in rows {
                                let line: Vec<&str> = r.iter().map(|c| c.text.as_str()).collect();
                                parts.push(line.join("\t"));
                            }
                        }
                        DocBlock::Image { .. } | DocBlock::PageBreak => {}
                    }
                }
                (parts.join("\n\n"), "Copied document text")
            }
            OfficeContent::Presentation { slides } => {
                if let Some(s) = slides.get(self.current_slide) {
                    let mut text = s.title.clone();
                    if !s.body.is_empty() {
                        text.push('\n');
                        text.push_str(&s.body.join("\n"));
                    }
                    (text, "Copied slide text")
                } else {
                    (String::new(), "Empty slide")
                }
            }
        }
    }
}

fn rgb_u32(c: [u8; 3]) -> u32 {
    ((c[0] as u32) << 16) | ((c[1] as u32) << 8) | (c[2] as u32)
}

fn build_styled_runs(
    runs: &[TextRunData],
    fallback_rgb: u32,
    fallback_bold: bool,
) -> (String, Vec<TextRun>, f32) {
    let mut full = String::new();
    let mut out = Vec::with_capacity(runs.len());
    let mut max_pt = 11.0f32;
    for r in runs {
        if r.text.is_empty() {
            continue;
        }
        if let Some(sz) = r.style.font_size_pt {
            max_pt = max_pt.max(sz);
        }
        let fg = rgb(r.style.color_rgb.map(rgb_u32).unwrap_or(fallback_rgb));
        let bg = r.style.highlight_rgb.map(|c| rgb(rgb_u32(c)).into());
        let mut f = font(
            r.style
                .font_family
                .clone()
                .unwrap_or_else(|| ".SystemUIFont".to_owned()),
        );
        if r.style.bold || fallback_bold {
            f.weight = FontWeight::BOLD;
        }
        if r.style.italic {
            f.style = FontStyle::Italic;
        }
        let underline = r.style.underline.then(|| UnderlineStyle {
            thickness: px(1.0),
            color: Some(fg.into()),
            wavy: false,
        });
        let strikethrough = r.style.strikethrough.then(|| StrikethroughStyle {
            thickness: px(1.0),
            color: Some(fg.into()),
        });
        out.push(TextRun {
            len: r.text.len(),
            font: f,
            color: fg.into(),
            background_color: bg,
            underline,
            strikethrough,
        });
        full.push_str(&r.text);
    }
    (full, out, max_pt)
}

/// Renders either the `Original` rich-formatted page sheet, the `Simple` reading sheet,
/// or the 16:9 slide stage.
pub fn render_office_view(
    office: &LoadedOffice,
    tokens: ThemeTokens,
    _cx: &mut Context<OmniViewShell>,
) -> impl IntoElement {
    let scale = (office.zoom_percent as f32) / 100.0;
    let active_hit_idx = office.search_hits.get(office.active_hit).map(|h| h.0);

    match &office.doc.content {
        OfficeContent::Document {
            blocks,
            headers,
            footers,
            page_layout,
            ..
        } => {
            let header_text = (!headers.is_empty()).then(|| headers.join(" · "));
            let footer_text = (!footers.is_empty()).then(|| footers.join(" · "));
            let is_original = office.view_mode == OfficeViewMode::Original;

            // `Original` renders faithful white paper with exact `<w:sectPr>` page width & margins;
            // `Simple` renders OmniView's serene theme-aware reading sheet.
            let pt_to_px = 96.0 / 72.0;
            let sheet_w = if is_original {
                (page_layout.width_pt * pt_to_px * scale).clamp(480.0, 1480.0)
            } else {
                (820.0 * scale).clamp(520.0, 1280.0)
            };
            let pad_t = if is_original {
                (page_layout.margin_top_pt * pt_to_px * scale).clamp(16.0, 140.0)
            } else {
                32.0
            };
            let pad_r = if is_original {
                (page_layout.margin_right_pt * pt_to_px * scale).clamp(16.0, 140.0)
            } else {
                40.0
            };
            let pad_b = if is_original {
                (page_layout.margin_bottom_pt * pt_to_px * scale).clamp(16.0, 140.0)
            } else {
                32.0
            };
            let pad_l = if is_original {
                (page_layout.margin_left_pt * pt_to_px * scale).clamp(16.0, 140.0)
            } else {
                40.0
            };
            let sheet_bg = if is_original {
                rgb(0xFFFFFF)
            } else {
                tokens.paper
            };
            let default_ink: u32 = if is_original { 0x111827 } else { 0x000000 };
            let default_fg = if is_original {
                rgb(0x111827)
            } else {
                tokens.text_primary
            };
            let subtle_fg = if is_original {
                rgb(0x6B7280)
            } else {
                tokens.text_disabled
            };
            let border_col = if is_original {
                rgba(0x0000001F)
            } else {
                tokens.border_subtle
            };

            div()
                .relative()
                .flex_1()
                .size_full()
                .min_h(px(0.))
                .min_w(px(0.))
                .child(
                    div()
                        .id("office-doc-scroll")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&office.scroll)
                        .bg(tokens.window_background)
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .items_center()
                                .py_6()
                                .px_6()
                                .child(
                                    div()
                                        .w(px(sheet_w))
                                        .min_h(px(if is_original {
                                            (page_layout.height_pt * pt_to_px * scale).max(600.0)
                                        } else {
                                            720.0
                                        }))
                                        .rounded(px(if is_original { 3. } else { 6. }))
                                        .bg(sheet_bg)
                                        .border_1()
                                        .border_color(border_col)
                                        .shadow(page_shadow(tokens))
                                        .pt(px(pad_t))
                                        .pr(px(pad_r))
                                        .pb(px(pad_b))
                                        .pl(px(pad_l))
                                        .flex()
                                        .flex_col()
                                        .when(!is_original, |this| this.gap_3())
                                        .when_some(header_text, |this, h| {
                                            this.child(
                                                div()
                                                    .pb_2()
                                                    .mb_3()
                                                    .border_b_1()
                                                    .border_color(border_col)
                                                    .text_xs()
                                                    .text_color(subtle_fg)
                                                    .child(h),
                                            )
                                        })
                                        .when(blocks.is_empty(), |this| {
                                            this.child(div().text_sm().text_color(subtle_fg).child(
                                                "No extractable text content in this document.",
                                            ))
                                        })
                                        .children(blocks.iter().enumerate().map(|(idx, block)| {
                                            let is_hit = active_hit_idx == Some(idx);
                                            render_doc_block(
                                                block,
                                                is_original,
                                                is_hit,
                                                scale,
                                                default_ink,
                                                default_fg,
                                                subtle_fg,
                                                border_col,
                                                tokens,
                                                &office.doc_images,
                                            )
                                        }))
                                        .when_some(footer_text, |this, f| {
                                            this.child(
                                                div()
                                                    .pt_2()
                                                    .mt_6()
                                                    .border_t_1()
                                                    .border_color(border_col)
                                                    .text_xs()
                                                    .text_color(subtle_fg)
                                                    .child(f),
                                            )
                                        }),
                                ),
                        ),
                )
                .child(crate::components::scrollbar::vertical_scrollbar(
                    "office-doc-scrollbar",
                    &office.scroll,
                    tokens,
                ))
                .into_any_element()
        }
        OfficeContent::Presentation { slides } => {
            let Some(slide) = slides.get(office.current_slide) else {
                return div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(tokens.text_disabled)
                    .child("Empty presentation")
                    .into_any_element();
            };
            let sw = (880.0 * scale).clamp(480.0, 1400.0);
            let sh = sw * 9.0 / 16.0;
            let imgs = office
                .slide_images
                .get(office.current_slide)
                .cloned()
                .unwrap_or_default();

            div()
                .relative()
                .flex_1()
                .size_full()
                .min_h(px(0.))
                .min_w(px(0.))
                .child(
                    div()
                        .id("office-slide-scroll")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&office.scroll)
                        .bg(tokens.window_background)
                        .child(
                            div()
                                .w_full()
                                .min_h_full()
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .p_6()
                                .gap_4()
                                .child(
                                    div()
                                        .w(px(sw))
                                        .min_h(px(sh))
                                        .rounded(px(8.))
                                        .bg(tokens.paper)
                                        .border_1()
                                        .border_color(tokens.border_subtle)
                                        .shadow(page_shadow(tokens))
                                        .p_10()
                                        .flex()
                                        .flex_col()
                                        .gap_4()
                                        .child(
                                            div()
                                                .flex()
                                                .items_start()
                                                .justify_between()
                                                .gap_4()
                                                .border_b_1()
                                                .border_color(tokens.border_subtle)
                                                .pb_3()
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .text_size(px(26.0 * scale))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(tokens.text_primary)
                                                        .child(slide.title.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(tokens.text_disabled)
                                                        .child(format!(
                                                            "{} / {}",
                                                            slide.number,
                                                            slides.len()
                                                        )),
                                                ),
                                        )
                                        .children(slide.body.iter().map(|line| {
                                            div()
                                                .flex()
                                                .gap_2p5()
                                                .text_size(px(16.0 * scale))
                                                .line_height(px(24.0 * scale))
                                                .text_color(tokens.text_primary)
                                                .child(div().text_color(tokens.accent).child("•"))
                                                .child(div().flex_1().child(line.clone()))
                                        }))
                                        .when(!imgs.is_empty(), |this| {
                                            this.child(
                                                div().flex().flex_wrap().gap_3().pt_2().children(
                                                    imgs.into_iter().map(|ri| {
                                                        img(ri)
                                                            .max_w(px(360.0 * scale))
                                                            .max_h(px(240.0 * scale))
                                                            .object_fit(gpui::ObjectFit::Contain)
                                                    }),
                                                ),
                                            )
                                        }),
                                )
                                .when(office.show_notes, |this| {
                                    if let Some(ref notes) = slide.notes {
                                        this.child(
                                            div()
                                                .w(px(sw))
                                                .rounded(px(6.))
                                                .bg(tokens.surface)
                                                .border_1()
                                                .border_color(tokens.border_subtle)
                                                .px_4()
                                                .py_3()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(tokens.text_secondary)
                                                        .child("Speaker Notes"),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(tokens.text_primary)
                                                        .child(notes.clone()),
                                                ),
                                        )
                                    } else {
                                        this
                                    }
                                }),
                        ),
                )
                .child(crate::components::scrollbar::vertical_scrollbar(
                    "office-slide-scrollbar",
                    &office.scroll,
                    tokens,
                ))
                .into_any_element()
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_doc_block(
    block: &DocBlock,
    is_original: bool,
    is_hit: bool,
    scale: f32,
    default_ink: u32,
    default_fg: gpui::Rgba,
    subtle_fg: gpui::Rgba,
    border_col: gpui::Rgba,
    tokens: ThemeTokens,
    images: &HashMap<String, Arc<RenderImage>>,
) -> gpui::AnyElement {
    let pt_to_px = 96.0 / 72.0;
    match block {
        DocBlock::PageBreak => div()
            .my_5()
            .w_full()
            .h(px(1.))
            .border_b_1()
            .border_color(border_col)
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .px_2()
                    .text_xs()
                    .text_color(subtle_fg)
                    .child("— page break —"),
            )
            .into_any_element(),
        DocBlock::RichParagraph { text, style, runs } if is_original => {
            let (full, styled_runs, max_pt) =
                build_styled_runs(runs, default_ink, style.heading_level.is_some());
            let font_px = match style.heading_level {
                Some(1) => max_pt.max(20.0) * pt_to_px * scale,
                Some(2) => max_pt.max(15.0) * pt_to_px * scale,
                Some(3) => max_pt.max(13.0) * pt_to_px * scale,
                _ => max_pt * pt_to_px * scale,
            };
            let line_h = font_px * style.line_spacing.clamp(1.1, 2.4);
            let align = match style.align {
                TextAlign::Left => GpuiTextAlign::Left,
                TextAlign::Center => GpuiTextAlign::Center,
                TextAlign::Right => GpuiTextAlign::Right,
                TextAlign::Justify => GpuiTextAlign::Left,
            };
            let content = if styled_runs.is_empty() {
                div().child(text.clone()).into_any_element()
            } else {
                StyledText::new(full)
                    .with_runs(styled_runs)
                    .into_any_element()
            };
            let row = div()
                .w_full()
                .pt(px(style.space_before_pt * pt_to_px * scale))
                .pb(px(style.space_after_pt * pt_to_px * scale))
                .pl(px(style.indent_left_pt * pt_to_px * scale))
                .when_some(style.shading_rgb, |this, shd| {
                    this.bg(rgb(rgb_u32(shd))).px_2()
                })
                .when(is_hit, |this| this.bg(tokens.accent_soft))
                .text_size(px(font_px))
                .line_height(px(line_h))
                .text_align(align)
                .text_color(default_fg);

            if style.is_list {
                row.flex()
                    .gap_2()
                    .pl(px((style.indent_left_pt + 14.0) * pt_to_px * scale))
                    .child(div().flex_none().child("•"))
                    .child(div().flex_1().min_w(px(0.)).child(content))
                    .into_any_element()
            } else {
                row.child(content).into_any_element()
            }
        }
        DocBlock::RichParagraph { text, style, .. } => {
            // Simple Papers-style reading view (ignores original fonts/colours/shading).
            if let Some(level) = style.heading_level {
                let sz = match level {
                    1 => 24.0 * scale,
                    2 => 19.0 * scale,
                    3 => 16.0 * scale,
                    _ => 14.5 * scale,
                };
                div()
                    .pt_2()
                    .rounded(px(4.))
                    .when(is_hit, |this| this.bg(tokens.accent_soft))
                    .text_size(px(sz))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens.text_primary)
                    .child(text.clone())
                    .into_any_element()
            } else if style.is_list {
                div()
                    .pl_5()
                    .rounded(px(4.))
                    .when(is_hit, |this| this.bg(tokens.accent_soft))
                    .flex()
                    .gap_2()
                    .text_size(px(14.0 * scale))
                    .line_height(px(22.0 * scale))
                    .text_color(tokens.text_primary)
                    .child(div().text_color(tokens.accent).child("•"))
                    .child(div().flex_1().child(text.clone()))
                    .into_any_element()
            } else {
                div()
                    .rounded(px(4.))
                    .when(is_hit, |this| this.bg(tokens.accent_soft))
                    .text_size(px(14.5 * scale))
                    .line_height(px(23.0 * scale))
                    .text_color(tokens.text_primary)
                    .child(text.clone())
                    .into_any_element()
            }
        }
        DocBlock::RichTable { rows } => div()
            .my_2()
            .rounded(px(if is_original { 2. } else { 6. }))
            .border_1()
            .border_color(border_col)
            .overflow_hidden()
            .flex()
            .flex_col()
            .children(rows.iter().enumerate().map(|(ri, row)| {
                div()
                    .flex()
                    .w_full()
                    .when(ri > 0, |this| this.border_t_1().border_color(border_col))
                    .children(row.iter().enumerate().map(|(ci, cell)| {
                        let bg = if is_original {
                            cell.shading_rgb.map(|c| rgb(rgb_u32(c)))
                        } else if ri == 0 {
                            Some(tokens.surface_sunken)
                        } else if ri % 2 == 1 {
                            Some(tokens.paper)
                        } else {
                            Some(tokens.surface)
                        };
                        let content = if is_original && !cell.runs.is_empty() {
                            let (full, styled_runs, _) =
                                build_styled_runs(&cell.runs, default_ink, false);
                            if styled_runs.is_empty() {
                                div().child(cell.text.clone()).into_any_element()
                            } else {
                                StyledText::new(full)
                                    .with_runs(styled_runs)
                                    .into_any_element()
                            }
                        } else {
                            div().child(cell.text.clone()).into_any_element()
                        };
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .px_2p5()
                            .py_1p5()
                            .when_some(bg, |this, c| this.bg(c))
                            .when(ci > 0, |this| this.border_l_1().border_color(border_col))
                            .text_xs()
                            .font_weight(if !is_original && ri == 0 {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(default_fg)
                            .child(content)
                    }))
            }))
            .into_any_element(),
        DocBlock::Heading { level, text } => {
            let sz = match level {
                1 => 24.0 * scale,
                2 => 19.0 * scale,
                3 => 16.0 * scale,
                _ => 14.5 * scale,
            };
            div()
                .pt_2()
                .rounded(px(4.))
                .when(is_hit, |this| this.bg(tokens.accent_soft))
                .text_size(px(sz))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(default_fg)
                .child(text.clone())
                .into_any_element()
        }
        DocBlock::Paragraph { text, bold, .. } => div()
            .rounded(px(4.))
            .when(is_hit, |this| this.bg(tokens.accent_soft))
            .text_size(px(14.5 * scale))
            .line_height(px(23.0 * scale))
            .font_weight(if *bold {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .text_color(default_fg)
            .child(text.clone())
            .into_any_element(),
        DocBlock::ListItem { text } => div()
            .pl_5()
            .rounded(px(4.))
            .when(is_hit, |this| this.bg(tokens.accent_soft))
            .flex()
            .gap_2()
            .text_size(px(14.0 * scale))
            .line_height(px(22.0 * scale))
            .text_color(default_fg)
            .child(
                div()
                    .text_color(if is_original {
                        default_fg
                    } else {
                        tokens.accent
                    })
                    .child("•"),
            )
            .child(div().flex_1().child(text.clone()))
            .into_any_element(),
        DocBlock::Table { rows } => div()
            .my_2()
            .rounded(px(6.))
            .border_1()
            .border_color(border_col)
            .overflow_hidden()
            .flex()
            .flex_col()
            .children(rows.iter().enumerate().map(|(ri, row)| {
                div()
                    .flex()
                    .w_full()
                    .when(ri > 0, |this| this.border_t_1().border_color(border_col))
                    .children(row.iter().enumerate().map(|(ci, cell)| {
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .px_2p5()
                            .py_1p5()
                            .when(ci > 0, |this| this.border_l_1().border_color(border_col))
                            .text_xs()
                            .font_weight(if ri == 0 {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(default_fg)
                            .child(cell.clone())
                    }))
            }))
            .into_any_element(),
        DocBlock::Image { id } => match images.get(id) {
            Some(ri) => div()
                .my_2()
                .flex()
                .justify_center()
                .child(
                    img(Arc::clone(ri))
                        .max_w(px(680.0 * scale))
                        .max_h(px(480.0 * scale))
                        .object_fit(gpui::ObjectFit::Contain),
                )
                .into_any_element(),
            None => div().into_any_element(),
        },
    }
}
