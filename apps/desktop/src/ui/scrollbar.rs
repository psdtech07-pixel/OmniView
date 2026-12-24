//! Minimal, Papers-inspired vertical scrollbar overlay for all OmniView viewers.
//!
//! Supports `ScrollHandle`, `UniformListScrollHandle`, and variable-height `ListState`
//! without interfering with wheel scrolling or PDF text selection.

use gpui::{
    ElementId, IntoElement, ListState, MouseButton, ScrollHandle, UniformListScrollHandle, div,
    point, prelude::*, px,
};

use crate::themes::ThemeTokens;

const TRACK_W_PX: f32 = 12.0;
const THUMB_W_PX: f32 = 6.0;
const MIN_THUMB_PX: f32 = 28.0;

/// Renders a sleek vertical scrollbar bound to a standard GPUI [`ScrollHandle`].
pub fn vertical_scrollbar(
    id: impl Into<ElementId>,
    handle: &ScrollHandle,
    tokens: ThemeTokens,
) -> impl IntoElement {
    let max_y = f32::from(handle.max_offset().y);
    let view_h = f32::from(handle.bounds().size.height);
    let cur_y = (-f32::from(handle.offset().y)).clamp(0.0, max_y.max(0.0));
    let handle_click = handle.clone();
    render_bar(id, cur_y, max_y, view_h, tokens, move |target_y| {
        let cur_x = handle_click.offset().x;
        handle_click.set_offset(point(cur_x, px(-target_y)));
    })
}

/// Renders a sleek vertical scrollbar bound to a GPUI [`UniformListScrollHandle`].
pub fn uniform_list_scrollbar(
    id: impl Into<ElementId>,
    handle: &UniformListScrollHandle,
    tokens: ThemeTokens,
) -> impl IntoElement {
    let base = handle.0.borrow().base_handle.clone();
    let max_y = f32::from(base.max_offset().y);
    let view_h = f32::from(base.bounds().size.height);
    let cur_y = (-f32::from(base.offset().y)).clamp(0.0, max_y.max(0.0));
    render_bar(id, cur_y, max_y, view_h, tokens, move |target_y| {
        let cur_x = base.offset().x;
        base.set_offset(point(cur_x, px(-target_y)));
    })
}

/// Renders a sleek vertical scrollbar bound to a variable-height GPUI [`ListState`].
pub fn list_state_scrollbar(
    id: impl Into<ElementId>,
    state: &ListState,
    tokens: ThemeTokens,
) -> impl IntoElement {
    let max_y = f32::from(state.max_offset_for_scrollbar().y);
    let view_h = f32::from(state.viewport_bounds().size.height);
    let cur_y = (-f32::from(state.scroll_px_offset_for_scrollbar().y)).clamp(0.0, max_y.max(0.0));
    let state_click = state.clone();
    render_bar(id, cur_y, max_y, view_h, tokens, move |target_y| {
        state_click.set_offset_from_scrollbar(point(px(0.), px(-target_y)));
    })
}

fn render_bar(
    id: impl Into<ElementId>,
    cur_y: f32,
    max_y: f32,
    view_h: f32,
    tokens: ThemeTokens,
    on_jump: impl Fn(f32) + 'static,
) -> impl IntoElement {
    if max_y <= 1.0 || view_h <= 1.0 {
        return div().into_any_element();
    }
    let total_h = max_y + view_h;
    let thumb_h = ((view_h / total_h) * view_h).max(MIN_THUMB_PX).min(view_h);
    let travel = (view_h - thumb_h).max(0.0);
    let ratio = (cur_y / max_y).clamp(0.0, 1.0);
    let thumb_top = ratio * travel;

    div()
        .id(id)
        .absolute()
        .top_0()
        .right_0()
        .bottom_0()
        .w(px(TRACK_W_PX))
        .flex()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(tokens.surface_sunken))
        .on_mouse_down(MouseButton::Left, move |ev, _window, cx| {
            let local_y = f32::from(ev.position.y);
            // Approximate click ratio against visible track height.
            let click_ratio = ((local_y - 84.0) / view_h).clamp(0.0, 1.0);
            on_jump(click_ratio * max_y);
            cx.stop_propagation();
        })
        .child(
            div()
                .absolute()
                .top(px(thumb_top))
                .w(px(THUMB_W_PX))
                .h(px(thumb_h))
                .rounded(px(THUMB_W_PX / 2.0))
                .bg(tokens.text_disabled)
                .hover(|s| s.bg(tokens.text_secondary)),
        )
        .into_any_element()
}
