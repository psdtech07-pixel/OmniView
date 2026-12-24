//! Polished 3-zone OmniView Home screen:
//! - Left panel: Recent Documents (icons, timestamps, pin/unpin, Clear All, context menu)
//! - Main panel: Elevated light Welcome card with brand mark, format collage, and highlights
//! - Bottom strip: Horizontal Supported Formats showcase (genuinely supported formats only)

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    Context, FontWeight, IntoElement, MouseButton, ScrollHandle, div, prelude::*, px, rgb, rgba,
};
use omniview_document_session::HistoryEntry;

use crate::components::file_icons::{FileTypeKind, file_icon_for_path, file_type_icon};
use crate::components::scrollbar::vertical_scrollbar;
use crate::components::{omniview_mark, text_tooltip};
use crate::shell::OmniViewShell;
use crate::themes::ThemeTokens;

/// Renders the functional OmniView opening / Home experience.
pub fn render_home_screen(
    shell: &OmniViewShell,
    welcome_scroll: &ScrollHandle,
    tokens: ThemeTokens,
    cx: &mut Context<OmniViewShell>,
) -> gpui::AnyElement {
    let recents = merge_recent_and_pinned(shell);

    div()
        .flex_1()
        .size_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .flex()
        .flex_col()
        .bg(tokens.window_background)
        .overflow_hidden()
        // Upper 2-column area: Recent Documents (left) + Welcome Card (main)
        .child(
            div()
                .flex_1()
                .min_h(px(0.))
                .min_w(px(0.))
                .flex()
                .overflow_hidden()
                .child(render_recent_panel(
                    shell,
                    recents,
                    welcome_scroll,
                    tokens,
                    cx,
                ))
                .child(render_welcome_panel(shell, tokens, cx)),
        )
        // Bottom Supported Formats strip
        .child(render_supported_formats_strip(tokens))
        .into_any_element()
}

fn merge_recent_and_pinned(shell: &OmniViewShell) -> Vec<HistoryEntry> {
    let mut out = Vec::new();
    for entry in &shell.state.favorite_entries {
        out.push(entry.clone());
    }
    for entry in &shell.state.recent_entries {
        if !out.iter().any(|existing| existing.path == entry.path) {
            out.push(entry.clone());
        }
    }
    out
}

fn format_relative_time(unix_secs: i64) -> String {
    if unix_secs <= 0 {
        return "Recently".to_owned();
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(unix_secs);
    let delta = (now - unix_secs).max(0);
    if delta < 60 {
        "Just now".to_owned()
    } else if delta < 3600 {
        format!("{}m ago", delta / 60)
    } else if delta < 86_400 {
        format!("{}h ago", delta / 3600)
    } else if delta < 172_800 {
        "Yesterday".to_owned()
    } else {
        format!("{}d ago", delta / 86_400)
    }
}

fn render_recent_panel(
    shell: &OmniViewShell,
    entries: Vec<HistoryEntry>,
    scroll: &ScrollHandle,
    tokens: ThemeTokens,
    cx: &mut Context<OmniViewShell>,
) -> impl IntoElement {
    let has_unpinned = entries.iter().any(|e| !e.is_favorite);
    let open_menu_path = shell.state.home_context_menu_path.clone();

    div()
        .flex_none()
        .w(px(284.))
        .h_full()
        .min_h(px(0.))
        .flex()
        .flex_col()
        .bg(tokens.surface)
        .border_r_1()
        .border_color(tokens.border_subtle)
        // Panel header: Recent Documents + Clear All
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .justify_between()
                .px_4()
                .pt_4()
                .pb_3()
                .border_b_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child("Recent Documents"),
                )
                .when(has_unpinned, |this| {
                    this.child(
                        div()
                            .id("home-clear-recents")
                            .px_2()
                            .py_0p5()
                            .rounded(px(5.))
                            .text_xs()
                            .text_color(tokens.text_secondary)
                            .cursor_pointer()
                            .hover(|s| s.bg(tokens.surface_raised).text_color(tokens.danger))
                            .on_click(cx.listener(|this, _ev, _w, cx| {
                                this.state.clear_recent_history();
                                this.state.status_notice =
                                    Some("Cleared unpinned recent documents".to_owned());
                                cx.notify();
                            }))
                            .child("Clear All"),
                    )
                }),
        )
        // Scrollable Recent Documents list
        .child(
            div()
                .relative()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .overflow_hidden()
                .child(
                    div()
                        .id("home-recent-scroll")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(scroll)
                        .px_2p5()
                        .py_2p5()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .when(entries.is_empty(), |this| {
                            this.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .px_4()
                                    .py_12()
                                    .gap_2()
                                    .child(file_type_icon(FileTypeKind::Unknown, 34.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(tokens.text_secondary)
                                            .child("No recent documents yet"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(tokens.text_disabled)
                                            .child("Open or drop a file to get started."),
                                    ),
                            )
                        })
                        .children({
                            let mut rows = Vec::with_capacity(entries.len());
                            for (idx, entry) in entries.into_iter().enumerate() {
                                let menu_open = open_menu_path.as_ref() == Some(&entry.path);
                                rows.push(render_recent_row(idx, entry, menu_open, tokens, cx));
                            }
                            rows
                        }),
                )
                .child(vertical_scrollbar("home-recent-scrollbar", scroll, tokens)),
        )
}

fn render_recent_row(
    idx: usize,
    entry: HistoryEntry,
    menu_open: bool,
    tokens: ThemeTokens,
    cx: &mut Context<OmniViewShell>,
) -> impl IntoElement + use<> {
    let open_path: PathBuf = entry.path.clone();
    let pin_path: PathBuf = entry.path.clone();
    let menu_path: PathBuf = entry.path.clone();
    let ctx_open_path: PathBuf = entry.path.clone();
    let ctx_pin_path: PathBuf = entry.path.clone();
    let ctx_rm_path: PathBuf = entry.path.clone();

    let time_text = if entry.exists {
        format_relative_time(entry.last_opened_unix)
    } else {
        "Missing on disk".to_owned()
    };

    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .id(("home-recent-item", idx))
                .flex()
                .items_center()
                .gap_2p5()
                .px_2p5()
                .py_2()
                .rounded(px(8.))
                .bg(if menu_open {
                    tokens.surface_raised
                } else {
                    rgba(0x00000000)
                })
                .cursor_pointer()
                .hover(|s| s.bg(tokens.surface_raised))
                .on_click(cx.listener(move |this, _ev, _w, cx| {
                    this.state.home_context_menu_path = None;
                    this.open_paths(std::slice::from_ref(&open_path), cx);
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _ev, _w, cx| {
                        cx.stop_propagation();
                        this.state.home_context_menu_path = if menu_open {
                            None
                        } else {
                            Some(menu_path.clone())
                        };
                        cx.notify();
                    }),
                )
                .child(file_icon_for_path(&entry.path, 28.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .min_w(px(0.))
                                .truncate()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if entry.exists {
                                    tokens.text_primary
                                } else {
                                    tokens.warning
                                })
                                .child(entry.display_name.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(if entry.exists {
                                    tokens.text_disabled
                                } else {
                                    tokens.warning
                                })
                                .child(time_text),
                        ),
                )
                .child(
                    div()
                        .id(("home-pin-btn", idx))
                        .flex_none()
                        .px_1()
                        .py_0p5()
                        .rounded(px(4.))
                        .text_xs()
                        .text_color(if entry.is_favorite {
                            tokens.accent
                        } else {
                            tokens.text_disabled
                        })
                        .hover(|s| s.bg(tokens.paper).text_color(tokens.accent))
                        .tooltip(move |_w, cx| {
                            text_tooltip(
                                if entry.is_favorite {
                                    "Unpin document"
                                } else {
                                    "Pin document"
                                },
                                tokens,
                                cx,
                            )
                        })
                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                            cx.stop_propagation();
                            this.toggle_favorite_path(&pin_path, cx);
                        }))
                        .child(if entry.is_favorite { "★" } else { "☆" }),
                )
                .child(
                    div()
                        .id(("home-ctx-btn", idx))
                        .flex_none()
                        .px_1()
                        .py_0p5()
                        .rounded(px(4.))
                        .text_xs()
                        .text_color(tokens.text_disabled)
                        .hover(|s| s.bg(tokens.paper).text_color(tokens.text_primary))
                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                            cx.stop_propagation();
                            this.state.home_context_menu_path = if menu_open {
                                None
                            } else {
                                Some(entry.path.clone())
                            };
                            cx.notify();
                        }))
                        .child("⋯"),
                ),
        )
        // Inline context menu when opened via `⋯` or right-click
        .when(menu_open, |this| {
            this.child(
                div()
                    .mx_2()
                    .p_1()
                    .rounded(px(7.))
                    .bg(tokens.paper)
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(context_action(
                        ("home-ctx-open", idx),
                        "Open",
                        tokens.text_primary,
                        tokens,
                        cx.listener(move |this, _ev, _w, cx| {
                            this.state.home_context_menu_path = None;
                            this.open_paths(std::slice::from_ref(&ctx_open_path), cx);
                        }),
                    ))
                    .child(context_action(
                        ("home-ctx-pin", idx),
                        if entry.is_favorite { "Unpin" } else { "Pin" },
                        tokens.text_primary,
                        tokens,
                        cx.listener(move |this, _ev, _w, cx| {
                            this.state.home_context_menu_path = None;
                            this.toggle_favorite_path(&ctx_pin_path, cx);
                        }),
                    ))
                    .child(context_action(
                        ("home-ctx-rm", idx),
                        "Remove from Recent",
                        tokens.danger,
                        tokens,
                        cx.listener(move |this, _ev, _w, cx| {
                            this.state.remove_history_path(&ctx_rm_path);
                            cx.notify();
                        }),
                    )),
            )
        })
}

fn context_action(
    id: (&'static str, usize),
    label: &'static str,
    color: gpui::Rgba,
    tokens: ThemeTokens,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px_2p5()
        .py_1()
        .rounded(px(5.))
        .text_xs()
        .text_color(color)
        .cursor_pointer()
        .hover(|s| s.bg(tokens.surface_raised))
        .on_click(on_click)
        .child(label)
}

fn render_welcome_panel(
    shell: &OmniViewShell,
    tokens: ThemeTokens,
    cx: &mut Context<OmniViewShell>,
) -> impl IntoElement {
    // Deliberately luminous elevated card inside the calm dark/light workspace shell.
    let card_bg = rgb(0xf8fafc);
    let card_border = rgb(0xe2e8f0);
    let ink_primary = rgb(0x0f172a);
    let ink_secondary = rgb(0x475569);
    let ink_muted = rgb(0x64748b);
    let pill_bg = rgb(0xeef2ff);
    let pill_border = rgb(0xc7d2fe);
    let accent_indigo = rgb(0x4f46e5);

    div()
        .flex_1()
        .h_full()
        .min_w(px(0.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .p_8()
        .gap_4()
        .overflow_hidden()
        .when_some(shell.state.error_banner.clone(), |this, err| {
            this.child(
                div()
                    .w_full()
                    .max_w(px(760.))
                    .px_4()
                    .py_2p5()
                    .rounded(px(8.))
                    .bg(tokens.paper)
                    .border_1()
                    .border_color(tokens.danger)
                    .text_xs()
                    .text_color(tokens.danger)
                    .child(err),
            )
        })
        .child(
            div()
                .w_full()
                .max_w(px(760.))
                .rounded(px(18.))
                .bg(card_bg)
                .border_1()
                .border_color(card_border)
                .p_8()
                .flex()
                .flex_col()
                .gap_7()
                // Hero header + decorative format collage
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_6()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .flex()
                                .flex_col()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_3()
                                        .child(omniview_mark(tokens, 52.0))
                                        .child(
                                            div()
                                                .px_2p5()
                                                .py_1()
                                                .rounded(px(99.))
                                                .bg(pill_bg)
                                                .border_1()
                                                .border_color(pill_border)
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(accent_indigo)
                                                .child("v0.1.0 · Offline-First"),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_2xl()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(ink_primary)
                                        .child("Welcome to OmniView"),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(ink_secondary)
                                        .child("Your all-in-one document viewer"),
                                )
                                .child(
                                    div()
                                        .pt_2()
                                        .flex()
                                        .items_center()
                                        .gap_2p5()
                                        .child(
                                            div()
                                                .id("home-open-file")
                                                .px_4()
                                                .py_2()
                                                .rounded(px(8.))
                                                .bg(accent_indigo)
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(0xffffff))
                                                .cursor_pointer()
                                                .hover(|s| s.bg(rgb(0x4338ca)))
                                                .on_click(cx.listener(|this, _ev, _w, cx| {
                                                    this.prompt_open_file(cx);
                                                }))
                                                .child("Open File"),
                                        )
                                        .child(
                                            div()
                                                .id("home-commands")
                                                .px_3p5()
                                                .py_2()
                                                .rounded(px(8.))
                                                .bg(rgb(0xffffff))
                                                .border_1()
                                                .border_color(card_border)
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(ink_primary)
                                                .cursor_pointer()
                                                .hover(|s| s.bg(rgb(0xf1f5f9)))
                                                .on_click(cx.listener(|this, _ev, _w, cx| {
                                                    this.state.toggle_palette();
                                                    cx.notify();
                                                }))
                                                .child("Commands (Ctrl+K)"),
                                        ),
                                )
                                .child(
                                    div().text_xs().text_color(ink_muted).child(
                                        "Or drop any supported file anywhere in this window",
                                    ),
                                ),
                        )
                        // Visual collage of real document-format icons
                        .child(
                            div()
                                .flex_none()
                                .p_4()
                                .rounded(px(14.))
                                .bg(rgb(0xeef2ff))
                                .border_1()
                                .border_color(rgb(0xe0e7ff))
                                .flex()
                                .flex_col()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2p5()
                                        .child(file_type_icon(FileTypeKind::Pdf, 48.0))
                                        .child(file_type_icon(FileTypeKind::Docx, 54.0))
                                        .child(file_type_icon(FileTypeKind::Xlsx, 48.0)),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2p5()
                                        .child(file_type_icon(FileTypeKind::Pptx, 44.0))
                                        .child(file_type_icon(FileTypeKind::Epub, 48.0))
                                        .child(file_type_icon(FileTypeKind::Markdown, 44.0)),
                                ),
                        ),
                )
                // Feature highlights row
                .child(
                    div()
                        .pt_5()
                        .border_t_1()
                        .border_color(card_border)
                        .flex()
                        .gap_4()
                        .child(feature_pill(
                            "⚡",
                            "Fast & Lightweight",
                            "Native Rust + GPUI shell with bounded caches.",
                            ink_primary,
                            ink_secondary,
                        ))
                        .child(feature_pill(
                            "✈",
                            "100% Offline",
                            "Works locally with zero cloud conversion or accounts.",
                            ink_primary,
                            ink_secondary,
                        ))
                        .child(feature_pill(
                            "🛡",
                            "Privacy First",
                            "No telemetry, no scripts, safe archive limits.",
                            ink_primary,
                            ink_secondary,
                        )),
                ),
        )
}

fn feature_pill(
    icon: &'static str,
    title: &'static str,
    desc: &'static str,
    ink_primary: gpui::Rgba,
    ink_secondary: gpui::Rgba,
) -> impl IntoElement {
    div()
        .flex_1()
        .min_w(px(0.))
        .p_3()
        .rounded(px(10.))
        .bg(rgb(0xffffff))
        .border_1()
        .border_color(rgb(0xe2e8f0))
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink_primary)
                .child(icon)
                .child(title),
        )
        .child(div().text_xs().text_color(ink_secondary).child(desc))
}

fn render_supported_formats_strip(tokens: ThemeTokens) -> impl IntoElement {
    div()
        .flex_none()
        .w_full()
        .bg(tokens.surface)
        .border_t_1()
        .border_color(tokens.border_subtle)
        .px_5()
        .py_3()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_secondary)
                        .child("Supported Formats"),
                )
                .child(div().text_xs().text_color(tokens.text_disabled).child(
                    "ODP uses built-in slide view · SVG opens as XML · CBR not yet supported",
                )),
        )
        .child(
            div()
                .id("home-formats-strip")
                .w_full()
                .overflow_x_scroll()
                .flex()
                .items_center()
                .gap_2()
                .children(
                    FileTypeKind::HOME_SUPPORTED_FORMATS
                        .iter()
                        .copied()
                        .enumerate()
                        .map(|(idx, kind)| {
                            div()
                                .id(("home-fmt", idx))
                                .flex_none()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_1()
                                .px_2()
                                .py_1p5()
                                .rounded(px(8.))
                                .bg(tokens.surface_sunken)
                                .border_1()
                                .border_color(tokens.border_subtle)
                                .tooltip(move |_w, cx| {
                                    text_tooltip(kind.display_name(), tokens, cx)
                                })
                                .child(file_type_icon(kind, 32.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(tokens.text_secondary)
                                        .child(kind.label()),
                                )
                        }),
                ),
        )
}
