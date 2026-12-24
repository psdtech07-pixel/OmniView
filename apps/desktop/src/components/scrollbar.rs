//! Minimal, Papers-inspired vertical scrollbar overlay for all OmniView viewers.
//!
//! Supports `ScrollHandle`, `UniformListScrollHandle`, and variable-height `ListState`
//! with accurate click-to-jump **and** smooth click-and-hold thumb dragging without
//! interfering with wheel scrolling or PDF text selection.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    ElementId, IntoElement, ListState, MouseButton, MouseMoveEvent, ScrollHandle,
    UniformListScrollHandle, div, point, prelude::*, px,
};

use crate::themes::ThemeTokens;

const TRACK_W_PX: f32 = 12.0;
const THUMB_W_PX: f32 = 6.0;
const THUMB_ACTIVE_W_PX: f32 = 8.0;
const MIN_THUMB_PX: f32 = 28.0;

type ApplyScrollFn = Rc<dyn Fn(f32)>;

struct ScrollbarDrag {
    id: ElementId,
    track_top: f32,
    travel: f32,
    max_y: f32,
    grab_offset: f32,
    apply: ApplyScrollFn,
}

thread_local! {
    static ACTIVE_DRAG: RefCell<Option<ScrollbarDrag>> = const { RefCell::new(None) };
}

/// Computes `(thumb_h, travel, thumb_top)` in pixels relative to the track top.
fn thumb_geometry(cur_y: f32, max_y: f32, view_h: f32) -> (f32, f32, f32) {
    let total_h = max_y + view_h;
    let thumb_h = ((view_h / total_h) * view_h).max(MIN_THUMB_PX).min(view_h);
    let travel = (view_h - thumb_h).max(0.0);
    let ratio = if max_y > 0.0 {
        (cur_y / max_y).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (thumb_h, travel, ratio * travel)
}

/// Converts a pointer Y coordinate inside the window into a clamped scroll offset.
fn scroll_offset_for_pointer(
    pointer_y: f32,
    track_top: f32,
    grab_offset: f32,
    travel: f32,
    max_y: f32,
) -> f32 {
    if travel <= 0.0 || max_y <= 0.0 {
        return 0.0;
    }
    let thumb_top = (pointer_y - track_top - grab_offset).clamp(0.0, travel);
    (thumb_top / travel) * max_y
}

/// Handles window-level pointer motion while a scrollbar thumb is held.
/// Returns `true` when the event was consumed by an active scrollbar drag.
pub fn handle_drag_move(ev: &MouseMoveEvent) -> bool {
    // Safety net: if button was released outside the window, end the drag cleanly.
    if ev.pressed_button != Some(MouseButton::Left) {
        return end_drag();
    }

    let target = ACTIVE_DRAG.with(|slot| {
        let borrow = slot.borrow();
        let drag = borrow.as_ref()?;
        let y = scroll_offset_for_pointer(
            f32::from(ev.position.y),
            drag.track_top,
            drag.grab_offset,
            drag.travel,
            drag.max_y,
        );
        Some((y, Rc::clone(&drag.apply)))
    });

    if let Some((target_y, apply)) = target {
        apply(target_y);
        true
    } else {
        false
    }
}

/// Ends any active scrollbar drag. Returns `true` if a drag was active.
pub fn end_drag() -> bool {
    ACTIVE_DRAG.with(|slot| slot.borrow_mut().take().is_some())
}

fn is_dragging(id: &ElementId) -> bool {
    ACTIVE_DRAG.with(|slot| slot.borrow().as_ref().is_some_and(|d| &d.id == id))
}

/// Renders a sleek vertical scrollbar bound to a standard GPUI [`ScrollHandle`].
pub fn vertical_scrollbar(
    id: impl Into<ElementId>,
    handle: &ScrollHandle,
    tokens: ThemeTokens,
) -> impl IntoElement {
    let bounds = handle.bounds();
    let track_top = f32::from(bounds.origin.y);
    let view_h = f32::from(bounds.size.height);
    let max_y = f32::from(handle.max_offset().y);
    let cur_y = (-f32::from(handle.offset().y)).clamp(0.0, max_y.max(0.0));
    let handle_drag = handle.clone();
    let apply: ApplyScrollFn = Rc::new(move |target_y| {
        let cur_x = handle_drag.offset().x;
        handle_drag.set_offset(point(cur_x, px(-target_y)));
    });
    render_bar(id, cur_y, max_y, track_top, view_h, tokens, apply)
}

/// Renders a sleek vertical scrollbar bound to a GPUI [`UniformListScrollHandle`].
pub fn uniform_list_scrollbar(
    id: impl Into<ElementId>,
    handle: &UniformListScrollHandle,
    tokens: ThemeTokens,
) -> impl IntoElement {
    let base = handle.0.borrow().base_handle.clone();
    let bounds = base.bounds();
    let track_top = f32::from(bounds.origin.y);
    let view_h = f32::from(bounds.size.height);
    let max_y = f32::from(base.max_offset().y);
    let cur_y = (-f32::from(base.offset().y)).clamp(0.0, max_y.max(0.0));
    let apply: ApplyScrollFn = Rc::new(move |target_y| {
        let cur_x = base.offset().x;
        base.set_offset(point(cur_x, px(-target_y)));
    });
    render_bar(id, cur_y, max_y, track_top, view_h, tokens, apply)
}

/// Renders a sleek vertical scrollbar bound to a variable-height GPUI [`ListState`].
pub fn list_state_scrollbar(
    id: impl Into<ElementId>,
    state: &ListState,
    tokens: ThemeTokens,
) -> impl IntoElement {
    let bounds = state.viewport_bounds();
    let track_top = f32::from(bounds.origin.y);
    let view_h = f32::from(bounds.size.height);
    let max_y = f32::from(state.max_offset_for_scrollbar().y);
    let cur_y = (-f32::from(state.scroll_px_offset_for_scrollbar().y)).clamp(0.0, max_y.max(0.0));
    let state_drag = state.clone();
    let apply: ApplyScrollFn = Rc::new(move |target_y| {
        state_drag.set_offset_from_scrollbar(point(px(0.), px(-target_y)));
    });
    render_bar(id, cur_y, max_y, track_top, view_h, tokens, apply)
}

fn render_bar(
    id: impl Into<ElementId>,
    cur_y: f32,
    max_y: f32,
    track_top: f32,
    view_h: f32,
    tokens: ThemeTokens,
    apply: ApplyScrollFn,
) -> impl IntoElement {
    if max_y <= 1.0 || view_h <= 1.0 {
        return div().into_any_element();
    }
    let elem_id = id.into();
    let dragging = is_dragging(&elem_id);
    let (thumb_h, travel, thumb_top) = thumb_geometry(cur_y, max_y, view_h);
    let drag_id = elem_id.clone();

    div()
        .id(elem_id)
        .absolute()
        .top_0()
        .right_0()
        .bottom_0()
        .w(px(TRACK_W_PX))
        .flex()
        .justify_center()
        .cursor_pointer()
        .when(dragging, |s| s.bg(tokens.surface_sunken))
        .hover(|s| s.bg(tokens.surface_sunken))
        .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
            let pointer_y = f32::from(ev.position.y);
            let local_y = pointer_y - track_top;
            let on_thumb = local_y >= thumb_top && local_y <= thumb_top + thumb_h;
            // Preserve grab position when pressing the thumb; center when clicking track.
            let grab_offset = if on_thumb {
                local_y - thumb_top
            } else {
                thumb_h * 0.5
            };

            if !on_thumb {
                let target_y =
                    scroll_offset_for_pointer(pointer_y, track_top, grab_offset, travel, max_y);
                apply(target_y);
            }

            ACTIVE_DRAG.with(|slot| {
                *slot.borrow_mut() = Some(ScrollbarDrag {
                    id: drag_id.clone(),
                    track_top,
                    travel,
                    max_y,
                    grab_offset,
                    apply: Rc::clone(&apply),
                });
            });
            cx.stop_propagation();
            window.refresh();
        })
        .child(
            div()
                .absolute()
                .top(px(thumb_top))
                .w(px(if dragging {
                    THUMB_ACTIVE_W_PX
                } else {
                    THUMB_W_PX
                }))
                .h(px(thumb_h))
                .rounded(px(if dragging {
                    THUMB_ACTIVE_W_PX / 2.0
                } else {
                    THUMB_W_PX / 2.0
                }))
                .bg(if dragging {
                    tokens.accent
                } else {
                    tokens.text_disabled
                })
                .hover(|s| s.bg(tokens.text_secondary)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_geometry_and_drag_math_match_bounds() {
        let (thumb_h, travel, thumb_top) = thumb_geometry(500.0, 1000.0, 500.0);
        assert!((thumb_h - (500.0 / 1500.0 * 500.0)).abs() < 0.01);
        assert!((travel - (500.0 - thumb_h)).abs() < 0.01);
        assert!((thumb_top - travel * 0.5).abs() < 0.01);

        // Dragging from top to bottom maps smoothly across [0, max_y].
        let track_top = 120.0;
        let grab_offset = 10.0;
        assert_eq!(
            scroll_offset_for_pointer(
                track_top + grab_offset,
                track_top,
                grab_offset,
                travel,
                1000.0
            ),
            0.0
        );
        let at_mid = scroll_offset_for_pointer(
            track_top + travel * 0.5 + grab_offset,
            track_top,
            grab_offset,
            travel,
            1000.0,
        );
        assert!((at_mid - 500.0).abs() < 0.01);
        let at_end = scroll_offset_for_pointer(
            track_top + travel + grab_offset + 999.0,
            track_top,
            grab_offset,
            travel,
            1000.0,
        );
        assert_eq!(at_end, 1000.0);
    }
}
