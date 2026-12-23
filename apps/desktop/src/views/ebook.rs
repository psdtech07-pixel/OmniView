//! Serene book-reading GPUI view for offline **EPUB**, **FB2**, and **HTML** documents.
//!
//! Inspired by GNOME Papers & Foliate: calm reflowable reading sheet, chapter nav,
//! typography controls (serif/sans, font size, line spacing, reading width), bookmarks,
//! search highlight/navigation, offline-privacy shield badge, and selectable text.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use gpui::{
    Context, FontStyle, FontWeight, IntoElement, RenderImage, ScrollHandle, StrikethroughStyle,
    StyledText, TextRun, UnderlineStyle, div, font, img, prelude::*, px,
};
use omniview_format_ebook::{BookBlock, EbookDocument, EbookKind, InlineRun};

use crate::app::OmniViewShell;
use crate::themes::ThemeTokens;
use crate::ui::{badge, page_shadow};
use crate::views::media::decoded_to_render_image;

/// Reading font family choice for reflowable books and HTML.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BookFontFamily {
    #[default]
    Serif,
    Sans,
}

impl BookFontFamily {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Serif => "Serif",
            Self::Sans => "Sans",
        }
    }

    pub const fn font_name(self) -> &'static str {
        match self {
            Self::Serif => "Georgia",
            Self::Sans => "Liberation Sans",
        }
    }

    pub const fn toggle(self) -> Self {
        match self {
            Self::Serif => Self::Sans,
            Self::Sans => Self::Serif,
        }
    }
}

/// Line-height preset for reflowable reading comfort.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineSpacing {
    Compact,
    #[default]
    Comfort,
    Airy,
}

impl LineSpacing {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Compact => "1.35×",
            Self::Comfort => "1.6×",
            Self::Airy => "1.9×",
        }
    }

    pub const fn multiplier(self) -> f32 {
        match self {
            Self::Compact => 1.35,
            Self::Comfort => 1.6,
            Self::Airy => 1.9,
        }
    }

    pub const fn cycle(self) -> Self {
        match self {
            Self::Compact => Self::Comfort,
            Self::Comfort => Self::Airy,
            Self::Airy => Self::Compact,
        }
    }

    pub const fn to_u8(self) -> u8 {
        match self {
            Self::Compact => 0,
            Self::Comfort => 1,
            Self::Airy => 2,
        }
    }

    pub const fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Compact,
            2 => Self::Airy,
            _ => Self::Comfort,
        }
    }
}

/// Column width preset for comfortable line measure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BookWidth {
    Narrow,
    #[default]
    Normal,
    Wide,
}

impl BookWidth {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Narrow => "Narrow",
            Self::Normal => "Normal",
            Self::Wide => "Wide",
        }
    }

    pub const fn max_px(self) -> f32 {
        match self {
            Self::Narrow => 600.0,
            Self::Normal => 760.0,
            Self::Wide => 980.0,
        }
    }

    pub const fn cycle(self) -> Self {
        match self {
            Self::Narrow => Self::Normal,
            Self::Normal => Self::Wide,
            Self::Wide => Self::Narrow,
        }
    }
}

/// Interactive runtime state for an open EPUB, FB2, or offline HTML document.
pub struct LoadedEbook {
    pub doc: EbookDocument,
    pub current_chapter: usize,
    pub font_family: BookFontFamily,
    pub font_size_px: u16,
    pub line_spacing: LineSpacing,
    pub width: BookWidth,
    pub bookmarks: BTreeSet<usize>,
    pub search_query: String,
    pub search_hits: Vec<(usize, String)>,
    pub active_hit: usize,
    pub images: HashMap<String, Arc<RenderImage>>,
    pub scroll: ScrollHandle,
}

impl LoadedEbook {
    pub fn from_document(doc: EbookDocument) -> Self {
        let mut images = HashMap::new();
        for (id, frame) in &doc.images {
            if let Some(ri) = decoded_to_render_image(frame) {
                images.insert(id.clone(), ri);
            }
        }
        Self {
            doc,
            current_chapter: 0,
            font_family: BookFontFamily::Serif,
            font_size_px: 17,
            line_spacing: LineSpacing::Comfort,
            width: BookWidth::Normal,
            bookmarks: BTreeSet::new(),
            search_query: String::new(),
            search_hits: Vec::new(),
            active_hit: 0,
            images,
            scroll: ScrollHandle::new(),
        }
    }

    pub fn kind(&self) -> EbookKind {
        self.doc.kind
    }

    pub fn chapter_count(&self) -> usize {
        self.doc.chapters.len().max(1)
    }

    pub fn go_to_chapter(&mut self, index: usize) {
        let max = self.chapter_count().saturating_sub(1);
        self.current_chapter = index.min(max);
        self.scroll.scroll_to_item(0);
    }

    pub fn step_chapter(&mut self, delta: isize) {
        let max = self.chapter_count().saturating_sub(1) as isize;
        let next = (self.current_chapter as isize + delta).clamp(0, max) as usize;
        if next != self.current_chapter {
            self.current_chapter = next;
            self.scroll.scroll_to_item(0);
        }
    }

    pub fn zoom_in(&mut self) {
        self.font_size_px = (self.font_size_px + 1).min(32);
    }

    pub fn zoom_out(&mut self) {
        self.font_size_px = self.font_size_px.saturating_sub(1).max(12);
    }

    pub fn reset_zoom(&mut self) {
        self.font_size_px = 17;
    }

    pub fn toggle_bookmark(&mut self) {
        let ch = self.current_chapter;
        if !self.bookmarks.remove(&ch) {
            self.bookmarks.insert(ch);
        }
    }

    pub fn run_search(&mut self, query: &str) {
        self.search_query = query.to_owned();
        self.search_hits = self.doc.search_entries(query);
        self.active_hit = 0;
        if let Some((ch, _)) = self.search_hits.first() {
            self.current_chapter = *ch;
        }
    }

    pub fn step_search(&mut self, forward: bool) {
        if self.search_hits.is_empty() {
            return;
        }
        let len = self.search_hits.len();
        self.active_hit = if forward {
            (self.active_hit + 1) % len
        } else {
            (self.active_hit + len - 1) % len
        };
        self.current_chapter = self.search_hits[self.active_hit].0;
    }

    pub fn progress_percent(&self) -> u16 {
        let total = self.chapter_count();
        (((self.current_chapter + 1) * 100) / total).min(100) as u16
    }
}

/// Renders the calm, paper-sheet reflowable ebook / offline HTML reading surface.
pub fn render_ebook_view(
    book: &LoadedEbook,
    tokens: ThemeTokens,
    _cx: &mut Context<OmniViewShell>,
) -> impl IntoElement {
    let chapter = book.doc.chapters.get(book.current_chapter);
    let font_px = f32::from(book.font_size_px);
    let line_h = font_px * book.line_spacing.multiplier();
    let max_w = book.width.max_px();
    let family = book.font_family.font_name();
    let ch_count = book.chapter_count();
    let progress = book.progress_percent();
    let word_count = chapter.map_or(0, |c| c.word_count);

    let mut body = div()
        .w_full()
        .max_w(px(max_w))
        .mx_auto()
        .px_10()
        .py_10()
        .bg(tokens.paper)
        .rounded(px(8.))
        .border_1()
        .border_color(tokens.border_subtle)
        .shadow(page_shadow(tokens))
        .flex()
        .flex_col()
        .gap_4();

    // Subtle book title & author header on first chapter
    if book.current_chapter == 0 && (book.doc.author.is_some() || !book.doc.title.is_empty()) {
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .pb_4()
                .border_b_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_secondary)
                        .child(book.kind().label()),
                )
                .child(
                    div()
                        .font(font(family))
                        .text_size(px(font_px + 9.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(tokens.text_primary)
                        .child(book.doc.title.clone()),
                )
                .when_some(book.doc.author.clone(), |this, author| {
                    this.child(
                        div()
                            .font(font(family))
                            .text_size(px(font_px - 1.0))
                            .text_color(tokens.text_secondary)
                            .child(author),
                    )
                }),
        );
    }

    if book.doc.blocked_scripts > 0 || book.doc.blocked_remote_assets > 0 {
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_1p5()
                .rounded(px(6.))
                .bg(tokens.surface_sunken)
                .child(badge("Offline", tokens.accent_soft, tokens.accent))
                .child(
                    div()
                        .text_xs()
                        .text_color(tokens.text_secondary)
                        .child(format!(
                            "Blocked {} script(s) and {} remote asset(s) for privacy.",
                            book.doc.blocked_scripts, book.doc.blocked_remote_assets
                        )),
                ),
        );
    }

    if let Some(ch) = chapter {
        for block in &ch.blocks {
            body = body.child(render_block(
                block,
                &book.images,
                family,
                font_px,
                line_h,
                tokens,
            ));
        }
    }

    // Quiet reading progress footer inside sheet
    body = body.child(
        div()
            .pt_6()
            .mt_2()
            .border_t_1()
            .border_color(tokens.border_subtle)
            .flex()
            .items_center()
            .justify_between()
            .text_xs()
            .text_color(tokens.text_secondary)
            .child(format!(
                "{} {} of {} · {}% complete",
                if ch_count > 1 { "Chapter" } else { "Section" },
                book.current_chapter + 1,
                ch_count,
                progress
            ))
            .child(format!("~{word_count} words")),
    );

    div()
        .id("ebook-scroll-area")
        .flex_1()
        .w_full()
        .h_full()
        .min_h(px(0.))
        .overflow_y_scroll()
        .track_scroll(&book.scroll)
        .bg(tokens.window_background)
        .px_6()
        .py_8()
        .child(body)
}

fn render_block(
    block: &BookBlock,
    images: &HashMap<String, Arc<RenderImage>>,
    family: &'static str,
    font_px: f32,
    line_h: f32,
    tokens: ThemeTokens,
) -> impl IntoElement {
    match block {
        BookBlock::Heading { level, text } => {
            let scale = match level {
                1 => 1.55,
                2 => 1.32,
                3 => 1.16,
                _ => 1.05,
            };
            div()
                .pt_2()
                .font(font(family))
                .text_size(px(font_px * scale))
                .font_weight(FontWeight::BOLD)
                .text_color(tokens.text_primary)
                .child(text.clone())
                .into_any_element()
        }
        BookBlock::Paragraph { runs } => {
            render_inline_runs(runs, family, font_px, line_h, tokens).into_any_element()
        }
        BookBlock::Blockquote { text } => div()
            .pl_4()
            .py_1()
            .border_l_2()
            .border_color(tokens.accent)
            .font(font(family))
            .text_size(px(font_px))
            .line_height(px(line_h))
            .italic()
            .text_color(tokens.text_secondary)
            .child(text.clone())
            .into_any_element(),
        BookBlock::CodeBlock { code } => div()
            .w_full()
            .p_3p5()
            .rounded(px(6.))
            .bg(tokens.surface_sunken)
            .border_1()
            .border_color(tokens.border_subtle)
            .font(font("Liberation Mono"))
            .text_size(px((font_px - 2.5).max(11.0)))
            .line_height(px((font_px - 2.5).max(11.0) * 1.45))
            .text_color(tokens.text_primary)
            .child(code.clone())
            .into_any_element(),
        BookBlock::ListItem {
            ordered,
            index,
            text,
        } => {
            let marker = if *ordered {
                format!("{index}.")
            } else {
                "•".to_owned()
            };
            div()
                .flex()
                .items_start()
                .gap_2p5()
                .pl_4()
                .font(font(family))
                .text_size(px(font_px))
                .line_height(px(line_h))
                .child(
                    div()
                        .flex_none()
                        .text_color(tokens.accent)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(marker),
                )
                .child(
                    div()
                        .flex_1()
                        .text_color(tokens.text_primary)
                        .child(text.clone()),
                )
                .into_any_element()
        }
        BookBlock::Table { rows } => {
            let mut tbl = div()
                .w_full()
                .rounded(px(6.))
                .border_1()
                .border_color(tokens.border_subtle)
                .overflow_hidden()
                .flex()
                .flex_col();
            for (r_idx, row) in rows.iter().enumerate() {
                let is_hdr = r_idx == 0;
                let mut row_el = div()
                    .w_full()
                    .flex()
                    .border_b_1()
                    .border_color(tokens.border_subtle)
                    .bg(if is_hdr {
                        tokens.surface_sunken
                    } else {
                        tokens.paper
                    });
                for cell in row {
                    row_el = row_el.child(
                        div()
                            .flex_1()
                            .px_3()
                            .py_2()
                            .font(font(family))
                            .text_size(px((font_px - 1.5).max(12.0)))
                            .when(is_hdr, |d| d.font_weight(FontWeight::SEMIBOLD))
                            .text_color(tokens.text_primary)
                            .child(cell.clone()),
                    );
                }
                tbl = tbl.child(row_el);
            }
            tbl.into_any_element()
        }
        BookBlock::Image {
            src,
            alt,
            asset_id,
            blocked_remote,
        } => {
            if let Some(id) = asset_id
                && let Some(handle) = images.get(id)
            {
                return div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .py_2()
                    .child(img(Arc::clone(handle)).max_w_full().rounded(px(4.)))
                    .when(!alt.is_empty(), |d| {
                        d.child(
                            div()
                                .text_xs()
                                .italic()
                                .text_color(tokens.text_secondary)
                                .child(alt.clone()),
                        )
                    })
                    .into_any_element();
            }
            let notice = if *blocked_remote {
                format!(
                    "Blocked remote image ({})",
                    if alt.is_empty() { src } else { alt }
                )
            } else {
                format!(
                    "Image unavailable ({})",
                    if alt.is_empty() { src } else { alt }
                )
            };
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .rounded(px(6.))
                .bg(tokens.surface_sunken)
                .child(badge("Offline", tokens.accent_soft, tokens.accent))
                .child(
                    div()
                        .text_xs()
                        .text_color(tokens.text_secondary)
                        .child(notice),
                )
                .into_any_element()
        }
        BookBlock::Rule => div()
            .w_full()
            .h(px(1.))
            .my_2()
            .bg(tokens.border_subtle)
            .into_any_element(),
    }
}

fn render_inline_runs(
    runs: &[InlineRun],
    family: &'static str,
    font_px: f32,
    line_h: f32,
    tokens: ThemeTokens,
) -> impl IntoElement {
    let mut full = String::new();
    let mut styled_runs = Vec::with_capacity(runs.len());
    for run in runs {
        if run.text.is_empty() {
            continue;
        }
        full.push_str(&run.text);
        let run_font = if run.code {
            font("Liberation Mono")
        } else {
            let mut f = font(family);
            f.weight = if run.bold {
                FontWeight::BOLD
            } else {
                FontWeight::NORMAL
            };
            f.style = if run.italic {
                FontStyle::Italic
            } else {
                FontStyle::Normal
            };
            f
        };
        let color = if run.link.is_some() {
            tokens.accent
        } else if run.code {
            tokens.text_secondary
        } else {
            tokens.text_primary
        };
        styled_runs.push(TextRun {
            len: run.text.len(),
            font: run_font,
            color: color.into(),
            background_color: run.code.then(|| tokens.surface_sunken.into()),
            underline: (run.underline || run.link.is_some()).then(|| UnderlineStyle {
                thickness: px(1.),
                color: Some(color.into()),
                wavy: false,
            }),
            strikethrough: run.strike.then(|| StrikethroughStyle {
                thickness: px(1.),
                color: Some(color.into()),
            }),
        });
    }

    div()
        .w_full()
        .font(font(family))
        .text_size(px(font_px))
        .line_height(px(line_h))
        .child(StyledText::new(full).with_runs(styled_runs))
}
