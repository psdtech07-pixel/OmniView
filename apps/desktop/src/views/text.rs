//! GNOME Text Editor-inspired TXT & LOG reader/editor with virtualized scrolling,
//! word-wrap toggle, line numbers, encoding switcher, and chunked large-log safety.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    Context, IntoElement, ScrollStrategy, UniformListScrollHandle, div, prelude::*, px, rgb,
    uniform_list,
};
use omniview_document_editor::TextEditor;
use omniview_format_text::{TextDocument, TextEncoding, TextKind, search_text_lines};

use crate::components::selectable_text::{SelectableText, TextSelectionState};
use crate::components::{badge, with_caret};
use crate::shell::OmniViewShell;
use crate::themes::ThemeTokens;

/// Runtime state for an open TXT or LOG document.
pub struct LoadedText {
    pub kind: TextKind,
    pub encoding: TextEncoding,
    pub raw_bytes: Option<Vec<u8>>,
    pub total_bytes: u64,
    pub truncated: bool,
    pub editor: TextEditor,
    pub editing: bool,
    pub word_wrap: bool,
    pub line_numbers: bool,
    pub search_query: String,
    pub search_hits: Vec<(usize, String)>,
    pub active_hit: usize,
    pub selection: TextSelectionState,
    pub list_scroll: UniformListScrollHandle,
}

impl LoadedText {
    pub fn from_document(doc: TextDocument, path: PathBuf) -> Self {
        let editor = TextEditor::new(doc.content, Some(path), false);
        Self {
            kind: doc.kind,
            encoding: doc.encoding,
            raw_bytes: doc.raw_bytes,
            total_bytes: doc.total_bytes,
            truncated: doc.truncated,
            editor,
            editing: false,
            word_wrap: doc.kind == TextKind::Plain,
            line_numbers: true,
            search_query: String::new(),
            search_hits: Vec::new(),
            active_hit: 0,
            selection: TextSelectionState::new(),
            list_scroll: UniformListScrollHandle::new(),
        }
    }

    pub fn line_count(&self) -> usize {
        self.editor.text().split('\n').count().max(1)
    }

    pub fn can_edit(&self) -> bool {
        !self.truncated
    }

    pub fn cycle_encoding(&mut self) -> Result<TextEncoding, &'static str> {
        if self.editor.is_dirty() {
            return Err("Save changes before switching encoding");
        }
        let Some(ref raw) = self.raw_bytes else {
            return Err("Original bytes unavailable");
        };
        let next = self.encoding.next();
        let decoded = omniview_format_text::normalize_newlines(
            &omniview_format_text::decode_bytes(raw, next),
        );
        self.encoding = next;
        self.editor = TextEditor::new(decoded, self.editor.path().map(PathBuf::from), false);
        if !self.search_query.trim().is_empty() {
            self.search_hits = search_text_lines(self.editor.text(), &self.search_query);
            self.active_hit = 0;
        }
        Ok(next)
    }

    pub fn update_search(&mut self, query: String) {
        self.search_query = query;
        self.active_hit = 0;
        self.search_hits = search_text_lines(self.editor.text(), &self.search_query);
        if let Some(&(line_idx, _)) = self.search_hits.first() {
            self.list_scroll
                .scroll_to_item(line_idx, ScrollStrategy::Center);
        }
    }

    pub fn next_hit(&mut self) {
        if self.search_hits.is_empty() {
            return;
        }
        self.active_hit = (self.active_hit + 1) % self.search_hits.len();
        let line_idx = self.search_hits[self.active_hit].0;
        self.list_scroll
            .scroll_to_item(line_idx, ScrollStrategy::Center);
    }

    pub fn prev_hit(&mut self) {
        if self.search_hits.is_empty() {
            return;
        }
        self.active_hit = if self.active_hit == 0 {
            self.search_hits.len() - 1
        } else {
            self.active_hit - 1
        };
        let line_idx = self.search_hits[self.active_hit].0;
        self.list_scroll
            .scroll_to_item(line_idx, ScrollStrategy::Center);
    }

    pub fn copy_text(&self) -> (String, &'static str) {
        if let Some(selected) = self.selection.selected_text() {
            return (selected, "Copied selection");
        }
        (self.editor.text().to_owned(), "Copied document")
    }
}

/// Renders the calm, GNOME Text Editor-inspired TXT/LOG paper canvas with virtualized scrolling.
pub fn render_text_view(
    txt: &LoadedText,
    tokens: ThemeTokens,
    cx: &mut Context<OmniViewShell>,
) -> impl IntoElement {
    let lines: Arc<Vec<String>> = Arc::new(
        txt.editor
            .text()
            .split('\n')
            .map(ToOwned::to_owned)
            .collect(),
    );
    let line_count = lines.len();
    let show_gutter = txt.line_numbers;
    let word_wrap = txt.word_wrap;
    let is_log = txt.kind == TextKind::Log;
    let caret = txt.editing.then(|| txt.editor.cursor_line_col());
    let active_hit_line = txt.search_hits.get(txt.active_hit).map(|h| h.0);
    let sel = txt.selection.clone();
    let gutter_w = if line_count >= 10_000 {
        56.0
    } else if line_count >= 1_000 {
        48.0
    } else {
        40.0
    };

    let trunc_banner = txt.truncated.then(|| {
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .px_4()
            .py_1p5()
            .bg(tokens.surface_sunken)
            .border_b_1()
            .border_color(tokens.border_subtle)
            .child(badge(
                "Read-Only Preview",
                tokens.accent_soft,
                tokens.accent,
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(tokens.text_secondary)
                    .child(format!(
                        "Showing first {} of {} (large file streaming mode)",
                        crate::components::format_bytes(
                            omniview_format_text::MAX_EDITABLE_TEXT_BYTES as u64
                        ),
                        crate::components::format_bytes(txt.total_bytes)
                    )),
            )
    });

    let is_editing = txt.editing;
    let entity = cx.entity().clone();
    div()
        .flex()
        .flex_col()
        .flex_1()
        .size_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .overflow_hidden()
        .bg(tokens.window_background)
        .when_some(trunc_banner, |this, b| this.child(b))
        .child(
            div()
                .flex_1()
                .size_full()
                .min_h(px(0.))
                .px_6()
                .py_5()
                .flex()
                .flex_col()
                .items_center()
                .child(
                    div()
                        .relative()
                        .w_full()
                        .when(!is_log, |this| this.max_w(px(920.)))
                        .flex_1()
                        .min_h(px(0.))
                        .rounded(px(8.))
                        .bg(tokens.paper)
                        .border_1()
                        .border_color(tokens.border_subtle)
                        .p_3()
                        .overflow_hidden()
                        .child(
                            uniform_list("text-lines-list", line_count, move |range, _w, _cx| {
                                range
                                    .map(|idx| {
                                        let raw_line =
                                            lines.get(idx).map(String::as_str).unwrap_or("");
                                        let line_no = idx + 1;
                                        let is_caret_line =
                                            caret.is_some_and(|(cl, _)| cl == line_no);
                                        let is_hit = active_hit_line == Some(idx);

                                        let text = if let Some((cl, cc)) = caret
                                            && cl == line_no
                                        {
                                            with_caret(raw_line, cc)
                                        } else {
                                            raw_line.to_owned()
                                        };

                                        // Subtle semantic colouring for common log severity keywords.
                                        let fg = if is_log {
                                            let upper = raw_line.to_ascii_uppercase();
                                            if upper.contains("ERROR")
                                                || upper.contains("FATAL")
                                                || upper.contains("PANIC")
                                            {
                                                tokens.danger.into()
                                            } else if upper.contains("WARN") {
                                                rgb(0xd97706).into()
                                            } else if upper.contains("INFO") {
                                                tokens.text_primary.into()
                                            } else if upper.contains("DEBUG")
                                                || upper.contains("TRACE")
                                            {
                                                tokens.text_secondary.into()
                                            } else {
                                                tokens.text_primary.into()
                                            }
                                        } else {
                                            tokens.text_primary.into()
                                        };

                                        let runs = vec![gpui::TextRun {
                                            len: text.len(),
                                            font: gpui::font("monospace"),
                                            color: fg,
                                            background_color: None,
                                            underline: None,
                                            strikethrough: None,
                                        }];
                                        let entity_for_row = entity.clone();

                                        div()
                                            .id(("txt-row", idx))
                                            .flex_none()
                                            .w_full()
                                            .h(px(21.))
                                            .flex()
                                            .items_center()
                                            .gap_3()
                                            .px_2()
                                            .rounded(px(3.))
                                            .when(is_editing, |this| {
                                                this.cursor_text().on_click(move |_ev, _w, cx| {
                                                    entity_for_row.update(cx, |shell, cx| {
                                                        if let Some(t) =
                                                            shell.state.active_text_mut()
                                                            && t.editing
                                                        {
                                                            t.editor.set_cursor_line_col(
                                                                line_no,
                                                                usize::MAX,
                                                            );
                                                            cx.notify();
                                                        }
                                                    });
                                                })
                                            })
                                            .when(is_hit, |this| this.bg(tokens.accent_soft))
                                            .when(!is_hit && is_caret_line, |this| {
                                                this.bg(tokens.surface_raised)
                                            })
                                            .when(show_gutter, |this| {
                                                this.child(
                                                    div()
                                                        .flex_none()
                                                        .w(px(gutter_w))
                                                        .text_xs()
                                                        .text_color(if is_caret_line {
                                                            tokens.text_secondary
                                                        } else {
                                                            tokens.text_disabled
                                                        })
                                                        .child(format!("{line_no:>5}")),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w(px(0.))
                                                    .when(!word_wrap, |this| this.overflow_hidden())
                                                    .child(if is_editing {
                                                        div()
                                                            .text_size(px(13.0))
                                                            .line_height(px(20.5))
                                                            .font_family("monospace")
                                                            .text_color(fg)
                                                            .child(text)
                                                            .into_any_element()
                                                    } else {
                                                        SelectableText::new(
                                                            900_000 + idx,
                                                            text,
                                                            runs,
                                                            px(13.0),
                                                            px(20.5),
                                                            tokens.selection.into(),
                                                            sel.clone(),
                                                        )
                                                        .into_any_element()
                                                    }),
                                            )
                                    })
                                    .collect()
                            })
                            .track_scroll(&txt.list_scroll)
                            .size_full(),
                        )
                        .child(crate::components::scrollbar::uniform_list_scrollbar(
                            "text-scrollbar",
                            &txt.list_scroll,
                            tokens,
                        )),
                ),
        )
}
