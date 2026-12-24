//! Contextual, resizable navigation sidebar inspired by GNOME Papers and KDE Okular.
//!
//! Displays only the sections relevant to the active document:
//! - Markdown: `Contents` (hierarchical outline) | `Library` (Open, Pinned, Recent)
//! - PDF (ready for Phase D): `Pages` | `Contents` | `Marks` | `Notes` | `Library`
//! - Structured / Empty: `Library`

use std::path::PathBuf;

use gpui::{
    Context, CursorStyle, FontWeight, IntoElement, MouseButton, div, img, prelude::*, px, rgb,
};
use omniview_platform::AppPaths;

use crate::components::{badge, ghost_button, text_tooltip};
use crate::shell::OmniViewShell;
use crate::themes::ThemeTokens;
use crate::views::media::schedule_comic_prefetches;
use crate::views::pdf::schedule_pdf_prefetches;
use crate::workspace::SidebarSection;

/// Builds the left contextual sidebar with a drag-resizable right divider.
pub fn render_sidebar(
    shell: &OmniViewShell,
    tokens: ThemeTokens,
    cx: &mut Context<OmniViewShell>,
) -> impl IntoElement {
    let sections = shell.state.available_sidebar_sections();
    let active_section = shell.state.effective_sidebar_section();
    let width = shell.state.sidebar_width;

    let body = match active_section {
        SidebarSection::Contents => render_contents_view(shell, tokens, cx).into_any_element(),
        SidebarSection::Library => render_library_view(shell, tokens, cx).into_any_element(),
        SidebarSection::Thumbnails => render_thumbnails_view(shell, tokens, cx).into_any_element(),
        SidebarSection::Bookmarks => render_bookmarks_view(shell, tokens, cx).into_any_element(),
        SidebarSection::Annotations => {
            render_annotations_view(shell, tokens, cx).into_any_element()
        }
    };

    div()
        .flex()
        .flex_none()
        .h_full()
        .min_h(px(0.))
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .w(px(width))
                .h_full()
                .min_h(px(0.))
                .overflow_hidden()
                .bg(tokens.surface)
                .child(render_section_header(
                    &sections,
                    active_section,
                    width,
                    tokens,
                    cx,
                ))
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .w_full()
                        .min_h(px(0.))
                        .overflow_hidden()
                        .child(
                            div()
                                .id("sidebar-scroll")
                                .size_full()
                                .overflow_y_scroll()
                                .track_scroll(&shell.sidebar_scroll)
                                .child(body),
                        )
                        .child(crate::components::scrollbar::vertical_scrollbar(
                            "sidebar-scrollbar",
                            &shell.sidebar_scroll,
                            tokens,
                        )),
                )
                .child(
                    div()
                        .flex_none()
                        .px_3p5()
                        .py_2()
                        .border_t_1()
                        .border_color(tokens.border_subtle)
                        .text_xs()
                        .text_color(tokens.text_disabled)
                        .child(format!(
                            "{} · {}",
                            AppPaths::platform_name(),
                            if shell.state.paths_ready {
                                "Local"
                            } else {
                                "Session only"
                            }
                        )),
                ),
        )
        // Drag-resize divider on the right edge of the sidebar.
        .child(
            div()
                .id("sidebar-resizer")
                .flex_none()
                .w(px(4.))
                .h_full()
                .cursor(CursorStyle::ResizeLeftRight)
                .bg(tokens.border_subtle)
                .opacity(if shell.state.resizing_sidebar {
                    1.0
                } else {
                    0.55
                })
                .hover(|s| s.bg(tokens.accent).opacity(0.9))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _ev, _w, cx| {
                        this.state.resizing_sidebar = true;
                        cx.notify();
                    }),
                ),
        )
}

fn render_section_header(
    sections: &[SidebarSection],
    active: SidebarSection,
    sidebar_width: f32,
    tokens: ThemeTokens,
    cx: &mut Context<OmniViewShell>,
) -> impl IntoElement {
    if sections.len() <= 1 {
        return div()
            .flex_none()
            .flex()
            .items_center()
            .h(px(36.))
            .px_3p5()
            .border_b_1()
            .border_color(tokens.border_subtle)
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tokens.text_secondary)
            .child(sections[0].label())
            .into_any_element();
    }

    // Switch cleanly from text labels to icon tabs with tooltips when the sidebar is narrow.
    let compact = sections.len() > 2 && sidebar_width < 305.0;

    div()
        .flex_none()
        .flex()
        .items_center()
        .h(px(38.))
        .px_2p5()
        .border_b_1()
        .border_color(tokens.border_subtle)
        .child(
            div()
                .flex()
                .flex_1()
                .min_w(px(0.))
                .items_center()
                .p(px(2.))
                .gap(px(2.))
                .rounded(px(7.))
                .bg(tokens.surface_sunken)
                .children(sections.iter().copied().map(|section| {
                    let is_active = section == active;
                    let tip = section.label();
                    div()
                        .id(("sidebar-sec", section as usize))
                        .flex()
                        .flex_1()
                        .min_w(px(0.))
                        .items_center()
                        .justify_center()
                        .h(px(24.))
                        .px_1p5()
                        .rounded(px(5.))
                        .bg(if is_active {
                            tokens.paper
                        } else {
                            gpui::rgba(0x00000000)
                        })
                        .when(is_active, |this| {
                            this.border_1().border_color(tokens.border_subtle)
                        })
                        .when(compact, |this| this.text_sm())
                        .when(!compact, |this| this.text_xs())
                        .font_weight(if is_active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if is_active {
                            tokens.text_primary
                        } else {
                            tokens.text_secondary
                        })
                        .cursor_pointer()
                        .when(compact, |this| {
                            this.tooltip(move |_w, cx| text_tooltip(tip, tokens, cx))
                        })
                        .hover(|s| {
                            if is_active {
                                s
                            } else {
                                s.bg(tokens.surface_raised).text_color(tokens.text_primary)
                            }
                        })
                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                            this.state.sidebar_section = section;
                            cx.notify();
                        }))
                        .child(if compact {
                            section.icon()
                        } else {
                            section.label()
                        })
                })),
        )
        .into_any_element()
}

fn render_contents_view(
    shell: &OmniViewShell,
    tokens: ThemeTokens,
    cx: &mut Context<OmniViewShell>,
) -> impl IntoElement {
    let outline_items = shell
        .state
        .active_pdf()
        .map(|pdf| pdf.info.outline.clone())
        .or_else(|| shell.state.active_markdown().map(|md| md.outline.clone()))
        .or_else(|| {
            shell
                .state
                .active_office()
                .map(|off| off.doc.outline().to_vec())
        })
        .or_else(|| shell.state.active_ebook().map(|b| b.doc.outline.clone()))
        .unwrap_or_default();
    let is_pdf = shell.state.active_pdf().is_some();

    let mut rows = Vec::new();
    let mut counter = 0usize;
    collect_outline_rows(
        &outline_items,
        0,
        is_pdf,
        tokens,
        &mut counter,
        &mut rows,
        cx,
    );

    div()
        .w_full()
        .flex()
        .flex_col()
        .px_2p5()
        .py_3()
        .gap_0p5()
        .when(rows.is_empty(), |this| {
            this.child(
                div()
                    .px_2()
                    .py_3()
                    .text_xs()
                    .text_color(tokens.text_disabled)
                    .child("No outline entries in this document."),
            )
        })
        .children(rows)
}

fn collect_outline_rows(
    items: &[omniview_document_model::OutlineItem],
    depth: usize,
    is_pdf: bool,
    tokens: ThemeTokens,
    counter: &mut usize,
    out: &mut Vec<gpui::AnyElement>,
    cx: &mut Context<OmniViewShell>,
) {
    for item in items {
        let idx = *counter;
        *counter += 1;
        let page_idx = item.page_index.unwrap_or(0);
        let indent = px((depth.min(4) as f32) * 12.0 + 8.0);
        out.push(
            div()
                .id(("outline-item", idx))
                .flex_none()
                .w_full()
                .pl(indent)
                .pr_2()
                .py_1()
                .rounded(px(5.))
                .text_xs()
                .font_weight(if depth == 0 {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if depth <= 1 {
                    tokens.text_primary
                } else {
                    tokens.text_secondary
                })
                .cursor_pointer()
                .hover(|s| s.bg(tokens.surface_raised).text_color(tokens.text_primary))
                .on_click(cx.listener(move |this, _ev, _w, cx| {
                    if is_pdf {
                        if let Some(tab_id) = this.state.active_tab().map(|t| t.id) {
                            if let Some(pdf) = this.state.active_pdf_mut() {
                                pdf.go_to_page(page_idx, true);
                            }
                            schedule_pdf_prefetches(this, tab_id, cx);
                            cx.notify();
                        }
                    } else if let Some(book) = this.state.active_ebook_mut() {
                        book.go_to_chapter(page_idx);
                        cx.notify();
                    } else if let Some(md) = this.state.active_markdown() {
                        md.jump_to_source_line(page_idx + 1);
                        cx.notify();
                    }
                }))
                .child(item.title.clone())
                .into_any_element(),
        );
        if !item.children.is_empty() {
            collect_outline_rows(&item.children, depth + 1, is_pdf, tokens, counter, out, cx);
        }
    }
}

fn render_library_view(
    shell: &OmniViewShell,
    tokens: ThemeTokens,
    cx: &mut Context<OmniViewShell>,
) -> impl IntoElement {
    let active_idx = shell.state.tabs.active_index();

    div()
        .w_full()
        .flex()
        .flex_col()
        .px_2p5()
        .py_3()
        .gap_5()
        .child(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(section_label("Open", tokens))
                .when(shell.state.tabs.tabs().is_empty(), |this| {
                    this.child(
                        div()
                            .px_2()
                            .py_1()
                            .text_xs()
                            .text_color(tokens.text_disabled)
                            .child("Nothing open yet"),
                    )
                })
                .children(
                    shell
                        .state
                        .tabs
                        .tabs()
                        .iter()
                        .enumerate()
                        .map(|(idx, tab)| {
                            let is_active = active_idx == Some(idx);
                            let is_dirty = shell.state.tab_is_dirty(tab.id);
                            div()
                                .id(("sidebar-tab", idx))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .px_2()
                                .py_1p5()
                                .rounded(px(6.))
                                .bg(if is_active {
                                    tokens.paper
                                } else {
                                    gpui::rgba(0x00000000)
                                })
                                .when(is_active, |this| {
                                    this.border_1().border_color(tokens.border_subtle)
                                })
                                .cursor_pointer()
                                .hover(|s| {
                                    if is_active {
                                        s
                                    } else {
                                        s.bg(tokens.surface_raised)
                                    }
                                })
                                .on_click(cx.listener(move |this, _ev, _w, cx| {
                                    this.select_tab(idx, cx);
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .min_w(px(0.))
                                        .flex_1()
                                        .when(is_dirty, |this| {
                                            this.child(
                                                div()
                                                    .flex_none()
                                                    .size(px(6.))
                                                    .rounded(px(3.))
                                                    .bg(tokens.warning),
                                            )
                                        })
                                        .child(crate::components::file_icons::file_icon_for_path(
                                            &tab.path, 16.0,
                                        ))
                                        .child(
                                            div()
                                                .min_w(px(0.))
                                                .flex_1()
                                                .overflow_hidden()
                                                .text_xs()
                                                .text_color(if is_active {
                                                    tokens.text_primary
                                                } else {
                                                    tokens.text_secondary
                                                })
                                                .truncate()
                                                .child(tab.title.clone()),
                                        ),
                                )
                                .child(badge(
                                    if tab.exists { tab.format_label } else { "!" },
                                    if tab.exists {
                                        tokens.surface_sunken
                                    } else {
                                        tokens.warning
                                    },
                                    if tab.exists {
                                        tokens.text_disabled
                                    } else {
                                        tokens.paper
                                    },
                                ))
                        }),
                ),
        )
        .when(!shell.state.favorite_entries.is_empty(), |this| {
            this.child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(section_label("Pinned", tokens))
                    .children(shell.state.favorite_entries.iter().enumerate().map(
                        |(idx, entry)| {
                            let open_path: PathBuf = entry.path.clone();
                            let fav_path: PathBuf = entry.path.clone();
                            history_row(
                                ("fav", idx),
                                &entry.path,
                                entry.display_name.clone(),
                                entry.exists,
                                true,
                                tokens,
                                cx.listener(move |this, _ev, _w, cx| {
                                    this.open_paths(std::slice::from_ref(&open_path), cx);
                                }),
                                cx.listener(move |this, _ev, _w, cx| {
                                    this.toggle_favorite_path(&fav_path, cx);
                                }),
                            )
                        },
                    )),
            )
        })
        .child(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(section_label("Recent", tokens))
                .when(shell.state.recent_entries.is_empty(), |this| {
                    this.child(
                        div()
                            .px_2()
                            .py_1()
                            .text_xs()
                            .text_color(tokens.text_disabled)
                            .child("No recent documents"),
                    )
                })
                .children(
                    shell
                        .state
                        .recent_entries
                        .iter()
                        .enumerate()
                        .map(|(idx, entry)| {
                            let open_path: PathBuf = entry.path.clone();
                            let fav_path: PathBuf = entry.path.clone();
                            history_row(
                                ("recent", idx),
                                &entry.path,
                                entry.display_name.clone(),
                                entry.exists,
                                entry.is_favorite,
                                tokens,
                                cx.listener(move |this, _ev, _w, cx| {
                                    this.open_paths(std::slice::from_ref(&open_path), cx);
                                }),
                                cx.listener(move |this, _ev, _w, cx| {
                                    this.toggle_favorite_path(&fav_path, cx);
                                }),
                            )
                        }),
                ),
        )
}

fn render_thumbnails_view(
    shell: &OmniViewShell,
    tokens: ThemeTokens,
    cx: &mut Context<OmniViewShell>,
) -> impl IntoElement {
    let Some(tab_id) = shell.state.active_tab().map(|t| t.id) else {
        return div().into_any_element();
    };
    if let Some(comic) = shell.state.active_comic() {
        let total = comic.page_count();
        let current = comic.current_page;
        let tw = (shell.state.sidebar_width - 44.0).clamp(160.0, 300.0);
        return div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .px_3()
            .py_3()
            .gap_3()
            .children((0..total).map(|idx| {
                let is_active = idx == current;
                let thumb = comic.thumbnails.get(&idx).cloned();
                let label = format!("{}", idx + 1);
                let th = (tw * 1.35).min(240.0);
                div()
                    .id(("comic-thumb", idx))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1p5()
                    .p_2()
                    .rounded(px(8.))
                    .bg(if is_active {
                        tokens.accent_soft
                    } else {
                        gpui::rgba(0x00000000)
                    })
                    .cursor_pointer()
                    .hover(|s| {
                        if is_active {
                            s
                        } else {
                            s.bg(tokens.surface_raised)
                        }
                    })
                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                        if let Some(c) = this.state.active_comic_mut() {
                            c.go_to_page(idx);
                        }
                        schedule_comic_prefetches(this, tab_id, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(tw))
                            .h(px(th))
                            .rounded(px(3.))
                            .bg(rgb(0x18181b))
                            .border_color(if is_active {
                                tokens.accent
                            } else {
                                tokens.border_subtle
                            })
                            .when(is_active, |this| this.border_2())
                            .when(!is_active, |this| this.border_1())
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(match thumb {
                                Some(image) => img(image)
                                    .max_w(px(tw))
                                    .max_h(px(th))
                                    .object_fit(gpui::ObjectFit::Contain)
                                    .into_any_element(),
                                None => div()
                                    .text_xs()
                                    .text_color(tokens.text_disabled)
                                    .child(label.clone())
                                    .into_any_element(),
                            }),
                    )
                    .child(if is_active {
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded(px(999.))
                            .bg(tokens.accent)
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tokens.on_accent)
                            .child(label)
                            .into_any_element()
                    } else {
                        div()
                            .text_xs()
                            .text_color(tokens.text_secondary)
                            .child(label)
                            .into_any_element()
                    })
            }))
            .into_any_element();
    }
    if let Some(office) = shell.state.active_office()
        && let omniview_format_office::OfficeContent::Presentation { slides } = &office.doc.content
    {
        let current = office.current_slide;
        return div()
            .w_full()
            .flex()
            .flex_col()
            .px_2p5()
            .py_3()
            .gap_2()
            .children(slides.iter().enumerate().map(|(idx, slide)| {
                let is_active = idx == current;
                div()
                    .id(("office-slide-thumb", idx))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2p5()
                    .rounded(px(7.))
                    .bg(if is_active {
                        tokens.accent_soft
                    } else {
                        tokens.paper
                    })
                    .border_1()
                    .border_color(if is_active {
                        tokens.accent
                    } else {
                        tokens.border_subtle
                    })
                    .cursor_pointer()
                    .hover(|s| s.border_color(tokens.accent))
                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                        if let Some(off) = this.state.active_office_mut() {
                            off.go_to_slide(idx);
                            cx.notify();
                        }
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if is_active {
                                tokens.accent
                            } else {
                                tokens.text_disabled
                            })
                            .child(format!("Slide {}", slide.number)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(tokens.text_primary)
                            .truncate()
                            .child(slide.title.clone()),
                    )
            }))
            .into_any_element();
    }
    let Some(pdf) = shell.state.active_pdf() else {
        return div().into_any_element();
    };
    let total = pdf.page_count();
    let current = pdf.current_page;

    div()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .px_3()
        .py_3()
        .gap_3()
        .children((0..total).map(|idx| {
            let is_active = idx == current;
            let thumb = pdf.thumbnails.get(&idx).cloned();
            let label = pdf.page_label(idx);
            let aspect = pdf
                .info
                .pages
                .get(idx)
                .map(|p| (p.height_pt / p.width_pt.max(1.0)).clamp(0.5, 2.0))
                .unwrap_or(1.29);
            let tw = (shell.state.sidebar_width - 44.0).clamp(160.0, 300.0);
            let th = (tw * aspect).min(240.0);

            div()
                .id(("pdf-thumb", idx))
                .flex_none()
                .flex()
                .flex_col()
                .items_center()
                .gap_1p5()
                .p_2()
                .rounded(px(8.))
                .bg(if is_active {
                    tokens.accent_soft
                } else {
                    gpui::rgba(0x00000000)
                })
                .cursor_pointer()
                .hover(|s| {
                    if is_active {
                        s
                    } else {
                        s.bg(tokens.surface_raised)
                    }
                })
                .on_click(cx.listener(move |this, _ev, _w, cx| {
                    if let Some(p) = this.state.active_pdf_mut() {
                        p.go_to_page(idx, true);
                    }
                    schedule_pdf_prefetches(this, tab_id, cx);
                    cx.notify();
                }))
                .child(
                    div()
                        .w(px(tw))
                        .h(px(th))
                        .rounded(px(3.))
                        .bg(rgb(0xffffff))
                        .border_color(if is_active {
                            tokens.accent
                        } else {
                            tokens.border_subtle
                        })
                        .when(is_active, |this| this.border_2())
                        .when(!is_active, |this| this.border_1())
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(match thumb {
                            Some(image) => img(image).w(px(tw)).h(px(th)).into_any_element(),
                            None => div()
                                .text_xs()
                                .text_color(rgb(0x888888))
                                .child(label.clone())
                                .into_any_element(),
                        }),
                )
                .child(if is_active {
                    div()
                        .px_2()
                        .py_0p5()
                        .rounded(px(999.))
                        .bg(tokens.accent)
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.on_accent)
                        .child(label)
                        .into_any_element()
                } else {
                    div()
                        .text_xs()
                        .text_color(tokens.text_secondary)
                        .child(label)
                        .into_any_element()
                })
        }))
        .into_any_element()
}

fn render_bookmarks_view(
    shell: &OmniViewShell,
    tokens: ThemeTokens,
    cx: &mut Context<OmniViewShell>,
) -> impl IntoElement {
    let Some(tab_id) = shell.state.active_tab().map(|t| t.id) else {
        return div().into_any_element();
    };
    if let Some(book) = shell.state.active_ebook() {
        let cur = book.current_chapter;
        let is_marked = book.bookmarks.contains(&cur);
        let marks: Vec<(usize, String)> = book
            .bookmarks
            .iter()
            .map(|&idx| {
                let label = book
                    .doc
                    .chapters
                    .get(idx)
                    .map(|c| c.title.clone())
                    .unwrap_or_else(|| format!("Chapter {}", idx + 1));
                (idx, label)
            })
            .collect();
        return div()
            .w_full()
            .flex()
            .flex_col()
            .px_2p5()
            .py_3()
            .gap_2()
            .child(ghost_button(
                "book-mark-toggle",
                if is_marked {
                    "★ Remove chapter mark"
                } else {
                    "☆ Bookmark chapter"
                },
                tokens,
                is_marked,
                cx.listener(move |this, _ev, _w, cx| {
                    if let Some(b) = this.state.active_ebook_mut() {
                        b.toggle_bookmark();
                    }
                    cx.notify();
                }),
            ))
            .when(marks.is_empty(), |this| {
                this.child(
                    div()
                        .px_2()
                        .py_2()
                        .text_xs()
                        .text_color(tokens.text_disabled)
                        .child("No chapter bookmarks yet."),
                )
            })
            .children(marks.into_iter().map(|(ch_idx, label)| {
                div()
                    .id(("book-bookmark-row", ch_idx))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_2p5()
                    .py_1p5()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|s| s.bg(tokens.surface_raised))
                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                        if let Some(b) = this.state.active_ebook_mut() {
                            b.go_to_chapter(ch_idx);
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(tokens.text_primary)
                            .truncate()
                            .child(label),
                    )
                    .child(div().text_xs().text_color(tokens.accent).child("★"))
            }))
            .into_any_element();
    }
    let Some(pdf) = shell.state.active_pdf() else {
        return div().into_any_element();
    };
    let cur = pdf.current_page;
    let is_marked = pdf.bookmarks.contains(&cur);
    let marks: Vec<(usize, String)> = pdf
        .bookmarks
        .iter()
        .map(|&idx| (idx, pdf.page_label(idx)))
        .collect();

    div()
        .w_full()
        .flex()
        .flex_col()
        .px_2p5()
        .py_3()
        .gap_2()
        .child(ghost_button(
            "pdf-mark-toggle",
            if is_marked {
                "★ Remove current page"
            } else {
                "☆ Bookmark current page"
            },
            tokens,
            is_marked,
            cx.listener(move |this, _ev, _w, cx| {
                if let Some(p) = this.state.active_pdf_mut() {
                    let added = p.toggle_bookmark(cur);
                    this.state.status_notice = Some(if added {
                        format!("Bookmarked page {}", cur + 1)
                    } else {
                        format!("Removed bookmark on page {}", cur + 1)
                    });
                }
                cx.notify();
            }),
        ))
        .when(marks.is_empty(), |this| {
            this.child(
                div()
                    .px_2()
                    .py_2()
                    .text_xs()
                    .text_color(tokens.text_disabled)
                    .child("No page bookmarks yet."),
            )
        })
        .children(marks.into_iter().map(|(page_idx, label)| {
            div()
                .id(("pdf-bookmark-row", page_idx))
                .flex()
                .items_center()
                .justify_between()
                .px_2p5()
                .py_1p5()
                .rounded(px(5.))
                .cursor_pointer()
                .hover(|s| s.bg(tokens.surface_raised))
                .on_click(cx.listener(move |this, _ev, _w, cx| {
                    if let Some(p) = this.state.active_pdf_mut() {
                        p.go_to_page(page_idx, true);
                    }
                    schedule_pdf_prefetches(this, tab_id, cx);
                    cx.notify();
                }))
                .child(
                    div()
                        .text_xs()
                        .text_color(tokens.text_primary)
                        .child(format!("Page {label}")),
                )
                .child(div().text_xs().text_color(tokens.accent).child("★"))
        }))
        .into_any_element()
}

fn render_annotations_view(
    shell: &OmniViewShell,
    tokens: ThemeTokens,
    cx: &mut Context<OmniViewShell>,
) -> impl IntoElement {
    let Some(tab_id) = shell.state.active_tab().map(|t| t.id) else {
        return div().into_any_element();
    };
    let Some(pdf) = shell.state.active_pdf() else {
        return div().into_any_element();
    };
    let annots = pdf.annotations.clone();

    div()
        .w_full()
        .flex()
        .flex_col()
        .px_2p5()
        .py_3()
        .gap_2()
        .when(annots.is_empty(), |this| {
            this.child(
                div()
                    .px_2()
                    .py_2()
                    .text_xs()
                    .text_color(tokens.text_disabled)
                    .child("No annotations yet. Click ✎ in the toolbar to highlight or add notes."),
            )
        })
        .children(annots.into_iter().enumerate().map(|(i, annot)| {
            let page_idx = annot.page_index;
            let annot_index = annot.annot_index;
            let annot_rect = annot.rect_pt;
            let annot_contents = annot.contents.clone();
            let annot_font_size = annot.font_size_pt;
            let annot_kind = match annot.kind.as_str() {
                "FreeText" => omniview_format_pdf::PdfAnnotationKind::FreeText,
                "Highlight" => omniview_format_pdf::PdfAnnotationKind::Highlight,
                "Underline" => omniview_format_pdf::PdfAnnotationKind::Underline,
                "Strikeout" => omniview_format_pdf::PdfAnnotationKind::Strikeout,
                "Squiggly" => omniview_format_pdf::PdfAnnotationKind::Squiggly,
                "Square" => omniview_format_pdf::PdfAnnotationKind::Square,
                "Ink" => omniview_format_pdf::PdfAnnotationKind::Ink,
                _ => omniview_format_pdf::PdfAnnotationKind::TextNote,
            };
            let display_kind: String = match annot.kind.as_str() {
                "FreeText" => match annot_font_size {
                    Some(sz) => format!("Text ({sz:.0}pt)"),
                    None => "Text".to_owned(),
                },
                "Text" => "Sticky Note".to_owned(),
                "Square" => "Rectangle".to_owned(),
                "Ink" => "Ink".to_owned(),
                other => other.to_owned(),
            };
            let annot_color = annot.color_rgba.unwrap_or([0xFF, 0xE6, 0x6D, 0xFF]);
            let swatch_rgb = ((annot_color[0] as u32) << 16)
                | ((annot_color[1] as u32) << 8)
                | (annot_color[2] as u32);
            let preview = if annot.contents.trim().is_empty() {
                format!("{} on page {}", annot.kind, page_idx + 1)
            } else {
                annot.contents.trim().to_owned()
            };
            div()
                .id(("pdf-annot-row", i))
                .flex()
                .flex_col()
                .gap_1p5()
                .p_2()
                .rounded(px(6.))
                .bg(tokens.paper)
                .border_1()
                .border_color(tokens.border_subtle)
                .cursor_pointer()
                .hover(|s| s.border_color(tokens.accent))
                .on_click(cx.listener(move |this, _ev, _w, cx| {
                    if let Some(p) = this.state.active_pdf_mut() {
                        p.go_to_page(page_idx, true);
                    }
                    schedule_pdf_prefetches(this, tab_id, cx);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .flex_none()
                                        .size(px(9.))
                                        .rounded(px(5.))
                                        .bg(rgb(swatch_rgb))
                                        .border_1()
                                        .border_color(tokens.border_subtle),
                                )
                                .child(badge(display_kind, tokens.accent_soft, tokens.accent)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(tokens.text_disabled)
                                        .child(format!("p.{}", page_idx + 1)),
                                )
                                .child(
                                    div()
                                        .id(("pdf-annot-edit", i))
                                        .px_1()
                                        .rounded(px(4.))
                                        .text_xs()
                                        .text_color(tokens.text_disabled)
                                        .hover(|s| {
                                            s.bg(tokens.surface_raised)
                                                .text_color(tokens.text_primary)
                                        })
                                        .tooltip(move |_w, cx| {
                                            text_tooltip("Edit note or colour", tokens, cx)
                                        })
                                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                                            cx.stop_propagation();
                                            if let Some(p) = this.state.active_pdf_mut() {
                                                p.go_to_page(page_idx, true);
                                                if annot_kind
                                                    == omniview_format_pdf::PdfAnnotationKind::FreeText
                                                {
                                                    p.note_editor = None;
                                                    p.inline_text_box = Some(
                                                        crate::views::pdf::InlineTextBoxState {
                                                            page_index: page_idx,
                                                            annot_index: Some(annot_index),
                                                            rect_pt: annot_rect,
                                                            text: annot_contents.clone(),
                                                            color_rgba: annot_color,
                                                            font_size_pt: annot_font_size
                                                                .unwrap_or(p.default_text_size_pt),
                                                        },
                                                    );
                                                } else {
                                                    p.inline_text_box = None;
                                                    p.note_editor = Some(
                                                        crate::views::pdf::NoteEditorState {
                                                            page_index: page_idx,
                                                            annot_index: Some(annot_index),
                                                            kind: annot_kind,
                                                            rect_pt: annot_rect,
                                                            text: annot_contents.clone(),
                                                            color_rgba: annot_color,
                                                            font_size_pt: annot_font_size
                                                                .unwrap_or(p.default_text_size_pt),
                                                        },
                                                    );
                                                }
                                            }
                                            schedule_pdf_prefetches(this, tab_id, cx);
                                            cx.notify();
                                        }))
                                        .child("✎"),
                                )
                                .child(
                                    div()
                                        .id(("pdf-annot-del", i))
                                        .px_1()
                                        .rounded(px(4.))
                                        .text_xs()
                                        .text_color(tokens.text_disabled)
                                        .hover(|s| {
                                            s.bg(tokens.surface_raised).text_color(tokens.danger)
                                        })
                                        .tooltip(move |_w, cx| {
                                            text_tooltip("Delete annotation", tokens, cx)
                                        })
                                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                                            cx.stop_propagation();
                                            if let Some(p) = this.state.active_pdf_mut() {
                                                p.push_undo_snapshot();
                                                match p
                                                    .session
                                                    .delete_annotation(page_idx, annot_index)
                                                {
                                                    Ok(updated) => {
                                                        p.annotations = updated;
                                                        p.record_mutation_done();
                                                        p.invalidate_page_images(page_idx);
                                                        this.state.status_notice = Some(
                                                            "Deleted annotation (unsaved)"
                                                                .to_owned(),
                                                        );
                                                    }
                                                    Err(err) => {
                                                        p.undo_stack.pop();
                                                        this.state.status_notice =
                                                            Some(err.to_string());
                                                    }
                                                }
                                            }
                                            schedule_pdf_prefetches(this, tab_id, cx);
                                            cx.notify();
                                        }))
                                        .child("×"),
                                ),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(tokens.text_secondary)
                        .child(preview),
                )
        }))
        .into_any_element()
}

fn section_label(text: &'static str, tokens: ThemeTokens) -> impl IntoElement {
    div()
        .flex_none()
        .px_2()
        .pb_1()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(tokens.text_disabled)
        .child(text)
}

#[allow(clippy::too_many_arguments)]
fn history_row(
    id: (&'static str, usize),
    path: &std::path::Path,
    label: String,
    exists: bool,
    is_favorite: bool,
    tokens: ThemeTokens,
    on_open: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    on_pin: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let pin_id = (
        match id.0 {
            "fav" => "fav-pin",
            _ => "recent-pin",
        },
        id.1,
    );
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .gap_1p5()
        .px_2()
        .py_1()
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|s| s.bg(tokens.surface_raised))
        .on_click(on_open)
        .child(crate::components::file_icons::file_icon_for_path(
            path, 16.0,
        ))
        .child(
            div()
                .min_w(px(0.))
                .flex_1()
                .overflow_hidden()
                .text_xs()
                .text_color(if exists {
                    tokens.text_secondary
                } else {
                    tokens.warning
                })
                .child(if exists {
                    label
                } else {
                    format!("{label} (missing)")
                }),
        )
        .child(
            div()
                .id(pin_id)
                .flex_none()
                .px_1()
                .rounded(px(4.))
                .text_xs()
                .text_color(if is_favorite {
                    tokens.accent
                } else {
                    tokens.text_disabled
                })
                .cursor_pointer()
                .hover(|s| s.bg(tokens.surface_sunken).text_color(tokens.text_primary))
                .on_click(move |ev, window, cx| {
                    cx.stop_propagation();
                    on_pin(ev, window, cx);
                })
                .child(if is_favorite { "★" } else { "☆" }),
        )
}
