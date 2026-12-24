//! Minimal, calm initial home screen displayed when no document tab is active.

use std::path::PathBuf;

use gpui::{Context, FontWeight, IntoElement, ScrollHandle, div, prelude::*, px};
use omniview_document_session::HistoryEntry;

use crate::components::scrollbar::vertical_scrollbar;
use crate::components::{badge, omniview_mark, primary_button, shell_button};
use crate::shell::OmniViewShell;
use crate::themes::ThemeTokens;
use crate::workspace::tabs::classify_extension;

/// Renders OmniView's quiet start screen with Open action, Pinned & Recent lists,
/// and drag-and-drop hint.
pub fn render_home_screen(
    shell: &OmniViewShell,
    welcome_scroll: &ScrollHandle,
    tokens: ThemeTokens,
    cx: &mut Context<OmniViewShell>,
) -> gpui::AnyElement {
    let pinned: Vec<HistoryEntry> = shell
        .state
        .favorite_entries
        .iter()
        .take(6)
        .cloned()
        .collect();
    let recent: Vec<HistoryEntry> = shell
        .state
        .recent_entries
        .iter()
        .filter(|r| !pinned.iter().any(|p| p.path == r.path))
        .take(8)
        .cloned()
        .collect();

    div()
        .relative()
        .flex_1()
        .size_full()
        .min_h(px(0.))
        .overflow_hidden()
        .bg(tokens.window_background)
        .child(
            div()
                .id("welcome-scroll")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(welcome_scroll)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .px_8()
                        .py_16()
                        .gap_7()
                        .when_some(shell.state.error_banner.clone(), |this, err| {
                            this.child(
                                div()
                                    .w_full()
                                    .max_w(px(580.))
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
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_3()
                                .child(omniview_mark(tokens, 46.0))
                                .child(
                                    div()
                                        .text_2xl()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_primary)
                                        .child("OmniView"),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(tokens.text_secondary)
                                        .child("Calm, offline-first reader for your documents."),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2p5()
                                        .pt_2()
                                        .child(primary_button(
                                            "welcome-open",
                                            "Open Document",
                                            tokens,
                                            cx.listener(|this, _ev, _w, cx| {
                                                this.prompt_open_file(cx);
                                            }),
                                        ))
                                        .child(shell_button(
                                            "welcome-palette",
                                            "Commands (Ctrl+K)",
                                            tokens,
                                            false,
                                            cx.listener(|this, _ev, _w, cx| {
                                                this.state.toggle_palette();
                                                cx.notify();
                                            }),
                                        )),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(tokens.text_disabled)
                                        .child("Drop a file anywhere in the window, or press Ctrl+O"),
                                )
                                .child(
                                    div()
                                        .pt_1()
                                        .text_xs()
                                        .text_color(tokens.text_disabled)
                                        .child(
                                            "PDF · DOCX · ODT · PPTX · XLSX · EPUB · Markdown · JSON · Images · CBZ",
                                        ),
                                ),
                        )
                        .when(!pinned.is_empty(), |this| {
                            this.child(render_history_card(
                                "Pinned",
                                pinned,
                                true,
                                "home-pinned",
                                tokens,
                                cx,
                            ))
                        })
                        .when(!recent.is_empty(), |this| {
                            this.child(render_history_card(
                                "Recent",
                                recent,
                                false,
                                "home-recent",
                                tokens,
                                cx,
                            ))
                        }),
                ),
        )
        .child(vertical_scrollbar("welcome-scrollbar", welcome_scroll, tokens))
        .into_any_element()
}

fn render_history_card(
    heading: &'static str,
    entries: Vec<HistoryEntry>,
    show_pin_mark: bool,
    id_prefix: &'static str,
    tokens: ThemeTokens,
    cx: &mut Context<OmniViewShell>,
) -> impl IntoElement {
    div()
        .flex_none()
        .w_full()
        .max_w(px(580.))
        .flex()
        .flex_col()
        .rounded(px(10.))
        .bg(tokens.paper)
        .border_1()
        .border_color(tokens.border_subtle)
        .overflow_hidden()
        .child(
            div()
                .px_4()
                .py_2()
                .border_b_1()
                .border_color(tokens.border_subtle)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tokens.text_secondary)
                .child(heading),
        )
        .children(entries.into_iter().enumerate().map(|(idx, entry)| {
            let path: PathBuf = entry.path.clone();
            let fmt_label = classify_extension(&path);
            let parent_hint = path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .map(ToOwned::to_owned);
            let display_name = if entry.exists {
                entry.display_name
            } else {
                format!("{} (missing)", entry.display_name)
            };

            div()
                .id((id_prefix, idx))
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .px_4()
                .py_2p5()
                .when(idx > 0, |this| {
                    this.border_t_1().border_color(tokens.border_subtle)
                })
                .cursor_pointer()
                .hover(|s| s.bg(tokens.surface_raised))
                .on_click(cx.listener(move |this, _ev, _w, cx| {
                    this.open_paths(std::slice::from_ref(&path), cx);
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w(px(0.))
                        .flex_1()
                        .when(show_pin_mark || entry.is_favorite, |this| {
                            this.child(
                                div()
                                    .flex_none()
                                    .text_xs()
                                    .text_color(tokens.accent)
                                    .child("★"),
                            )
                        })
                        .child(
                            div()
                                .min_w(px(0.))
                                .truncate()
                                .text_xs()
                                .text_color(if entry.exists {
                                    tokens.text_primary
                                } else {
                                    tokens.warning
                                })
                                .child(display_name),
                        )
                        .when_some(parent_hint, |this, folder| {
                            this.child(
                                div()
                                    .flex_none()
                                    .text_xs()
                                    .text_color(tokens.text_disabled)
                                    .child(folder),
                            )
                        }),
                )
                .child(badge(
                    fmt_label,
                    tokens.surface_sunken,
                    tokens.text_disabled,
                ))
        }))
}
