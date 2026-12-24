//! Reusable GPUI UI primitives for OmniView's calm document-viewer shell.

pub mod file_icons;
pub mod scrollbar;
pub mod selectable_text;

use gpui::{
    App, BoxShadow, ClickEvent, Context, ElementId, IntoElement, KeyDownEvent, SharedString,
    Window, div, point, prelude::*, px, rgba,
};
use omniview_document_editor::TextEditor;

use crate::themes::ThemeTokens;

struct TextTooltip {
    text: SharedString,
    tokens: ThemeTokens,
}

impl gpui::Render for TextTooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded(px(5.))
            .bg(self.tokens.paper)
            .border_1()
            .border_color(self.tokens.border_subtle)
            .text_xs()
            .text_color(self.tokens.text_primary)
            .child(self.text.clone())
    }
}

/// Builds a compact theme-aware tooltip view for GPUI `.tooltip(...)`.
pub fn text_tooltip(
    text: impl Into<SharedString>,
    tokens: ThemeTokens,
    cx: &mut App,
) -> gpui::AnyView {
    let text = text.into();
    cx.new(|_| TextTooltip { text, tokens }).into()
}

/// Soft elevation shadow for PDF and Markdown document sheets resting on the desk canvas.
pub fn page_shadow(tokens: ThemeTokens) -> Vec<BoxShadow> {
    let dark = tokens.window_background.r < 0.4;
    vec![
        BoxShadow {
            color: if dark {
                rgba(0x00000066).into()
            } else {
                rgba(0x1c1b1822).into()
            },
            offset: point(px(0.), px(6.)),
            blur_radius: px(18.),
            spread_radius: px(0.),
            inset: false,
        },
        BoxShadow {
            color: if dark {
                rgba(0x00000040).into()
            } else {
                rgba(0x1c1b1814).into()
            },
            offset: point(px(0.), px(1.)),
            blur_radius: px(3.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

/// Compact square icon button with a native hover tooltip.
pub fn icon_button(
    id: impl Into<ElementId>,
    glyph: impl Into<String>,
    tip: &'static str,
    tokens: ThemeTokens,
    active: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(28.))
        .h(px(26.))
        .rounded(px(6.))
        .bg(if active {
            tokens.accent_soft
        } else {
            gpui::rgba(0x00000000)
        })
        .text_sm()
        .text_color(if active {
            tokens.accent
        } else {
            tokens.text_secondary
        })
        .cursor_pointer()
        .tooltip(move |_w, cx| {
            cx.new(|_| TextTooltip {
                text: tip.into(),
                tokens,
            })
            .into()
        })
        .hover(|style| {
            style
                .bg(tokens.surface_raised)
                .text_color(tokens.text_primary)
        })
        .active(|style| style.opacity(0.8))
        .on_click(on_click)
        .child(glyph.into())
}

/// Single tooltipped segment inside a [`pill_group`].
pub fn segment_icon_button(
    id: impl Into<ElementId>,
    label: impl Into<String>,
    tip: &'static str,
    tokens: ThemeTokens,
    active: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(24.))
        .px_2p5()
        .rounded(px(5.))
        .bg(if active {
            tokens.paper
        } else {
            gpui::rgba(0x00000000)
        })
        .when(active, |this| {
            this.border_1().border_color(tokens.border_subtle)
        })
        .text_xs()
        .text_color(if active {
            tokens.text_primary
        } else {
            tokens.text_secondary
        })
        .cursor_pointer()
        .tooltip(move |_w, cx| {
            cx.new(|_| TextTooltip {
                text: tip.into(),
                tokens,
            })
            .into()
        })
        .hover(|style| {
            if active {
                style
            } else {
                style
                    .bg(tokens.surface_raised)
                    .text_color(tokens.text_primary)
            }
        })
        .active(|style| style.opacity(0.8))
        .on_click(on_click)
        .child(label.into())
}

/// Applies a GPUI key event to a [`TextEditor`]. Returns `(handled, content_changed)`.
pub fn apply_editor_key(editor: &mut TextEditor, event: &KeyDownEvent) -> (bool, bool) {
    let mods = &event.keystroke.modifiers;
    if mods.control || mods.alt || mods.platform {
        return (false, false);
    }
    match event.keystroke.key.as_str() {
        "backspace" => (true, editor.backspace()),
        "delete" => (true, editor.delete_forward()),
        "enter" => (true, editor.insert_newline_auto_indent()),
        "tab" => (true, editor.insert_at_cursor("  ")),
        "space" => (true, editor.insert_at_cursor(" ")),
        "left" => {
            editor.move_left();
            (true, false)
        }
        "right" => {
            editor.move_right();
            (true, false)
        }
        "up" => {
            editor.move_up();
            (true, false)
        }
        "down" => {
            editor.move_down();
            (true, false)
        }
        "pageup" => {
            editor.move_page(-20);
            (true, false)
        }
        "pagedown" => {
            editor.move_page(20);
            (true, false)
        }
        "home" => {
            editor.move_home();
            (true, false)
        }
        "end" => {
            editor.move_end();
            (true, false)
        }
        other => {
            let text = event
                .keystroke
                .key_char
                .as_deref()
                .or(if other.chars().count() == 1 {
                    Some(other)
                } else {
                    None
                });
            if let Some(s) = text
                && !s.is_empty()
                && s.chars().all(|c| !c.is_control())
            {
                (true, editor.insert_at_cursor(s))
            } else {
                (false, false)
            }
        }
    }
}

/// Inserts a visible caret marker `▏` at 1-based `col` inside `line` for edit mode.
pub fn with_caret(line: &str, col_1_based: usize) -> String {
    let mut chars = line.chars();
    let mut out = String::with_capacity(line.len() + 4);
    for _ in 1..col_1_based {
        if let Some(ch) = chars.next() {
            out.push(ch);
        } else {
            break;
        }
    }
    out.push('▏');
    out.extend(chars);
    out
}

/// Minimal geometric document-page mark representing OmniView.
/// Renders the official OmniView brand mark embedded at compile time (works without repo files).
pub fn omniview_mark(tokens: ThemeTokens, size_px: f32) -> impl IntoElement {
    use std::sync::{Arc, OnceLock};

    static LOGO_IMAGE: OnceLock<Option<Arc<gpui::RenderImage>>> = OnceLock::new();
    let cached = LOGO_IMAGE.get_or_init(|| {
        let png = include_bytes!("../../../../assets/icons/hicolor/128x128/apps/omniview.png");
        let decoded = omniview_format_media::decode_image_bytes(
            png,
            0,
            &omniview_document_security::SecurityLimits::default(),
        )
        .ok()?;
        crate::views::media::decoded_to_render_image(&decoded)
    });

    if let Some(image) = cached.clone() {
        return gpui::img(image)
            .flex_none()
            .w(px(size_px))
            .h(px(size_px))
            .into_any_element();
    }

    // Minimal geometric fallback if decoding ever fails.
    div()
        .flex_none()
        .w(px(size_px))
        .h(px(size_px))
        .rounded(px((size_px * 0.22).max(3.0)))
        .bg(tokens.accent)
        .into_any_element()
}

/// Recessed pill container grouping closely related view/zoom controls.
pub fn pill_group(tokens: ThemeTokens) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .p(px(2.))
        .gap(px(1.))
        .rounded(px(7.))
        .bg(tokens.surface_sunken)
        .border_1()
        .border_color(tokens.border_subtle)
}

/// Single segment inside a [`pill_group`]; lifts onto `paper` when active.
pub fn segment_button(
    id: impl Into<ElementId>,
    label: impl Into<String>,
    tokens: ThemeTokens,
    active: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(24.))
        .px_2p5()
        .rounded(px(5.))
        .bg(if active {
            tokens.paper
        } else {
            gpui::rgba(0x00000000)
        })
        .when(active, |this| {
            this.border_1().border_color(tokens.border_subtle)
        })
        .text_xs()
        .text_color(if active {
            tokens.text_primary
        } else {
            tokens.text_secondary
        })
        .cursor_pointer()
        .hover(|style| {
            if active {
                style
            } else {
                style
                    .bg(tokens.surface_raised)
                    .text_color(tokens.text_primary)
            }
        })
        .active(|style| style.opacity(0.8))
        .on_click(on_click)
        .child(label.into())
}

/// Primary accent-filled pill button for high-intent actions (`Open Document`, `Save`).
pub fn primary_button(
    id: impl Into<ElementId>,
    label: impl Into<String>,
    tokens: ThemeTokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(30.))
        .px_3p5()
        .rounded(px(7.))
        .bg(tokens.accent)
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(tokens.on_accent)
        .cursor_pointer()
        .hover(|style| style.opacity(0.9))
        .active(|style| style.opacity(0.8))
        .on_click(on_click)
        .child(label.into())
}

/// Compact primary pill used inside the document contextual bar (e.g. unsaved `Save`).
pub fn compact_primary_button(
    id: impl Into<ElementId>,
    label: impl Into<String>,
    tokens: ThemeTokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(26.))
        .px_2p5()
        .rounded(px(6.))
        .bg(tokens.accent)
        .text_xs()
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(tokens.on_accent)
        .cursor_pointer()
        .hover(|style| style.opacity(0.9))
        .active(|style| style.opacity(0.8))
        .on_click(on_click)
        .child(label.into())
}

/// Minimal borderless ghost button with subtle hover and active background.
pub fn ghost_button(
    id: impl Into<ElementId>,
    label: impl Into<String>,
    tokens: ThemeTokens,
    active: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(26.))
        .px_2()
        .rounded(px(6.))
        .bg(if active {
            tokens.surface_raised
        } else {
            gpui::rgba(0x00000000)
        })
        .text_xs()
        .text_color(if active {
            tokens.text_primary
        } else {
            tokens.text_secondary
        })
        .cursor_pointer()
        .hover(|style| {
            style
                .bg(tokens.surface_raised)
                .text_color(tokens.text_primary)
        })
        .active(|style| style.opacity(0.8))
        .on_click(on_click)
        .child(label.into())
}

/// Renders a compact bordered control button for welcome/empty/error states.
pub fn shell_button(
    id: impl Into<ElementId>,
    label: impl Into<String>,
    tokens: ThemeTokens,
    active: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(30.))
        .px_3()
        .rounded(px(7.))
        .border_1()
        .border_color(if active {
            tokens.accent
        } else {
            tokens.border_subtle
        })
        .bg(if active {
            tokens.accent_soft
        } else {
            tokens.paper
        })
        .text_xs()
        .text_color(if active {
            tokens.accent
        } else {
            tokens.text_primary
        })
        .cursor_pointer()
        .hover(|style| style.bg(tokens.surface_raised))
        .active(|style| style.opacity(0.85))
        .on_click(on_click)
        .child(label.into())
}

/// Clean popover menu row with optional trailing shortcut hint.
pub fn menu_row(
    id: impl Into<ElementId>,
    label: impl Into<String>,
    shortcut: &'static str,
    tokens: ThemeTokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .w_full()
        .px_2p5()
        .py_1p5()
        .rounded(px(5.))
        .text_xs()
        .text_color(tokens.text_primary)
        .cursor_pointer()
        .hover(|style| style.bg(tokens.surface_raised))
        .on_click(on_click)
        .child(label.into())
        .when(!shortcut.is_empty(), |this| {
            this.child(div().text_color(tokens.text_disabled).child(shortcut))
        })
}

/// Renders a compact muted badge (e.g. PDF, MD, Missing).
pub fn badge(label: impl Into<String>, bg: gpui::Rgba, fg: gpui::Rgba) -> impl IntoElement {
    div()
        .flex_none()
        .px_1p5()
        .py_0p5()
        .rounded(px(4.))
        .bg(bg)
        .text_xs()
        .text_color(fg)
        .child(label.into())
}

/// Formats a byte count cleanly for status/metadata display.
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;

    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_human_readable_sizes() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
    }
}
