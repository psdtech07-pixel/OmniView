//! Reusable character-level selectable text element built on GPUI's `WrappedLine` and `TextRun`.
//!
//! Supports:
//! - Single-character drag selection across wrapped lines.
//! - Double-click word selection.
//! - Triple-click full-block/paragraph selection.
//! - Inline clickable links (fires when mouse-up occurs without drag inside a link range).
//! - Native bold, italic, underline, strikethrough, inline-code bg, and selection highlight.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, AvailableSpace, Bounds, CursorStyle, DispatchPhase, Element, ElementId, GlobalElementId,
    Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, Style, TextAlign, TextRun, Window,
    WrappedLine, point, px, size,
};
use omniview_document_security::UriPolicy;

/// Metadata for a clickable link range inside a [`SelectableText`] element.
#[derive(Debug, Clone)]
pub struct LinkRange {
    pub range: Range<usize>,
    pub url: String,
    pub policy: UriPolicy,
}

type LinkClickCallback = Rc<dyn Fn(String, UriPolicy, &mut Window, &mut App)>;

#[derive(Debug, Default)]
struct SelectionInner {
    active_block: Option<usize>,
    text: String,
    anchor: usize,
    range: Range<usize>,
    dragging: bool,
}

/// Shared UI-thread selection state scoped to one document view.
#[derive(Debug, Clone, Default)]
pub struct TextSelectionState(Rc<RefCell<SelectionInner>>);

impl TextSelectionState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the currently selected exact UTF-8 slice, if non-empty.
    pub fn selected_text(&self) -> Option<String> {
        let inner = self.0.borrow();
        if inner.range.is_empty() || inner.range.end > inner.text.len() {
            return None;
        }
        let s = inner.text.get(inner.range.clone())?;
        if s.is_empty() {
            None
        } else {
            Some(s.to_owned())
        }
    }

    /// Returns the active selection byte range if it belongs to `block_id`.
    pub fn range_for(&self, block_id: usize) -> Option<Range<usize>> {
        let inner = self.0.borrow();
        if inner.active_block == Some(block_id) && !inner.range.is_empty() {
            Some(inner.range.clone())
        } else {
            None
        }
    }
}

/// GPUI element rendering styled, wrapped, character-selectable text with clickable links.
pub struct SelectableText {
    block_id: usize,
    text: SharedString,
    runs: Vec<TextRun>,
    font_size: Pixels,
    line_height: Pixels,
    selection_bg: Hsla,
    selection: TextSelectionState,
    links: Vec<LinkRange>,
    on_link_click: Option<LinkClickCallback>,
}

impl SelectableText {
    pub fn new(
        block_id: usize,
        text: impl Into<SharedString>,
        runs: Vec<TextRun>,
        font_size: Pixels,
        line_height: Pixels,
        selection_bg: Hsla,
        selection: TextSelectionState,
    ) -> Self {
        Self {
            block_id,
            text: text.into(),
            runs,
            font_size,
            line_height,
            selection_bg,
            selection,
            links: Vec::new(),
            on_link_click: None,
        }
    }

    pub fn with_links(
        mut self,
        links: Vec<LinkRange>,
        on_link_click: impl Fn(String, UriPolicy, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.links = links;
        self.on_link_click = Some(Rc::new(on_link_click));
        self
    }
}

pub struct SelectablePrepaint {
    hitbox: Hitbox,
    lines: Rc<Vec<WrappedLine>>,
    line_offsets: Rc<Vec<usize>>,
}

impl Element for SelectableText {
    type RequestLayoutState = ();
    type PrepaintState = SelectablePrepaint;

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::NamedInteger(
            "selectable-text".into(),
            self.block_id as u64,
        ))
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        _cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = gpui::relative(1.0).into();

        let text = self.text.clone();
        let runs = self.runs.clone();
        let font_size = self.font_size;
        let line_height = self.line_height;

        let layout_id = window.request_measured_layout(
            style,
            move |known_dimensions, available_space, window, _cx| {
                let wrap_width = known_dimensions.width.or(match available_space.width {
                    AvailableSpace::Definite(w) => Some(w),
                    _ => None,
                });

                if text.is_empty() {
                    return size(px(0.), line_height);
                }

                let Ok(lines) = window.text_system().shape_text(
                    text.clone(),
                    font_size,
                    &runs,
                    wrap_width,
                    None,
                ) else {
                    return size(wrap_width.unwrap_or(px(0.)), line_height);
                };

                let mut total_h = px(0.);
                let mut max_w = px(0.);
                for line in &lines {
                    let s = line.size(line_height);
                    total_h += s.height;
                    if s.width > max_w {
                        max_w = s.width;
                    }
                }
                size(wrap_width.unwrap_or(max_w), total_h.max(line_height))
            },
        );

        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);

        let effective_runs = match self.selection.range_for(self.block_id) {
            Some(sel) => apply_selection_to_runs(&self.runs, sel, self.selection_bg),
            None => self.runs.clone(),
        };

        let lines = window
            .text_system()
            .shape_text(
                self.text.clone(),
                self.font_size,
                &effective_runs,
                Some(bounds.size.width),
                None,
            )
            .unwrap_or_default()
            .into_vec();

        // Compute byte start offset of each hard line inside `self.text`.
        let mut line_offsets = Vec::with_capacity(lines.len());
        let mut offset = 0usize;
        for line in &lines {
            line_offsets.push(offset);
            offset += line.text.len();
            if self.text.as_bytes().get(offset) == Some(&b'\n') {
                offset += 1;
            }
        }

        SelectablePrepaint {
            hitbox,
            lines: Rc::new(lines),
            line_offsets: Rc::new(line_offsets),
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let mouse_pos = window.mouse_position();
        if prepaint.hitbox.is_hovered(window) {
            let over_link = index_for_position(
                &prepaint.lines,
                &prepaint.line_offsets,
                bounds.origin,
                mouse_pos,
                self.line_height,
                self.text.len(),
            )
            .is_some_and(|idx| self.links.iter().any(|l| l.range.contains(&idx)));
            let cursor = if over_link {
                CursorStyle::PointingHand
            } else {
                CursorStyle::IBeam
            };
            window.set_cursor_style(cursor, &prepaint.hitbox);
        }

        let mut origin = bounds.origin;
        for line in prepaint.lines.iter() {
            let _ = line.paint(origin, self.line_height, TextAlign::Left, None, window, cx);
            origin.y += self.line_height * (line.wrap_boundaries.len() + 1) as f32;
        }

        // Mouse down: start char selection, double-click word, triple-click whole block.
        let hitbox = prepaint.hitbox.clone();
        let lines_down = Rc::clone(&prepaint.lines);
        let offsets_down = Rc::clone(&prepaint.line_offsets);
        let line_height = self.line_height;
        let text_owned = self.text.to_string();
        let block_id = self.block_id;
        let selection_down = self.selection.clone();

        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, _cx| {
            if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                return;
            }
            if !hitbox.is_hovered(window) {
                return;
            }
            let Some(idx) = index_for_position(
                &lines_down,
                &offsets_down,
                bounds.origin,
                event.position,
                line_height,
                text_owned.len(),
            ) else {
                return;
            };
            let idx = clamp_char_boundary(&text_owned, idx);

            let mut inner = selection_down.0.borrow_mut();
            inner.active_block = Some(block_id);
            inner.text = text_owned.clone();
            match event.click_count {
                2 => {
                    let word = word_bounds_at(&text_owned, idx);
                    inner.anchor = word.start;
                    inner.range = word;
                    inner.dragging = false;
                }
                count if count >= 3 => {
                    inner.anchor = 0;
                    inner.range = 0..text_owned.len();
                    inner.dragging = false;
                }
                _ => {
                    inner.anchor = idx;
                    inner.range = idx..idx;
                    inner.dragging = true;
                }
            }
            window.refresh();
        });

        // Mouse move: extend character-exact drag selection across wrapped lines.
        let lines_move = Rc::clone(&prepaint.lines);
        let offsets_move = Rc::clone(&prepaint.line_offsets);
        let text_len = self.text.len();
        let text_move = self.text.to_string();
        let selection_move = self.selection.clone();

        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let mut inner = selection_move.0.borrow_mut();
            if !inner.dragging || inner.active_block != Some(block_id) {
                return;
            }
            if !event.pressed_button.is_some_and(|b| b == MouseButton::Left) {
                inner.dragging = false;
                return;
            }
            let Some(idx) = index_for_position(
                &lines_move,
                &offsets_move,
                bounds.origin,
                event.position,
                line_height,
                text_len,
            ) else {
                return;
            };
            let idx = clamp_char_boundary(&text_move, idx);
            let next = if idx < inner.anchor {
                idx..inner.anchor
            } else {
                inner.anchor..idx
            };
            if inner.range != next {
                inner.range = next;
                window.refresh();
            }
        });

        // Mouse up: end drag; open link if it was a plain click without drag selection.
        let selection_up = self.selection.clone();
        let hitbox_up = prepaint.hitbox.clone();
        let lines_up = Rc::clone(&prepaint.lines);
        let offsets_up = Rc::clone(&prepaint.line_offsets);
        let links = self.links.clone();
        let on_link_click = self.on_link_click.clone();

        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                return;
            }
            let was_empty_click = {
                let mut inner = selection_up.0.borrow_mut();
                if inner.active_block != Some(block_id) {
                    return;
                }
                let was_dragging = inner.dragging;
                inner.dragging = false;
                was_dragging && inner.range.is_empty() && event.click_count == 1
            };

            if was_empty_click
                && hitbox_up.is_hovered(window)
                && let Some(callback) = on_link_click.as_ref()
                && let Some(idx) = index_for_position(
                    &lines_up,
                    &offsets_up,
                    bounds.origin,
                    event.position,
                    line_height,
                    text_len,
                )
                && let Some(link) = links.iter().find(|l| l.range.contains(&idx))
            {
                callback(link.url.clone(), link.policy, window, cx);
            }
        });
    }
}

/// Maps a window pixel coordinate onto the closest UTF-8 byte index in the shaped text.
fn index_for_position(
    lines: &[WrappedLine],
    line_offsets: &[usize],
    origin: Point<Pixels>,
    position: Point<Pixels>,
    line_height: Pixels,
    total_len: usize,
) -> Option<usize> {
    if lines.is_empty() {
        return None;
    }

    let mut y = origin.y;
    for (i, line) in lines.iter().enumerate() {
        let h = line_height * (line.wrap_boundaries.len() + 1) as f32;
        let is_last = i + 1 == lines.len();
        if position.y < y + h || is_last {
            let local = point(
                (position.x - origin.x).max(px(0.)),
                (position.y - y).clamp(px(0.), (h - px(1.)).max(px(0.))),
            );
            let local_ix = match line.closest_index_for_position(local, line_height) {
                Ok(ix) | Err(ix) => ix,
            };
            return Some((line_offsets[i] + local_ix).min(total_len));
        }
        y += h;
    }

    Some(total_len)
}

/// Ensures a byte index sits on a valid UTF-8 character boundary.
fn clamp_char_boundary(text: &str, idx: usize) -> usize {
    let mut i = idx.min(text.len());
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Splits `runs` cleanly along `selection` boundaries and paints `sel_bg` on overlapping slices.
pub fn apply_selection_to_runs(
    runs: &[TextRun],
    selection: Range<usize>,
    sel_bg: Hsla,
) -> Vec<TextRun> {
    if selection.is_empty() {
        return runs.to_vec();
    }

    let mut out = Vec::with_capacity(runs.len() + 2);
    let mut cursor = 0usize;

    for run in runs {
        let run_start = cursor;
        let run_end = cursor + run.len;
        cursor = run_end;

        if run_end <= selection.start || run_start >= selection.end {
            out.push(run.clone());
            continue;
        }

        if run_start < selection.start {
            let mut before = run.clone();
            before.len = selection.start - run_start;
            out.push(before);
        }

        let ov_start = run_start.max(selection.start);
        let ov_end = run_end.min(selection.end);
        let mut selected = run.clone();
        selected.len = ov_end - ov_start;
        selected.background_color = Some(sel_bg);
        out.push(selected);

        if run_end > selection.end {
            let mut after = run.clone();
            after.len = run_end - selection.end;
            out.push(after);
        }
    }

    out
}

/// Computes the byte range of the word containing `byte_idx` for double-click selection.
pub fn word_bounds_at(text: &str, byte_idx: usize) -> Range<usize> {
    let idx = clamp_char_boundary(text, byte_idx);
    let is_word = |c: char| c.is_alphanumeric() || c == '_';

    let start = text[..idx]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(idx, |(i, _)| i);

    let end = text[idx..]
        .char_indices()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(idx, |(i, c)| idx + i + c.len_utf8());

    start..end
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{font, rgb};

    #[test]
    fn splits_runs_accurately_for_selection_highlight() {
        let base = vec![TextRun {
            len: 10,
            font: font("sans-serif"),
            color: rgb(0xffffff).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        }];
        let sel_bg: Hsla = rgb(0x224488).into();
        let out = apply_selection_to_runs(&base, 2..6, sel_bg);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].len, 2);
        assert!(out[0].background_color.is_none());
        assert_eq!(out[1].len, 4);
        assert_eq!(out[1].background_color, Some(sel_bg));
        assert_eq!(out[2].len, 4);
        assert!(out[2].background_color.is_none());
    }

    #[test]
    fn selects_word_bounds_for_double_click() {
        let text = "hello omniview_app world";
        assert_eq!(&text[word_bounds_at(text, 8)], "omniview_app");
        assert_eq!(&text[word_bounds_at(text, 0)], "hello");
    }
}
