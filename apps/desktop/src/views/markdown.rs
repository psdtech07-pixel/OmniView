//! Native offline GPUI Markdown viewer with character-level selection, clickable links,
//! smooth scrolling, zoom, syntax highlighting, and synchronized split view.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    App, ClipboardItem, Context, Font, FontStyle, FontWeight, IntoElement, ScrollDelta,
    ScrollEvent, ScrollHandle, StrikethroughStyle, TextRun, UnderlineStyle, Window, div, font, img,
    prelude::*, px, rgb,
};
use omniview_document_editor::TextEditor;
use omniview_document_model::{OpenedDocument, OutlineItem, SearchMatch};
use omniview_document_security::{UriPolicy, resolve_safe_local_relative};
use omniview_format_markdown::{
    HighlightSpan, ImageRef, InlineSpan, ListItem, MarkdownBlock, MarkdownDocument, highlight_code,
    parse_markdown,
};

use crate::components::selectable_text::{LinkRange, SelectableText, TextSelectionState};
use crate::components::{ghost_button, page_shadow, with_caret};
use crate::shell::OmniViewShell;
use crate::themes::ThemeTokens;

pub const MIN_ZOOM_PERCENT: u16 = 50;
pub const MAX_ZOOM_PERCENT: u16 = 250;
pub const ZOOM_STEP_PERCENT: u16 = 10;

/// Reading layout mode for Markdown documents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MarkdownViewMode {
    #[default]
    Rendered,
    Split,
    Source,
}

impl MarkdownViewMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Rendered => "Read",
            Self::Split => "Split",
            Self::Source => "Source",
        }
    }
}

/// Reading-width preset for rendered Markdown content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReadingWidth {
    #[default]
    Readable,
    Wide,
}

impl ReadingWidth {
    pub fn toggle(self) -> Self {
        match self {
            Self::Readable => Self::Wide,
            Self::Wide => Self::Readable,
        }
    }

    pub const fn max_px(self) -> f32 {
        match self {
            Self::Readable => 740.0,
            Self::Wide => 1140.0,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Readable => "Normal",
            Self::Wide => "Wide",
        }
    }
}

/// Send-safe result produced on a background worker thread (no GPUI handles).
pub struct PreparedMarkdown {
    pub doc: Arc<MarkdownDocument>,
    pub outline: Vec<OutlineItem>,
    pub dark: bool,
    pub highlighted_source: Vec<Vec<HighlightSpan>>,
    pub highlighted_blocks: HashMap<usize, Vec<Vec<HighlightSpan>>>,
}

impl PreparedMarkdown {
    pub fn build(doc: MarkdownDocument, dark: bool) -> Self {
        let outline = doc.outline();
        let doc = Arc::new(doc);
        let highlighted_source = highlight_code(&doc.raw_source, Some("md"), dark);
        let highlighted_blocks = build_code_highlights(&doc.parsed.blocks, dark);
        Self {
            doc,
            outline,
            dark,
            highlighted_source,
            highlighted_blocks,
        }
    }
}

/// Loaded Markdown document state with cached syntax highlights, zoom, and char-level selection.
pub struct LoadedMarkdown {
    pub doc: Arc<MarkdownDocument>,
    pub outline: Vec<OutlineItem>,
    pub mode: MarkdownViewMode,
    pub reading_width: ReadingWidth,
    pub zoom_percent: u16,
    pub cached_dark: bool,
    pub highlighted_source: Vec<Vec<HighlightSpan>>,
    pub highlighted_blocks: HashMap<usize, Vec<Vec<HighlightSpan>>>,
    pub search_query: String,
    pub search_matches: Vec<SearchMatch>,
    pub active_match: usize,
    pub selection: TextSelectionState,
    pub editor: TextEditor,
    pub editing: bool,
    pub source_base_dir: Option<PathBuf>,
    pub rendered_scroll: ScrollHandle,
    pub source_scroll: ScrollHandle,
}

impl LoadedMarkdown {
    pub fn from_prepared(
        prepared: PreparedMarkdown,
        source_path: PathBuf,
        source_base_dir: Option<PathBuf>,
    ) -> Self {
        let editor = TextEditor::new(prepared.doc.raw_source.clone(), Some(source_path), false);
        Self {
            doc: prepared.doc,
            outline: prepared.outline,
            mode: MarkdownViewMode::Rendered,
            reading_width: ReadingWidth::Readable,
            zoom_percent: 100,
            cached_dark: prepared.dark,
            highlighted_source: prepared.highlighted_source,
            highlighted_blocks: prepared.highlighted_blocks,
            search_query: String::new(),
            search_matches: Vec::new(),
            active_match: 0,
            selection: TextSelectionState::new(),
            editor,
            editing: false,
            source_base_dir,
            rendered_scroll: ScrollHandle::new(),
            source_scroll: ScrollHandle::new(),
        }
    }

    /// Re-parses the Markdown AST and highlights after a live source edit.
    pub fn refresh_after_edit(&mut self, dark: bool) {
        let text = self.editor.text().to_owned();
        let parsed = parse_markdown(&text, self.source_base_dir.as_deref());
        let mut metadata = self.doc.metadata.clone();
        metadata.byte_len = Some(text.len() as u64);
        metadata.page_count = Some(parsed.line_count);
        let new_doc = MarkdownDocument {
            raw_source: text.clone(),
            parsed,
            metadata,
        };
        self.outline = new_doc.outline();
        self.cached_dark = dark;
        self.highlighted_source = highlight_code(&text, Some("md"), dark);
        self.highlighted_blocks = build_code_highlights(&new_doc.parsed.blocks, dark);
        self.doc = Arc::new(new_doc);
        if !self.search_query.is_empty() {
            self.search_matches = self.doc.search(&self.search_query).unwrap_or_default();
        }
    }

    /// Copies the exact selected character slice if non-empty, otherwise full document source.
    pub fn copy_text(&self) -> (String, &'static str) {
        if let Some(selected) = self.selection.selected_text() {
            return (selected, "Copied selection");
        }
        (self.doc.raw_source.clone(), "Copied document")
    }

    pub fn jump_to_anchor(&self, anchor: &str) -> bool {
        let needle = anchor.trim_start_matches('#');
        if let Some(item) = self
            .outline
            .iter()
            .find(|item| item.anchor.as_deref() == Some(needle))
        {
            let line = item.page_index.unwrap_or(0) + 1;
            self.jump_to_source_line(line);
            return true;
        }
        false
    }

    pub fn zoom_scale(&self) -> f32 {
        f32::from(self.zoom_percent) / 100.0
    }

    pub fn zoom_in(&mut self) {
        self.zoom_percent = (self.zoom_percent + ZOOM_STEP_PERCENT).min(MAX_ZOOM_PERCENT);
    }

    pub fn zoom_out(&mut self) {
        self.zoom_percent = self
            .zoom_percent
            .saturating_sub(ZOOM_STEP_PERCENT)
            .max(MIN_ZOOM_PERCENT);
    }

    pub fn reset_zoom(&mut self) {
        self.zoom_percent = 100;
    }

    pub fn ensure_highlights_for(&mut self, dark: bool) {
        if self.cached_dark == dark {
            return;
        }
        self.cached_dark = dark;
        self.highlighted_source = highlight_code(&self.doc.raw_source, Some("md"), dark);
        self.highlighted_blocks = build_code_highlights(&self.doc.parsed.blocks, dark);
    }

    pub fn update_search(&mut self, query: String) {
        self.search_query = query;
        self.active_match = 0;
        self.search_matches = self.doc.search(&self.search_query).unwrap_or_default();
    }

    pub fn jump_to_source_line(&self, line_1_based: usize) {
        let zoom = self.zoom_scale();
        let approx_y = line_1_based.saturating_sub(1) as f32 * 21.0 * zoom;
        self.source_scroll
            .set_offset(gpui::point(px(0.), px(-approx_y)));
        let block_idx = self
            .doc
            .parsed
            .blocks
            .iter()
            .position(|b| b.source_line() >= line_1_based)
            .unwrap_or(0);
        let approx_render_y = block_idx as f32 * 52.0 * zoom;
        self.rendered_scroll
            .set_offset(gpui::point(px(0.), px(-approx_render_y)));
    }
}

fn build_code_highlights(
    blocks: &[MarkdownBlock],
    dark: bool,
) -> HashMap<usize, Vec<Vec<HighlightSpan>>> {
    let mut map = HashMap::new();
    collect_code_highlights(blocks, dark, &mut map);
    map
}

fn collect_code_highlights(
    blocks: &[MarkdownBlock],
    dark: bool,
    map: &mut HashMap<usize, Vec<Vec<HighlightSpan>>>,
) {
    for block in blocks {
        match block {
            MarkdownBlock::CodeBlock {
                language,
                code,
                source_line,
            } => {
                map.insert(
                    *source_line,
                    highlight_code(code, language.as_deref(), dark),
                );
            }
            MarkdownBlock::BlockQuote { blocks: inner, .. } => {
                collect_code_highlights(inner, dark, map);
            }
            MarkdownBlock::List { items, .. } => {
                for item in items {
                    collect_code_highlights(&item.children, dark, map);
                }
            }
            _ => {}
        }
    }
}

/// Renders the Markdown viewer pane (`Rendered`, `Source`, or synchronized `Split`).
pub fn render_markdown_view(
    md: &LoadedMarkdown,
    tokens: ThemeTokens,
    cx: &mut Context<OmniViewShell>,
) -> impl IntoElement + use<> {
    let max_width = md.reading_width.max_px() * md.zoom_scale().max(1.0);
    let zoom = md.zoom_scale();
    let needle = md.search_query.trim().to_ascii_lowercase();

    let body = match md.mode {
        MarkdownViewMode::Rendered => div()
            .flex_1()
            .h_full()
            .min_h(px(0.))
            .min_w(px(0.))
            .overflow_hidden()
            .bg(tokens.window_background)
            .child(render_rendered_pane(
                md, tokens, max_width, zoom, &needle, cx,
            ))
            .into_any_element(),
        MarkdownViewMode::Source => div()
            .flex_1()
            .h_full()
            .min_h(px(0.))
            .min_w(px(0.))
            .overflow_hidden()
            .bg(tokens.surface_sunken)
            .child(render_source_pane(md, tokens, zoom, &needle))
            .into_any_element(),
        MarkdownViewMode::Split => div()
            .flex()
            .flex_1()
            .h_full()
            .min_h(px(0.))
            .min_w(px(0.))
            .overflow_hidden()
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .min_h(px(0.))
                    .min_w(px(0.))
                    .overflow_hidden()
                    .bg(tokens.surface_sunken)
                    .border_r_1()
                    .border_color(tokens.border_subtle)
                    .child(render_source_pane(md, tokens, zoom, &needle)),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .min_h(px(0.))
                    .min_w(px(0.))
                    .overflow_hidden()
                    .bg(tokens.window_background)
                    .child(render_rendered_pane(
                        md, tokens, max_width, zoom, &needle, cx,
                    )),
            )
            .into_any_element(),
    };

    div()
        .id("md-view-container")
        .flex()
        .flex_1()
        .w_full()
        .h_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .overflow_hidden()
        .on_scroll(cx.listener(|this, event: &ScrollEvent, _w, cx| {
            if !event.modifiers.control {
                return;
            }
            let dy = match event.delta {
                ScrollDelta::Lines(pt) => pt.y,
                ScrollDelta::Pixels(pt) => f32::from(pt.y),
            };
            if dy > 0.0 {
                if let Some(md) = this.state.active_markdown_mut() {
                    md.zoom_in();
                }
                cx.notify();
            } else if dy < 0.0 {
                if let Some(md) = this.state.active_markdown_mut() {
                    md.zoom_out();
                }
                cx.notify();
            }
        }))
        .child(body)
}

fn render_rendered_pane(
    md: &LoadedMarkdown,
    tokens: ThemeTokens,
    max_width: f32,
    zoom: f32,
    needle: &str,
    cx: &mut Context<OmniViewShell>,
) -> impl IntoElement + use<> {
    let blocks = &md.doc.parsed.blocks;
    let mut rendered_blocks: Vec<gpui::AnyElement> = Vec::with_capacity(blocks.len());
    let sel = &md.selection;

    let mut i = 0usize;
    while i < blocks.len() {
        if let MarkdownBlock::Image(img_ref) = &blocks[i]
            && img_ref.policy != UriPolicy::LocalRelative
        {
            let mut pills = Vec::new();
            while i < blocks.len() {
                if let MarkdownBlock::Image(next_img) = &blocks[i]
                    && next_img.policy != UriPolicy::LocalRelative
                {
                    pills.push(next_img);
                    i += 1;
                } else {
                    break;
                }
            }
            rendered_blocks.push(render_offline_image_group(&pills, tokens, zoom));
            continue;
        }

        rendered_blocks.push(render_block(
            i + 1,
            &blocks[i],
            &md.highlighted_blocks,
            sel,
            tokens,
            zoom,
            needle,
            cx,
        ));
        i += 1;
    }

    let word_count = md.doc.raw_source.split_whitespace().count();
    let line_count = md
        .doc
        .metadata
        .page_count
        .unwrap_or_else(|| md.doc.raw_source.bytes().filter(|&b| b == b'\n').count() + 1);

    div()
        .relative()
        .size_full()
        .child(
            div()
                .id("md-rendered-scroll")
                .size_full()
                .bg(tokens.window_background)
                .overflow_y_scroll()
                .track_scroll(&md.rendered_scroll)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .px_8()
                        .py_8()
                        .child(
                            // Crisp elevated paper sheet resting on the warm desk surface.
                            div()
                                .flex_none()
                                .flex()
                                .flex_col()
                                .w_full()
                                .max_w(px(max_width + 96.0))
                                .min_w(px(0.))
                                .px_12()
                                .py_10()
                                .rounded(px(8.))
                                .bg(tokens.paper)
                                .border_1()
                                .border_color(tokens.border_subtle)
                                .shadow(page_shadow(tokens))
                                .gap_4()
                                .children(rendered_blocks)
                                .child(
                                    div()
                                        .flex_none()
                                        .mt_6()
                                        .pt_4()
                                        .border_t_1()
                                        .border_color(tokens.border_subtle)
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .text_xs()
                                        .text_color(tokens.text_disabled)
                                        .child("End of document")
                                        .child(format!("{word_count} words · {line_count} lines")),
                                ),
                        ),
                ),
        )
        .child(crate::components::scrollbar::vertical_scrollbar(
            "md-rendered-scrollbar",
            &md.rendered_scroll,
            tokens,
        ))
}

fn render_offline_image_group(
    images: &[&ImageRef],
    tokens: ThemeTokens,
    zoom: f32,
) -> gpui::AnyElement {
    div()
        .flex_none()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_1p5()
        .py_1()
        .children(images.iter().map(|image| {
            let label = if image.alt.trim().is_empty() {
                "Remote image"
            } else {
                image.alt.trim()
            };
            let prefix = match image.policy {
                UriPolicy::RemoteBlocked => "⊘",
                UriPolicy::UnsafeSchemeBlocked => "⚠",
                _ => "◇",
            };
            div()
                .flex_none()
                .px_2()
                .py_0p5()
                .rounded(px(999.))
                .bg(tokens.surface)
                .border_1()
                .border_color(tokens.border_subtle)
                .text_size(px(11.0 * zoom))
                .text_color(tokens.text_disabled)
                .child(format!("{prefix} {label}"))
        }))
        .into_any_element()
}

fn render_source_pane(
    md: &LoadedMarkdown,
    tokens: ThemeTokens,
    zoom: f32,
    needle: &str,
) -> impl IntoElement + use<> {
    let raw_lines: Vec<&str> = md.doc.raw_source.split('\n').collect();
    let font_px = 12.5 * zoom;
    let line_h = font_px * 1.55;
    let sel = &md.selection;
    let caret = md.editing.then(|| md.editor.cursor_line_col());

    div()
        .relative()
        .size_full()
        .child(
            div()
                .id("md-source-scroll")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&md.source_scroll)
                .child(div().w_full().flex().flex_col().p_4().gap_0p5().children(
                    raw_lines.into_iter().enumerate().map(|(idx, raw_line)| {
                        let line_no = idx + 1;
                        let is_match =
                            !needle.is_empty() && raw_line.to_ascii_lowercase().contains(needle);
                        let spans = md.highlighted_source.get(idx);
                        let (text, runs) = if let Some((cl, cc)) = caret
                            && cl == line_no
                        {
                            let with_c = with_caret(raw_line, cc);
                            let len = with_c.len();
                            (
                                with_c,
                                vec![gpui::TextRun {
                                    len,
                                    font: mono_font(),
                                    color: tokens.text_primary.into(),
                                    background_color: None,
                                    underline: None,
                                    strikethrough: None,
                                }],
                            )
                        } else {
                            build_highlight_runs(
                                raw_line,
                                spans,
                                mono_font(),
                                tokens.text_primary.into(),
                            )
                        };

                        div()
                            .flex_none()
                            .w_full()
                            .min_w(px(0.))
                            .flex()
                            .items_start()
                            .gap_3()
                            .px_2()
                            .py_0p5()
                            .rounded(px(3.))
                            .when(is_match, |this| this.bg(tokens.selection))
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(36.0 * zoom.max(1.0)))
                                    .text_size(px(11.5 * zoom))
                                    .text_color(tokens.text_disabled)
                                    .child(format!("{line_no:>4}")),
                            )
                            .child(div().flex_1().min_w(px(0.)).child(SelectableText::new(
                                900_000 + idx,
                                text,
                                runs,
                                px(font_px),
                                px(line_h),
                                tokens.selection.into(),
                                sel.clone(),
                            )))
                    }),
                )),
        )
        .child(crate::components::scrollbar::vertical_scrollbar(
            "md-source-scrollbar",
            &md.source_scroll,
            tokens,
        ))
}

#[allow(clippy::too_many_arguments)]
fn render_block(
    block_id: usize,
    block: &MarkdownBlock,
    highlights: &HashMap<usize, Vec<Vec<HighlightSpan>>>,
    selection: &TextSelectionState,
    tokens: ThemeTokens,
    zoom: f32,
    needle: &str,
    cx: &mut Context<OmniViewShell>,
) -> gpui::AnyElement {
    match block {
        MarkdownBlock::Heading { level, text, .. } => {
            let is_hit = !needle.is_empty() && text.to_ascii_lowercase().contains(needle);
            let font_size = match level {
                1 => 28.0 * zoom,
                2 => 21.0 * zoom,
                3 => 17.0 * zoom,
                _ => 14.5 * zoom,
            };
            let mut hfont = ui_font();
            hfont.weight = FontWeight::BOLD;
            let runs = vec![TextRun {
                len: text.len(),
                font: hfont,
                color: tokens.text_primary.into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            }];
            div()
                .flex_none()
                .w_full()
                .min_w(px(0.))
                .when(is_hit, |this| this.bg(tokens.selection).rounded(px(4.)))
                .when(*level == 1, |this| {
                    this.pb_3()
                        .mb_1()
                        .border_b_1()
                        .border_color(tokens.border_subtle)
                })
                .when(*level == 2, |this| {
                    this.pt_5()
                        .pb_1p5()
                        .border_b_1()
                        .border_color(tokens.border_subtle)
                })
                .when(*level >= 3, |this| this.pt_3())
                .child(SelectableText::new(
                    block_id,
                    text.clone(),
                    runs,
                    px(font_size),
                    px(font_size * 1.32),
                    tokens.selection.into(),
                    selection.clone(),
                ))
                .into_any_element()
        }
        MarkdownBlock::Paragraph { spans, .. } => {
            let is_hit = !needle.is_empty()
                && spans
                    .iter()
                    .any(|s| s.plain_text().to_ascii_lowercase().contains(needle));
            let el = selectable_inlines(block_id, spans, tokens, zoom, selection.clone(), cx);
            div()
                .flex_none()
                .w_full()
                .min_w(px(0.))
                .when(is_hit, |this| this.bg(tokens.selection).rounded(px(4.)))
                .child(el)
                .into_any_element()
        }
        MarkdownBlock::CodeBlock {
            language,
            code,
            source_line,
        } => {
            let code_copy = code.clone();
            let lang_label = language.clone().unwrap_or_else(|| "text".to_owned());
            let hl_lines = highlights.get(source_line);
            let code_px = 12.5 * zoom;
            let (full_text, runs) =
                build_multiline_highlight_runs(code, hl_lines, tokens.text_primary.into());

            div()
                .flex_none()
                .w_full()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .rounded(px(8.))
                .bg(tokens.surface_sunken)
                .border_1()
                .border_color(tokens.border_subtle)
                .overflow_hidden()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px_3()
                        .py_1()
                        .bg(tokens.surface)
                        .border_b_1()
                        .border_color(tokens.border_subtle)
                        .child(
                            div()
                                .text_xs()
                                .text_color(tokens.text_disabled)
                                .child(lang_label),
                        )
                        .child(ghost_button(
                            ("copy-code", block_id),
                            "Copy",
                            tokens,
                            false,
                            cx.listener(move |this, _ev, _w, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(code_copy.clone()));
                                this.state.status_notice = Some("Copied code block".to_owned());
                                cx.notify();
                            }),
                        )),
                )
                .child(
                    div()
                        .p_3()
                        .w_full()
                        .min_w(px(0.))
                        .child(SelectableText::new(
                            block_id,
                            full_text,
                            runs,
                            px(code_px),
                            px(code_px * 1.55),
                            tokens.selection.into(),
                            selection.clone(),
                        )),
                )
                .into_any_element()
        }
        MarkdownBlock::BlockQuote { blocks, .. } => {
            let mut inner_els = Vec::with_capacity(blocks.len());
            for (i, inner) in blocks.iter().enumerate() {
                inner_els.push(render_block(
                    block_id * 100 + i + 1,
                    inner,
                    highlights,
                    selection,
                    tokens,
                    zoom,
                    needle,
                    cx,
                ));
            }
            div()
                .flex_none()
                .w_full()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap_2()
                .pl_4()
                .pr_3()
                .py_2()
                .rounded_r(px(5.))
                .bg(tokens.surface_sunken)
                .border_l_2()
                .border_color(tokens.accent)
                .children(inner_els)
                .into_any_element()
        }
        MarkdownBlock::List {
            ordered,
            start,
            items,
            ..
        } => {
            let mut item_els = Vec::with_capacity(items.len());
            for (i, item) in items.iter().enumerate() {
                item_els.push(render_list_item(
                    block_id * 100 + i + 1,
                    item,
                    *ordered,
                    *start + i as u64,
                    highlights,
                    selection,
                    tokens,
                    zoom,
                    needle,
                    cx,
                ));
            }
            div()
                .flex_none()
                .w_full()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap_1p5()
                .pl_1()
                .children(item_els)
                .into_any_element()
        }
        MarkdownBlock::Table { headers, rows, .. } => div()
            .flex_none()
            .w_full()
            .min_w(px(0.))
            .flex()
            .flex_col()
            .rounded(px(6.))
            .border_1()
            .border_color(tokens.border_subtle)
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .w_full()
                    .bg(tokens.surface_raised)
                    .border_b_1()
                    .border_color(tokens.border_subtle)
                    .children(headers.iter().enumerate().map(|(c_idx, cell)| {
                        let text = cell_plain_text(cell);
                        let mut f = ui_font();
                        f.weight = FontWeight::BOLD;
                        let runs = vec![TextRun {
                            len: text.len(),
                            font: f,
                            color: tokens.text_primary.into(),
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        }];
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .px_3()
                            .py_2()
                            .child(SelectableText::new(
                                block_id * 10_000 + c_idx,
                                text,
                                runs,
                                px(12.5 * zoom),
                                px(12.5 * zoom * 1.45),
                                tokens.selection.into(),
                                selection.clone(),
                            ))
                    })),
            )
            .children(rows.iter().enumerate().map(|(r_idx, row)| {
                div()
                    .flex()
                    .w_full()
                    .bg(if r_idx % 2 == 0 {
                        tokens.paper
                    } else {
                        tokens.surface_sunken
                    })
                    .when(r_idx + 1 < rows.len(), |this| {
                        this.border_b_1().border_color(tokens.border_subtle)
                    })
                    .children(row.iter().enumerate().map(|(c_idx, cell)| {
                        let text = cell_plain_text(cell);
                        let runs = vec![TextRun {
                            len: text.len(),
                            font: ui_font(),
                            color: tokens.text_secondary.into(),
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        }];
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .px_3()
                            .py_1p5()
                            .child(SelectableText::new(
                                block_id * 10_000 + (r_idx + 1) * 100 + c_idx,
                                text,
                                runs,
                                px(12.5 * zoom),
                                px(12.5 * zoom * 1.45),
                                tokens.selection.into(),
                                selection.clone(),
                            ))
                    }))
            }))
            .into_any_element(),
        MarkdownBlock::Image(image) => match (image.policy, &image.resolved_local) {
            (UriPolicy::LocalRelative, Some(path)) => div()
                .flex_none()
                .w_full()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    img(path.clone())
                        .max_w_full()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(tokens.border_subtle),
                )
                .when(!image.alt.is_empty(), |this| {
                    this.child(
                        div()
                            .text_xs()
                            .text_color(tokens.text_disabled)
                            .child(image.alt.clone()),
                    )
                })
                .into_any_element(),
            _ => render_offline_image_group(&[image], tokens, zoom),
        },
        MarkdownBlock::HtmlBlocked { preview, .. } => div()
            .flex_none()
            .w_full()
            .px_2p5()
            .py_1()
            .rounded(px(5.))
            .bg(tokens.surface)
            .text_size(px(11.0 * zoom))
            .text_color(tokens.text_disabled)
            .child(format!("⊘ HTML omitted: {preview}"))
            .into_any_element(),
        MarkdownBlock::Rule { .. } => div()
            .flex_none()
            .my_3()
            .h(px(1.))
            .w_full()
            .bg(tokens.border_subtle)
            .into_any_element(),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_list_item(
    key: usize,
    item: &ListItem,
    ordered: bool,
    number: u64,
    highlights: &HashMap<usize, Vec<Vec<HighlightSpan>>>,
    selection: &TextSelectionState,
    tokens: ThemeTokens,
    zoom: f32,
    needle: &str,
    cx: &mut Context<OmniViewShell>,
) -> impl IntoElement + use<> {
    let marker = match item.checked {
        Some(true) => "☑".to_owned(),
        Some(false) => "☐".to_owned(),
        None if ordered => format!("{number}."),
        None => "•".to_owned(),
    };

    let mut child_els = Vec::with_capacity(item.children.len());
    for (i, child) in item.children.iter().enumerate() {
        child_els.push(div().w_full().min_w(px(0.)).pl_4().child(render_block(
            key * 10 + i + 1,
            child,
            highlights,
            selection,
            tokens,
            zoom,
            needle,
            cx,
        )));
    }

    let item_el = selectable_inlines(key, &item.spans, tokens, zoom, selection.clone(), cx);

    div()
        .flex_none()
        .w_full()
        .min_w(px(0.))
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .w_full()
                .min_w(px(0.))
                .items_start()
                .gap_2()
                .child(
                    div()
                        .flex_none()
                        .text_size(px(14.0 * zoom))
                        .text_color(if item.checked == Some(true) {
                            tokens.success
                        } else {
                            tokens.text_disabled
                        })
                        .child(marker),
                )
                .child(div().flex_1().min_w(px(0.)).child(item_el)),
        )
        .children(child_els)
}

/// Converts Markdown inline spans into a single character-selectable, link-clickable [`SelectableText`].
fn selectable_inlines(
    block_id: usize,
    spans: &[InlineSpan],
    tokens: ThemeTokens,
    zoom: f32,
    selection: TextSelectionState,
    cx: &mut Context<OmniViewShell>,
) -> SelectableText {
    let font_px = 15.0 * zoom;
    let line_h = font_px * 1.68;
    let (text, runs, links) = build_inline_runs(spans, tokens);
    let entity = cx.entity().downgrade();

    let mut el = SelectableText::new(
        block_id,
        text,
        runs,
        px(font_px),
        px(line_h),
        tokens.selection.into(),
        selection,
    );

    if !links.is_empty() {
        el = el.with_links(
            links,
            move |url, policy, _window: &mut Window, cx: &mut App| {
                let _ = entity.update(cx, |shell, cx| {
                    match policy {
                        UriPolicy::Fragment => {
                            if let Some(md) = shell.state.active_markdown()
                                && !md.jump_to_anchor(&url)
                            {
                                shell.state.status_notice =
                                    Some(format!("Anchor not found: {url}"));
                            }
                        }
                        UriPolicy::RemoteBlocked => {
                            cx.open_url(&url);
                            shell.state.status_notice =
                                Some("Opened link in system browser".to_owned());
                        }
                        UriPolicy::LocalRelative => {
                            let base = shell
                                .state
                                .active_markdown()
                                .and_then(|md| md.source_base_dir.clone());
                            if let Some(base_dir) = base {
                                match resolve_safe_local_relative(&base_dir, &url) {
                                    Ok(target) => shell.open_paths(&[target], cx),
                                    Err(_) => {
                                        shell.state.status_notice =
                                            Some("Blocked or missing local link".to_owned());
                                    }
                                }
                            }
                        }
                        UriPolicy::UnsafeSchemeBlocked => {
                            shell.state.status_notice =
                                Some("Blocked unsafe link scheme".to_owned());
                        }
                    }
                    cx.notify();
                });
            },
        );
    }

    el
}

fn build_inline_runs(
    spans: &[InlineSpan],
    tokens: ThemeTokens,
) -> (String, Vec<TextRun>, Vec<LinkRange>) {
    let mut text = String::new();
    let mut runs = Vec::with_capacity(spans.len());
    let mut links = Vec::new();

    for span in spans {
        let start = text.len();
        let (chunk, run) = match span {
            InlineSpan::Text(t) => (
                t.as_str(),
                TextRun {
                    len: t.len(),
                    font: ui_font(),
                    color: tokens.text_primary.into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                },
            ),
            InlineSpan::Strong(t) => {
                let mut f = ui_font();
                f.weight = FontWeight::BOLD;
                (
                    t.as_str(),
                    TextRun {
                        len: t.len(),
                        font: f,
                        color: tokens.text_primary.into(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    },
                )
            }
            InlineSpan::Emphasis(t) => {
                let mut f = ui_font();
                f.style = FontStyle::Italic;
                (
                    t.as_str(),
                    TextRun {
                        len: t.len(),
                        font: f,
                        color: tokens.text_primary.into(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    },
                )
            }
            InlineSpan::Strikethrough(t) => (
                t.as_str(),
                TextRun {
                    len: t.len(),
                    font: ui_font(),
                    color: tokens.text_disabled.into(),
                    background_color: None,
                    underline: None,
                    strikethrough: Some(StrikethroughStyle {
                        thickness: px(1.),
                        color: Some(tokens.text_disabled.into()),
                    }),
                },
            ),
            InlineSpan::Code(t) => (
                t.as_str(),
                TextRun {
                    len: t.len(),
                    font: mono_font(),
                    color: tokens.accent.into(),
                    background_color: Some(tokens.surface_raised.into()),
                    underline: None,
                    strikethrough: None,
                },
            ),
            InlineSpan::Link {
                text: label,
                url,
                policy,
            } => {
                let color = match policy {
                    UriPolicy::UnsafeSchemeBlocked => tokens.danger,
                    _ => tokens.accent,
                };
                links.push(LinkRange {
                    range: start..start + label.len(),
                    url: url.clone(),
                    policy: *policy,
                });
                (
                    label.as_str(),
                    TextRun {
                        len: label.len(),
                        font: ui_font(),
                        color: color.into(),
                        background_color: None,
                        underline: Some(UnderlineStyle {
                            thickness: px(1.),
                            color: Some(color.into()),
                            wavy: false,
                        }),
                        strikethrough: None,
                    },
                )
            }
        };

        if !chunk.is_empty() {
            text.push_str(chunk);
            runs.push(run);
        }
    }

    (text, runs, links)
}

fn build_highlight_runs(
    raw_line: &str,
    spans: Option<&Vec<HighlightSpan>>,
    base_font: Font,
    default_color: gpui::Hsla,
) -> (String, Vec<TextRun>) {
    let Some(hl) = spans.filter(|s| !s.is_empty()) else {
        return (
            raw_line.to_owned(),
            vec![TextRun {
                len: raw_line.len(),
                font: base_font,
                color: default_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            }],
        );
    };

    let mut text = String::new();
    let mut runs = Vec::with_capacity(hl.len());
    for span in hl {
        if span.text.is_empty() {
            continue;
        }
        let mut f = base_font.clone();
        if span.bold {
            f.weight = FontWeight::BOLD;
        }
        if span.italic {
            f.style = FontStyle::Italic;
        }
        text.push_str(&span.text);
        runs.push(TextRun {
            len: span.text.len(),
            font: f,
            color: rgb(span.fg_rgb).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        });
    }
    (text, runs)
}

fn build_multiline_highlight_runs(
    code: &str,
    hl_lines: Option<&Vec<Vec<HighlightSpan>>>,
    default_color: gpui::Hsla,
) -> (String, Vec<TextRun>) {
    let base_font = mono_font();
    let Some(lines) = hl_lines.filter(|l| !l.is_empty()) else {
        let trimmed = code.trim_end_matches('\n');
        return (
            trimmed.to_owned(),
            vec![TextRun {
                len: trimmed.len(),
                font: base_font,
                color: default_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            }],
        );
    };

    let mut text = String::new();
    let mut runs = Vec::new();
    for (idx, spans) in lines.iter().enumerate() {
        for span in spans {
            if span.text.is_empty() {
                continue;
            }
            let mut f = base_font.clone();
            if span.bold {
                f.weight = FontWeight::BOLD;
            }
            if span.italic {
                f.style = FontStyle::Italic;
            }
            text.push_str(&span.text);
            runs.push(TextRun {
                len: span.text.len(),
                font: f,
                color: rgb(span.fg_rgb).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            });
        }
        if idx + 1 < lines.len() {
            text.push('\n');
            runs.push(TextRun {
                len: 1,
                font: base_font.clone(),
                color: default_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            });
        }
    }
    (text, runs)
}

fn ui_font() -> Font {
    font(".SystemUIFont")
}

fn mono_font() -> Font {
    font("monospace")
}

fn cell_plain_text(cell: &[InlineSpan]) -> String {
    cell.iter().map(InlineSpan::plain_text).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_inline_runs_matching_text_length_and_link_ranges() {
        let spans = vec![
            InlineSpan::Text("Read ".into()),
            InlineSpan::Strong("OmniView".into()),
            InlineSpan::Text(" at ".into()),
            InlineSpan::Link {
                text: "site".into(),
                url: "https://example.com".into(),
                policy: UriPolicy::RemoteBlocked,
            },
        ];
        let (text, runs, links) = build_inline_runs(&spans, ThemeTokens::dark());
        assert_eq!(text, "Read OmniView at site");
        let total_run_len: usize = runs.iter().map(|r| r.len).sum();
        assert_eq!(total_run_len, text.len());
        assert_eq!(links.len(), 1);
        assert_eq!(&text[links[0].range.clone()], "site");
    }
}
