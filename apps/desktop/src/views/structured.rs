//! GPUI view for JSON, YAML, TOML, and XML documents: syntax-highlighted source + collapsible tree + validation.
//!
//! Uses `gpui::uniform_list` virtualization, bounded `syntect` highlighting (`<= 256 KiB`),
//! and automatic depth-1 collapsing for large trees so big JSON files open instantaneously.

use std::collections::HashSet;
use std::sync::Arc;

use gpui::{
    ClipboardItem, Context, FontWeight, IntoElement, UniformListScrollHandle, div, prelude::*, px,
    rgb, uniform_list,
};
use omniview_document_editor::{Diagnostic, TextEditor};
use omniview_format_markdown::{HighlightSpan, highlight_code};
use omniview_format_structured_data::{
    DataNode, StructuredDocument, StructuredKind, format_structured, validate_and_build_tree,
};

use crate::components::selectable_text::{SelectableText, TextSelectionState};
use crate::components::{badge, ghost_button, with_caret};
use crate::shell::OmniViewShell;
use crate::themes::ThemeTokens;

/// Skip eager `syntect` highlighting above 256 KiB so large JSON files open instantaneously.
const MAX_HIGHLIGHT_BYTES: usize = 256 * 1024;
/// Auto-collapse containers at `depth >= 1` when total nodes exceed this threshold.
const AUTO_COLLAPSE_NODE_THRESHOLD: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StructuredViewMode {
    #[default]
    Split,
    Tree,
    Source,
}

impl StructuredViewMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Split => "Split",
            Self::Tree => "Tree",
            Self::Source => "Source",
        }
    }
}

/// Send-safe state prepared on a background worker thread.
pub struct PreparedStructured {
    pub doc: StructuredDocument,
    pub dark: bool,
    pub highlighted_source: Vec<Vec<HighlightSpan>>,
}

impl PreparedStructured {
    pub fn build(doc: StructuredDocument, dark: bool) -> Self {
        let highlighted_source = if doc.raw_source.len() <= MAX_HIGHLIGHT_BYTES {
            highlight_code(&doc.raw_source, Some(doc.kind.syntax_token()), dark)
        } else {
            Vec::new()
        };
        Self {
            doc,
            dark,
            highlighted_source,
        }
    }
}

/// Flattened visible row for virtualized `uniform_list` tree rendering.
struct FlatTreeRow {
    path_key: String,
    depth: usize,
    key: String,
    value_summary: String,
    copy_value: String,
    has_children: bool,
    is_collapsed: bool,
}

/// Interactive JSON / YAML / TOML / XML workspace state backed by [`TextEditor`].
pub struct LoadedStructured {
    pub kind: StructuredKind,
    pub editor: TextEditor,
    pub tree: Option<DataNode>,
    pub diagnostic: Option<Diagnostic>,
    pub mode: StructuredViewMode,
    pub collapsed: HashSet<String>,
    pub editing: bool,
    pub cached_dark: bool,
    pub highlighted_source: Vec<Vec<HighlightSpan>>,
    pub selection: TextSelectionState,
    pub source_scroll: UniformListScrollHandle,
    pub tree_scroll: UniformListScrollHandle,
}

impl LoadedStructured {
    pub fn from_prepared(prepared: PreparedStructured, path: std::path::PathBuf) -> Self {
        let kind = prepared.doc.kind;
        let editor = TextEditor::new(prepared.doc.raw_source, Some(path), false);
        let mut collapsed = HashSet::new();
        if let Some(ref root) = prepared.doc.tree
            && count_nodes(root, AUTO_COLLAPSE_NODE_THRESHOLD + 1) > AUTO_COLLAPSE_NODE_THRESHOLD
        {
            collapse_from_depth(root, "$", 0, 1, &mut collapsed);
        }
        Self {
            kind,
            editor,
            tree: prepared.doc.tree,
            diagnostic: prepared.doc.diagnostic,
            mode: StructuredViewMode::Split,
            collapsed,
            editing: false,
            cached_dark: prepared.dark,
            highlighted_source: prepared.highlighted_source,
            selection: TextSelectionState::new(),
            source_scroll: UniformListScrollHandle::new(),
            tree_scroll: UniformListScrollHandle::new(),
        }
    }

    pub fn revalidate(&mut self, dark: bool) {
        let (tree, diagnostic) = validate_and_build_tree(self.kind, self.editor.text());
        self.tree = tree;
        self.diagnostic = diagnostic;
        self.cached_dark = dark;
        self.highlighted_source = if self.editor.text().len() <= MAX_HIGHLIGHT_BYTES {
            highlight_code(self.editor.text(), Some(self.kind.syntax_token()), dark)
        } else {
            Vec::new()
        };
    }

    pub fn ensure_highlights_for(&mut self, dark: bool) {
        if self.cached_dark == dark {
            return;
        }
        self.cached_dark = dark;
        self.highlighted_source = if self.editor.text().len() <= MAX_HIGHLIGHT_BYTES {
            highlight_code(self.editor.text(), Some(self.kind.syntax_token()), dark)
        } else {
            Vec::new()
        };
    }

    pub fn format_in_place(&mut self, dark: bool) -> std::result::Result<(), Diagnostic> {
        let formatted = format_structured(self.kind, self.editor.text())?;
        if self.editor.replace_all_text(formatted) {
            self.revalidate(dark);
        }
        Ok(())
    }

    pub fn copy_text(&self) -> (String, &'static str) {
        if let Some(selected) = self.selection.selected_text() {
            return (selected, "Copied selection");
        }
        (self.editor.text().to_owned(), "Copied document")
    }
}

fn count_nodes(node: &DataNode, limit: usize) -> usize {
    let mut count = 1usize;
    if count >= limit {
        return count;
    }
    for child in &node.children {
        count += count_nodes(child, limit - count);
        if count >= limit {
            return count;
        }
    }
    count
}

fn collapse_from_depth(
    node: &DataNode,
    path_key: &str,
    depth: usize,
    collapse_at: usize,
    out: &mut HashSet<String>,
) {
    if !node.children.is_empty() && depth >= collapse_at {
        out.insert(path_key.to_owned());
    }
    for (i, child) in node.children.iter().enumerate() {
        collapse_from_depth(
            child,
            &format!("{path_key}.{i}"),
            depth + 1,
            collapse_at,
            out,
        );
    }
}

/// Renders the JSON/YAML/TOML/XML view (`Split`, `Tree`, or `Source`) with virtualized rows.
pub fn render_structured_view(
    st: &LoadedStructured,
    tokens: ThemeTokens,
    cx: &mut Context<OmniViewShell>,
) -> impl IntoElement + use<> {
    let diag_banner = st.diagnostic.as_ref().map(|d| {
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_1p5()
            .bg(tokens.surface)
            .border_b_1()
            .border_color(tokens.danger)
            .child(badge("Invalid", tokens.danger, tokens.surface))
            .child(
                div()
                    .text_xs()
                    .text_color(tokens.danger)
                    .child(format!("Line {}, Col {}: {}", d.line, d.column, d.message)),
            )
    });

    let large_notice = (st.editor.text().len() > MAX_HIGHLIGHT_BYTES).then(|| {
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_1()
            .bg(tokens.surface_sunken)
            .border_b_1()
            .border_color(tokens.border_subtle)
            .text_xs()
            .text_color(tokens.text_secondary)
            .child("Large file fast mode — syntax highlighting skipped for instant scrolling.")
    });

    let body = match st.mode {
        StructuredViewMode::Tree => div()
            .flex_1()
            .h_full()
            .min_h(px(0.))
            .min_w(px(0.))
            .overflow_hidden()
            .bg(tokens.window_background)
            .child(render_tree_pane(st, tokens, cx))
            .into_any_element(),
        StructuredViewMode::Source => div()
            .flex_1()
            .h_full()
            .min_h(px(0.))
            .min_w(px(0.))
            .overflow_hidden()
            .bg(tokens.surface_sunken)
            .child(render_source_pane(st, tokens))
            .into_any_element(),
        StructuredViewMode::Split => div()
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
                    .child(render_source_pane(st, tokens)),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .min_h(px(0.))
                    .min_w(px(0.))
                    .overflow_hidden()
                    .bg(tokens.window_background)
                    .child(render_tree_pane(st, tokens, cx)),
            )
            .into_any_element(),
    };

    div()
        .flex()
        .flex_col()
        .flex_1()
        .size_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .overflow_hidden()
        .when_some(diag_banner, |this, b| this.child(b))
        .when_some(large_notice, |this, b| this.child(b))
        .child(body)
}

fn render_source_pane(st: &LoadedStructured, tokens: ThemeTokens) -> impl IntoElement + use<> {
    let raw_lines: Arc<Vec<String>> = Arc::new(
        st.editor
            .text()
            .split('\n')
            .map(ToOwned::to_owned)
            .collect(),
    );
    let hl_arc: Arc<Vec<Vec<HighlightSpan>>> = Arc::new(st.highlighted_source.clone());
    let line_count = raw_lines.len();
    let sel = st.selection.clone();
    let err_line = st.diagnostic.as_ref().map(|d| d.line);
    let caret = st.editing.then(|| st.editor.cursor_line_col());

    div()
        .relative()
        .size_full()
        .px_3()
        .py_2()
        .overflow_hidden()
        .child(
            uniform_list("struct-source-list", line_count, move |range, _w, _cx| {
                range
                    .map(|idx| {
                        let line = raw_lines.get(idx).map(String::as_str).unwrap_or("");
                        let line_no = idx + 1;
                        let is_err = err_line == Some(line_no);
                        let mut text = String::new();
                        let mut runs = Vec::new();
                        if let Some((cl, cc)) = caret
                            && cl == line_no
                        {
                            text = with_caret(line, cc);
                            runs.push(gpui::TextRun {
                                len: text.len(),
                                font: gpui::font("monospace"),
                                color: tokens.text_primary.into(),
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            });
                        } else if let Some(hl) = hl_arc.get(idx).filter(|s| !s.is_empty()) {
                            for span in hl {
                                if span.text.is_empty() {
                                    continue;
                                }
                                text.push_str(&span.text);
                                runs.push(gpui::TextRun {
                                    len: span.text.len(),
                                    font: gpui::font("monospace"),
                                    color: rgb(span.fg_rgb).into(),
                                    background_color: None,
                                    underline: None,
                                    strikethrough: None,
                                });
                            }
                        } else {
                            text.push_str(line);
                            runs.push(gpui::TextRun {
                                len: text.len(),
                                font: gpui::font("monospace"),
                                color: tokens.text_primary.into(),
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            });
                        }

                        div()
                            .flex_none()
                            .w_full()
                            .h(px(21.))
                            .flex()
                            .items_center()
                            .gap_3()
                            .px_2()
                            .rounded(px(3.))
                            .when(is_err, |this| this.bg(tokens.surface_raised))
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(38.))
                                    .text_xs()
                                    .text_color(if is_err {
                                        tokens.danger
                                    } else {
                                        tokens.text_disabled
                                    })
                                    .child(format!("{line_no:>5}")),
                            )
                            .child(div().flex_1().min_w(px(0.)).overflow_hidden().child(
                                SelectableText::new(
                                    500_000 + idx,
                                    text,
                                    runs,
                                    px(12.5),
                                    px(19.5),
                                    tokens.selection.into(),
                                    sel.clone(),
                                ),
                            ))
                    })
                    .collect()
            })
            .track_scroll(&st.source_scroll)
            .size_full(),
        )
        .child(crate::components::scrollbar::uniform_list_scrollbar(
            "struct-source-scrollbar",
            &st.source_scroll,
            tokens,
        ))
}

fn render_tree_pane(
    st: &LoadedStructured,
    tokens: ThemeTokens,
    cx: &mut Context<OmniViewShell>,
) -> impl IntoElement + use<> {
    let mut flat = Vec::new();
    if let Some(root) = &st.tree {
        flatten_tree_rows(root, "$", 0, &st.collapsed, &mut flat);
    }
    let row_count = flat.len();
    let rows_arc = Arc::new(flat);
    let view = cx.entity().downgrade();

    div()
        .size_full()
        .bg(tokens.window_background)
        .p_5()
        .flex()
        .flex_col()
        .items_center()
        .child(
            div()
                .w_full()
                .max_w(px(960.))
                .flex_1()
                .min_h(px(0.))
                .relative()
                .p_4()
                .rounded(px(8.))
                .bg(tokens.paper)
                .border_1()
                .border_color(tokens.border_subtle)
                .when(row_count == 0, |this| {
                    this.child(
                        div()
                            .text_xs()
                            .text_color(tokens.text_disabled)
                            .child("Fix validation error to inspect structure."),
                    )
                })
                .when(row_count > 0, |this| {
                    this.child(
                        uniform_list("struct-tree-list", row_count, move |range, _w, _cx| {
                            range
                                .map(|row_id| {
                                    let row = &rows_arc[row_id];
                                    let toggle_key = row.path_key.clone();
                                    let copy_val = row.copy_value.clone();
                                    let view_t = view.clone();
                                    let view_c = view.clone();
                                    let indent = px((row.depth as f32) * 16.0);

                                    div()
                                        .id(("tree-row", row_id))
                                        .flex_none()
                                        .w_full()
                                        .h(px(24.))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .pl(indent)
                                        .pr_2()
                                        .rounded(px(4.))
                                        .hover(|s| s.bg(tokens.surface_raised))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .min_w(px(0.))
                                                .flex_1()
                                                .when(row.has_children, |this| {
                                                    this.child(
                                                        div()
                                                            .id(("tree-toggle", row_id))
                                                            .flex_none()
                                                            .w(px(14.))
                                                            .text_xs()
                                                            .text_color(tokens.text_disabled)
                                                            .cursor_pointer()
                                                            .on_click(move |_ev, _w, cx| {
                                                                let key = toggle_key.clone();
                                                                let _ = view_t.update(
                                                                    cx,
                                                                    |shell, cx| {
                                                                        if let Some(st) = shell
                                                                            .state
                                                                            .active_structured_mut()
                                                                        {
                                                                            if st
                                                                                .collapsed
                                                                                .contains(&key)
                                                                            {
                                                                                st.collapsed
                                                                                    .remove(&key);
                                                                            } else {
                                                                                st.collapsed
                                                                                    .insert(key);
                                                                            }
                                                                            cx.notify();
                                                                        }
                                                                    },
                                                                );
                                                            })
                                                            .child(if row.is_collapsed {
                                                                "▸"
                                                            } else {
                                                                "▾"
                                                            }),
                                                    )
                                                })
                                                .when(!row.has_children, |this| {
                                                    this.child(div().w(px(14.)))
                                                })
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_xs()
                                                        .text_color(tokens.accent)
                                                        .child(row.key.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .min_w(px(0.))
                                                        .overflow_hidden()
                                                        .truncate()
                                                        .text_xs()
                                                        .text_color(tokens.text_secondary)
                                                        .child(row.value_summary.clone()),
                                                ),
                                        )
                                        .child(ghost_button(
                                            ("tree-copy", row_id),
                                            "Copy",
                                            tokens,
                                            false,
                                            move |_ev, _w, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    copy_val.clone(),
                                                ));
                                                let _ = view_c.update(cx, |shell, cx| {
                                                    shell.state.status_notice =
                                                        Some("Copied value".to_owned());
                                                    cx.notify();
                                                });
                                            },
                                        ))
                                })
                                .collect()
                        })
                        .track_scroll(&st.tree_scroll)
                        .size_full(),
                    )
                    .child(
                        crate::components::scrollbar::uniform_list_scrollbar(
                            "struct-tree-scrollbar",
                            &st.tree_scroll,
                            tokens,
                        ),
                    )
                }),
        )
}

fn flatten_tree_rows(
    node: &DataNode,
    path_key: &str,
    depth: usize,
    collapsed: &HashSet<String>,
    out: &mut Vec<FlatTreeRow>,
) {
    let has_children = !node.children.is_empty();
    let is_collapsed = collapsed.contains(path_key);
    out.push(FlatTreeRow {
        path_key: path_key.to_owned(),
        depth,
        key: node.key.clone(),
        value_summary: node.value_summary.clone(),
        copy_value: node.copy_value.clone(),
        has_children,
        is_collapsed,
    });
    if has_children && !is_collapsed {
        for (i, child) in node.children.iter().enumerate() {
            let child_key = format!("{path_key}.{i}");
            flatten_tree_rows(child, &child_key, depth + 1, collapsed, out);
        }
    }
}
