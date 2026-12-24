//! Serene, Loupe/Papers-inspired GPUI viewers for standalone raster images and CBZ comics.
//!
//! - **Image viewer:** fit-to-window, actual size (`1:1`), zoom `10%–800%`, lossless `90°` rotate,
//!   scrollable pan canvas, soft elevation shadow, and dimensions/size metadata in `Ctrl+I`.
//! - **Comic (CBZ) reader:** `Single`, `Continuous`, and `Spread` (two-page) modes, `RTL` manga
//!   toggle, lazy-decoded page & thumbnail caches, keyboard arrow/`PageUp`/`PageDown`/`Home`/`End`
//!   navigation, and SQLite reading-position persistence.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{Context, IntoElement, RenderImage, ScrollHandle, div, img, prelude::*, px, rgb};
use image::{Frame, RgbaImage};
use omniview_core::TabId;
use omniview_document_security::SecurityLimits;
use omniview_format_media::{ComicArchive, DEFAULT_COMIC_THUMB_PX, DecodedImage, ImageDocument};

use crate::components::page_shadow;
use crate::shell::OmniViewShell;
use crate::themes::ThemeTokens;
use crate::workspace::TabContent;

pub const MEDIA_MIN_ZOOM: u16 = 10;
pub const MEDIA_MAX_ZOOM: u16 = 800;

/// Converts a decoded native BGRA frame into a GPUI [`RenderImage`].
pub fn decoded_to_render_image(frame: &DecodedImage) -> Option<Arc<RenderImage>> {
    let buffer = RgbaImage::from_raw(frame.width, frame.height, frame.bgra.clone())?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(buffer)])))
}

/// Runtime state for an open standalone raster image.
pub struct LoadedImage {
    pub doc: Arc<ImageDocument>,
    pub zoom_percent: u16,
    pub fit_mode: bool,
    pub rotation_deg: u16,
    pub cached_frames: HashMap<u16, Arc<RenderImage>>,
    pub scroll: ScrollHandle,
}

impl LoadedImage {
    pub fn from_document(doc: ImageDocument) -> Self {
        let mut cached_frames = HashMap::new();
        if let Some(img_arc) = decoded_to_render_image(&doc.initial) {
            cached_frames.insert(0, img_arc);
        }
        Self {
            doc: Arc::new(doc),
            zoom_percent: 100,
            fit_mode: true,
            rotation_deg: 0,
            cached_frames,
            scroll: ScrollHandle::new(),
        }
    }

    pub fn display_dims(&self) -> (u32, u32) {
        match self.rotation_deg % 360 {
            90 | 270 => (self.doc.height, self.doc.width),
            _ => (self.doc.width, self.doc.height),
        }
    }

    pub fn active_frame(&self) -> Option<Arc<RenderImage>> {
        self.cached_frames
            .get(&(self.rotation_deg % 360))
            .cloned()
            .or_else(|| self.cached_frames.get(&0).cloned())
    }

    pub fn zoom_in(&mut self) {
        self.fit_mode = false;
        self.zoom_percent = (self.zoom_percent + 25).min(MEDIA_MAX_ZOOM);
    }

    pub fn zoom_out(&mut self) {
        self.fit_mode = false;
        self.zoom_percent = self.zoom_percent.saturating_sub(25).max(MEDIA_MIN_ZOOM);
    }

    pub fn actual_size(&mut self) {
        self.fit_mode = false;
        self.zoom_percent = 100;
    }

    pub fn fit_window(&mut self) {
        self.fit_mode = true;
    }

    pub fn rotate_cw(&mut self) {
        self.rotation_deg = (self.rotation_deg + 90) % 360;
        self.ensure_rotation_cached();
    }

    pub fn rotate_ccw(&mut self) {
        self.rotation_deg = (self.rotation_deg + 270) % 360;
        self.ensure_rotation_cached();
    }

    fn ensure_rotation_cached(&mut self) {
        let rot = self.rotation_deg % 360;
        if self.cached_frames.contains_key(&rot) {
            return;
        }
        if let Ok(decoded) = self.doc.decode_rotated(rot, &SecurityLimits::default())
            && let Some(ri) = decoded_to_render_image(&decoded)
        {
            self.cached_frames.insert(rot, ri);
        }
    }
}

/// Reading layout mode for CBZ comic archives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ComicLayoutMode {
    #[default]
    Single,
    Continuous,
    Spread,
}

impl ComicLayoutMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Single => "Single",
            Self::Continuous => "Scroll",
            Self::Spread => "Spread",
        }
    }

    pub const fn to_u8(self) -> u8 {
        match self {
            Self::Single => 0,
            Self::Continuous => 1,
            Self::Spread => 2,
        }
    }

    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Continuous,
            2 => Self::Spread,
            _ => Self::Single,
        }
    }
}

/// Runtime state for an open CBZ comic archive.
pub struct LoadedComic {
    pub archive: Arc<ComicArchive>,
    pub current_page: usize,
    pub layout: ComicLayoutMode,
    pub rtl: bool,
    pub zoom_percent: u16,
    pub fit_mode: bool,
    pub rotation_deg: u16,
    pub rendered: HashMap<(usize, u16), Arc<RenderImage>>,
    pub dims: HashMap<(usize, u16), (u32, u32)>,
    pub pending_pages: HashSet<(usize, u16)>,
    pub thumbnails: HashMap<usize, Arc<RenderImage>>,
    pub pending_thumbs: HashSet<usize>,
    pub scroll: ScrollHandle,
}

impl LoadedComic {
    pub fn from_archive(archive: ComicArchive) -> Self {
        Self {
            archive: Arc::new(archive),
            current_page: 0,
            layout: ComicLayoutMode::Single,
            rtl: false,
            zoom_percent: 100,
            fit_mode: true,
            rotation_deg: 0,
            rendered: HashMap::new(),
            dims: HashMap::new(),
            pending_pages: HashSet::new(),
            thumbnails: HashMap::new(),
            pending_thumbs: HashSet::new(),
            scroll: ScrollHandle::new(),
        }
    }

    pub fn page_count(&self) -> usize {
        self.archive.page_count()
    }

    pub fn go_to_page(&mut self, index: usize) {
        let max = self.page_count().saturating_sub(1);
        self.current_page = index.min(max);
    }

    pub fn step_page(&mut self, delta: isize) {
        let step = match self.layout {
            ComicLayoutMode::Spread => delta * 2,
            _ => delta,
        };
        let max = self.page_count().saturating_sub(1) as isize;
        let next = (self.current_page as isize + step).clamp(0, max);
        self.current_page = next as usize;
    }

    pub fn zoom_in(&mut self) {
        self.fit_mode = false;
        self.zoom_percent = (self.zoom_percent + 20).min(MEDIA_MAX_ZOOM);
    }

    pub fn zoom_out(&mut self) {
        self.fit_mode = false;
        self.zoom_percent = self.zoom_percent.saturating_sub(20).max(25);
    }

    pub fn fit_window(&mut self) {
        self.fit_mode = true;
        self.zoom_percent = 100;
    }

    pub fn rotate_cw(&mut self) {
        self.rotation_deg = (self.rotation_deg + 90) % 360;
    }

    pub fn visible_rows(&self) -> Vec<Vec<usize>> {
        let total = self.page_count();
        if total == 0 {
            return Vec::new();
        }
        match self.layout {
            ComicLayoutMode::Single => vec![vec![self.current_page.min(total - 1)]],
            ComicLayoutMode::Continuous => (0..total).map(|i| vec![i]).collect(),
            ComicLayoutMode::Spread => {
                let start = if self.current_page == 0 {
                    0
                } else {
                    self.current_page
                };
                let mut pair = vec![start];
                if start + 1 < total {
                    pair.push(start + 1);
                }
                if self.rtl {
                    pair.reverse();
                }
                vec![pair]
            }
        }
    }

    pub fn pages_to_prefetch(&self) -> Vec<usize> {
        let total = self.page_count();
        if total == 0 {
            return Vec::new();
        }
        if self.layout == ComicLayoutMode::Continuous && total <= 24 {
            return (0..total).collect();
        }
        let start = self.current_page.saturating_sub(1);
        let end = (self.current_page + 4).min(total);
        (start..end).collect()
    }
}

/// Schedules lazy background page and thumbnail decodes for the active CBZ comic tab.
pub fn schedule_comic_prefetches(
    shell: &mut OmniViewShell,
    tab_id: TabId,
    cx: &mut Context<OmniViewShell>,
) {
    let Some(TabContent::Comic(comic)) = shell.state.contents.get_mut(&tab_id) else {
        return;
    };
    let archive = Arc::clone(&comic.archive);
    let rot = comic.rotation_deg % 360;
    let total = comic.page_count();

    if comic.rendered.len() > 24 {
        let cur = comic.current_page;
        comic
            .rendered
            .retain(|(idx, r), _| *r == rot && idx.abs_diff(cur) <= 5);
    }

    let mut to_pages = Vec::new();
    for p in comic.pages_to_prefetch() {
        let key = (p, rot);
        if !comic.rendered.contains_key(&key) && comic.pending_pages.insert(key) {
            to_pages.push(p);
        }
    }

    let mut to_thumbs = Vec::new();
    for idx in 0..total.min(12) {
        if !comic.thumbnails.contains_key(&idx) && comic.pending_thumbs.insert(idx) {
            to_thumbs.push(idx);
        }
    }
    let start = comic.current_page.saturating_sub(3);
    let end = (comic.current_page + 6).min(total);
    for idx in start..end {
        if !comic.thumbnails.contains_key(&idx) && comic.pending_thumbs.insert(idx) {
            to_thumbs.push(idx);
        }
    }

    for page_index in to_pages {
        let arch = Arc::clone(&archive);
        let key = (page_index, rot);
        cx.spawn(async move |this, cx| {
            let decoded = cx
                .background_executor()
                .spawn(async move { arch.decode_page(page_index, rot).ok() })
                .await;
            let payload = decoded
                .as_deref()
                .and_then(|d| decoded_to_render_image(d).map(|ri| (ri, (d.width, d.height))));
            let _ = this.update(cx, |shell, cx| {
                if let Some(TabContent::Comic(comic)) = shell.state.contents.get_mut(&tab_id) {
                    comic.pending_pages.remove(&key);
                    if let Some((ri, dims)) = payload {
                        comic.rendered.insert(key, ri);
                        comic.dims.insert(key, dims);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    for page_index in to_thumbs {
        let arch = Arc::clone(&archive);
        cx.spawn(async move |this, cx| {
            let decoded = cx
                .background_executor()
                .spawn(async move {
                    arch.decode_thumbnail(page_index, DEFAULT_COMIC_THUMB_PX)
                        .ok()
                })
                .await;
            let image = decoded.as_deref().and_then(decoded_to_render_image);
            let _ = this.update(cx, |shell, cx| {
                if let Some(TabContent::Comic(comic)) = shell.state.contents.get_mut(&tab_id) {
                    comic.pending_thumbs.remove(&page_index);
                    if let Some(ri) = image {
                        comic.thumbnails.insert(page_index, ri);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

/// Renders the standalone raster image viewer canvas.
pub fn render_image_view(
    image: &LoadedImage,
    tokens: ThemeTokens,
    _cx: &mut Context<OmniViewShell>,
) -> impl IntoElement {
    let (nat_w, nat_h) = image.display_dims();
    let frame = image.active_frame();

    let content = if image.fit_mode {
        match frame {
            Some(ri) => div()
                .flex_1()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p_6()
                .child(
                    div()
                        .rounded(px(4.))
                        .overflow_hidden()
                        .shadow(page_shadow(tokens))
                        .child(
                            img(ri)
                                .max_w(px(1200.))
                                .max_h(px(820.))
                                .object_fit(gpui::ObjectFit::Contain),
                        ),
                )
                .into_any_element(),
            None => div().into_any_element(),
        }
    } else {
        let scale = (image.zoom_percent as f32) / 100.0;
        let dw = (nat_w as f32 * scale).max(16.0);
        let dh = (nat_h as f32 * scale).max(16.0);
        match frame {
            Some(ri) => div()
                .m_auto()
                .p_6()
                .child(
                    div()
                        .w(px(dw))
                        .h(px(dh))
                        .rounded(px(4.))
                        .overflow_hidden()
                        .shadow(page_shadow(tokens))
                        .child(img(ri).w(px(dw)).h(px(dh))),
                )
                .into_any_element(),
            None => div().into_any_element(),
        }
    };

    div()
        .relative()
        .flex_1()
        .size_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .child(
            div()
                .id("image-canvas-scroll")
                .size_full()
                .overflow_scroll()
                .track_scroll(&image.scroll)
                .bg(tokens.window_background)
                .flex()
                .items_center()
                .justify_center()
                .child(content),
        )
        .child(crate::components::scrollbar::vertical_scrollbar(
            "image-scrollbar",
            &image.scroll,
            tokens,
        ))
}

/// Renders the CBZ comic reader canvas supporting single, continuous scroll, and two-page spreads.
pub fn render_comic_view(
    comic: &LoadedComic,
    tokens: ThemeTokens,
    _cx: &mut Context<OmniViewShell>,
) -> impl IntoElement {
    let rot = comic.rotation_deg % 360;
    let rows = comic.visible_rows();
    let is_spread = comic.layout == ComicLayoutMode::Spread;
    let scale = (comic.zoom_percent as f32) / 100.0;
    let fit_mode = comic.fit_mode;

    div()
        .relative()
        .flex_1()
        .size_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .child(
            div()
                .id("comic-canvas-scroll")
                .size_full()
                .overflow_scroll()
                .track_scroll(&comic.scroll)
                .bg(tokens.window_background)
                .child(
                    div()
                        .w_full()
                        .min_h_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .py_6()
                        .px_6()
                        .gap_5()
                        .children(rows.into_iter().enumerate().map(|(row_idx, pair)| {
                            div()
                                .id(("comic-row", row_idx))
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap_3()
                                .children(pair.into_iter().map(|page_idx| {
                                    let img_opt = comic
                                        .rendered
                                        .get(&(page_idx, rot))
                                        .cloned()
                                        .or_else(|| comic.thumbnails.get(&page_idx).cloned());
                                    let dims = comic.dims.get(&(page_idx, rot)).copied();
                                    let card = div()
                                        .id(("comic-page", page_idx))
                                        .flex_none()
                                        .rounded(px(3.))
                                        .bg(rgb(0x18181b))
                                        .shadow(page_shadow(tokens))
                                        .overflow_hidden()
                                        .flex()
                                        .items_center()
                                        .justify_center();

                                    match img_opt {
                                        Some(ri) if fit_mode => {
                                            let max_w = if is_spread { 560.0 } else { 980.0 };
                                            card.child(
                                                img(ri)
                                                    .max_w(px(max_w))
                                                    .max_h(px(860.))
                                                    .object_fit(gpui::ObjectFit::Contain),
                                            )
                                        }
                                        Some(ri) => {
                                            let (pw, ph) = dims.unwrap_or((800, 1100));
                                            let dw = (pw as f32 * scale).max(60.0);
                                            let dh = (ph as f32 * scale).max(80.0);
                                            card.w(px(dw))
                                                .h(px(dh))
                                                .child(img(ri).w(px(dw)).h(px(dh)))
                                        }
                                        None => card.w(px(540.)).h(px(760.)).child(
                                            div()
                                                .text_xs()
                                                .text_color(tokens.text_secondary)
                                                .child(format!("Loading page {}…", page_idx + 1)),
                                        ),
                                    }
                                }))
                        })),
                ),
        )
        .child(crate::components::scrollbar::vertical_scrollbar(
            "comic-scrollbar",
            &comic.scroll,
            tokens,
        ))
}
