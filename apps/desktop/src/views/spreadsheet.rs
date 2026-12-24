//! Serene, virtualized GPUI spreadsheet viewer for CSV, TSV, XLSX, and ODS.
//!
//! Uses `gpui::uniform_list` for smooth scrolling across large sheets, a formula/inspector bar
//! clearly distinguishing cached values from raw formulas (no false recalculation claim),
//! sticky frozen rows, click-to-sort column headers, sheet tabs, search jump, and CSV export.

use std::sync::Arc;

use gpui::{
    Context, FontWeight, IntoElement, ScrollStrategy, UniformListScrollHandle, div, prelude::*, px,
    uniform_list,
};
use omniview_format_spreadsheet::{SheetData, SpreadsheetDocument, SpreadsheetKind, col_label};

use crate::components::badge;
use crate::shell::OmniViewShell;
use crate::themes::ThemeTokens;

const DEFAULT_COL_WIDTH: f32 = 132.0;
const ROW_GUTTER_WIDTH: f32 = 48.0;
const ROW_HEIGHT: f32 = 26.0;

/// Interactive runtime state for an open spreadsheet workbook or table.
pub struct LoadedSpreadsheet {
    pub doc: SpreadsheetDocument,
    pub active_sheet: usize,
    pub selected_cell: Option<(usize, usize)>,
    pub sort_col: Option<(usize, bool)>,
    pub sorted_order: Vec<usize>,
    pub search_query: String,
    pub search_hits: Vec<(usize, usize)>,
    pub active_hit: usize,
    pub zoom_percent: u16,
    pub list_scroll: UniformListScrollHandle,
}

impl LoadedSpreadsheet {
    pub fn from_document(doc: SpreadsheetDocument) -> Self {
        let mut s = Self {
            doc,
            active_sheet: 0,
            selected_cell: Some((0, 0)),
            sort_col: None,
            sorted_order: Vec::new(),
            search_query: String::new(),
            search_hits: Vec::new(),
            active_hit: 0,
            zoom_percent: 100,
            list_scroll: UniformListScrollHandle::new(),
        };
        s.rebuild_row_order();
        s
    }

    pub fn kind(&self) -> SpreadsheetKind {
        self.doc.kind
    }

    pub fn current_sheet(&self) -> Option<&SheetData> {
        self.doc.sheets.get(self.active_sheet)
    }

    pub fn switch_sheet(&mut self, idx: usize) {
        if idx < self.doc.sheets.len() && idx != self.active_sheet {
            self.active_sheet = idx;
            self.selected_cell = Some((0, 0));
            self.sort_col = None;
            self.rebuild_row_order();
            if !self.search_query.trim().is_empty() {
                let q = self.search_query.clone();
                self.update_search(q);
            }
        }
    }

    pub fn rebuild_row_order(&mut self) {
        let Some(sheet) = self.doc.sheets.get(self.active_sheet) else {
            self.sorted_order.clear();
            return;
        };
        let frozen = sheet.frozen_rows.min(sheet.rows.len());
        let mut body: Vec<usize> = (frozen..sheet.rows.len()).collect();
        if let Some((col, asc)) = self.sort_col {
            body.sort_by(|&a, &b| {
                let va = sheet.cell(a, col).map(|c| c.value.as_str()).unwrap_or("");
                let vb = sheet.cell(b, col).map(|c| c.value.as_str()).unwrap_or("");
                let ord = match (va.parse::<f64>(), vb.parse::<f64>()) {
                    (Ok(na), Ok(nb)) => na.partial_cmp(&nb).unwrap_or(std::cmp::Ordering::Equal),
                    _ => va.to_ascii_lowercase().cmp(&vb.to_ascii_lowercase()),
                };
                if asc { ord } else { ord.reverse() }
            });
        }
        self.sorted_order = body;
    }

    pub fn toggle_sort(&mut self, col: usize) {
        self.sort_col = match self.sort_col {
            Some((c, true)) if c == col => Some((col, false)),
            Some((c, false)) if c == col => None,
            _ => Some((col, true)),
        };
        self.rebuild_row_order();
    }

    pub fn update_search(&mut self, query: String) {
        self.search_query = query;
        self.active_hit = 0;
        self.search_hits = self
            .current_sheet()
            .map(|s| s.search(&self.search_query))
            .unwrap_or_default();
        self.jump_to_active_hit();
    }

    pub fn next_hit(&mut self) {
        if self.search_hits.is_empty() {
            return;
        }
        self.active_hit = (self.active_hit + 1) % self.search_hits.len();
        self.jump_to_active_hit();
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
        self.jump_to_active_hit();
    }

    fn jump_to_active_hit(&mut self) {
        let Some(&(r, c)) = self.search_hits.get(self.active_hit) else {
            return;
        };
        self.selected_cell = Some((r, c));
        if let Some(pos) = self.sorted_order.iter().position(|&row_idx| row_idx == r) {
            self.list_scroll.scroll_to_item(pos, ScrollStrategy::Center);
        }
    }

    pub fn copy_text(&self) -> (String, &'static str) {
        if let (Some(sheet), Some((r, c))) = (self.current_sheet(), self.selected_cell)
            && let Some(cell) = sheet.cell(r, c)
        {
            return (cell.value.clone(), "Copied cell value");
        }
        (
            self.current_sheet()
                .map(SheetData::to_csv)
                .unwrap_or_default(),
            "Copied sheet as CSV",
        )
    }

    pub fn zoom_in(&mut self) {
        self.zoom_percent = (self.zoom_percent + 10).min(180);
    }

    pub fn zoom_out(&mut self) {
        self.zoom_percent = self.zoom_percent.saturating_sub(10).max(70);
    }

    pub fn reset_zoom(&mut self) {
        self.zoom_percent = 100;
    }
}

/// Renders the virtualized spreadsheet workspace (formula bar + grid + sheet tabs).
pub fn render_spreadsheet_view(
    sp: &LoadedSpreadsheet,
    tokens: ThemeTokens,
    cx: &mut Context<OmniViewShell>,
) -> impl IntoElement {
    let Some(sheet) = sp.current_sheet() else {
        return div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .text_color(tokens.text_disabled)
            .child("Empty workbook")
            .into_any_element();
    };

    let scale = (sp.zoom_percent as f32) / 100.0;
    let col_w = (DEFAULT_COL_WIDTH * scale).max(76.0);
    let row_h = (ROW_HEIGHT * scale).max(20.0);
    let col_count = sheet.col_count.clamp(1, 64);
    let frozen_rows = sheet.frozen_rows.min(sheet.rows.len());
    let selected = sp.selected_cell;
    let sort_col = sp.sort_col;
    let active_hit = sp.search_hits.get(sp.active_hit).copied();

    let (cell_coord, cell_val, cell_formula) = match selected {
        Some((r, c)) => {
            let cell = sheet.cell(r, c);
            (
                format!("{}{}", col_label(c), r + 1),
                cell.map(|x| x.value.clone()).unwrap_or_default(),
                cell.and_then(|x| x.formula.clone()),
            )
        }
        None => ("—".to_owned(), String::new(), None),
    };

    let rows_arc = Arc::new(sheet.rows.clone());
    let order_arc = Arc::new(sp.sorted_order.clone());
    let body_len = order_arc.len();
    let entity = cx.entity().clone();
    let sheet_names: Vec<String> = sp.doc.sheets.iter().map(|s| s.name.clone()).collect();
    let active_sheet_idx = sp.active_sheet;

    div()
        .flex()
        .flex_col()
        .flex_1()
        .size_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .overflow_hidden()
        .bg(tokens.window_background)
        // Formula / cell inspector bar (honestly distinguishes cached value vs formula expression)
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .h(px(32.))
                .px_3()
                .gap_2()
                .bg(tokens.paper)
                .border_b_1()
                .border_color(tokens.border_subtle)
                .child(badge(cell_coord, tokens.accent_soft, tokens.accent))
                .when_some(cell_formula, |this, fx| {
                    this.child(
                        div()
                            .flex_none()
                            .px_2()
                            .py_0p5()
                            .rounded(px(4.))
                            .bg(tokens.surface_sunken)
                            .text_xs()
                            .font_family("monospace")
                            .text_color(tokens.accent)
                            .child(format!("fx {fx}")),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .truncate()
                        .text_xs()
                        .text_color(tokens.text_primary)
                        .child(if cell_val.is_empty() {
                            " ".to_owned()
                        } else {
                            cell_val
                        }),
                ),
        )
        // Scrollable horizontal column header + virtualized body rows
        .child(
            div()
                .flex_1()
                .min_h(px(0.))
                .min_w(px(0.))
                .overflow_hidden()
                .flex()
                .flex_col()
                .bg(tokens.paper)
                // Column headers
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .h(px(row_h))
                        .bg(tokens.surface)
                        .border_b_1()
                        .border_color(tokens.border_subtle)
                        .child(
                            div()
                                .flex_none()
                                .w(px(ROW_GUTTER_WIDTH))
                                .h_full()
                                .border_r_1()
                                .border_color(tokens.border_subtle),
                        )
                        .children((0..col_count).map(|c| {
                            let label = match sort_col {
                                Some((sc, true)) if sc == c => format!("{} ▲", col_label(c)),
                                Some((sc, false)) if sc == c => format!("{} ▼", col_label(c)),
                                _ => col_label(c),
                            };
                            div()
                                .id(("sheet-col", c))
                                .flex_none()
                                .w(px(col_w))
                                .h_full()
                                .px_2()
                                .flex()
                                .items_center()
                                .justify_center()
                                .border_r_1()
                                .border_color(tokens.border_subtle)
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_secondary)
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(tokens.surface_raised).text_color(tokens.text_primary)
                                })
                                .on_click(cx.listener(move |this, _ev, _w, cx| {
                                    if let Some(s) = this.state.active_spreadsheet_mut() {
                                        s.toggle_sort(c);
                                        cx.notify();
                                    }
                                }))
                                .child(label)
                        })),
                )
                // Sticky frozen rows (e.g. XLSX header rows)
                .children((0..frozen_rows).map(|r_idx| {
                    let row = rows_arc.get(r_idx).map(Vec::as_slice).unwrap_or(&[]);
                    render_grid_row(
                        r_idx,
                        row,
                        col_count,
                        col_w,
                        row_h,
                        true,
                        selected,
                        active_hit,
                        tokens,
                        entity.clone(),
                    )
                }))
                // Virtualized body rows
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h(px(0.))
                        .w_full()
                        .child(
                            uniform_list("spreadsheet-rows", body_len, move |range, _w, _cx| {
                                range
                                    .map(|vis_idx| {
                                        let r_idx = order_arc[vis_idx];
                                        let row =
                                            rows_arc.get(r_idx).map(Vec::as_slice).unwrap_or(&[]);
                                        render_grid_row(
                                            r_idx,
                                            row,
                                            col_count,
                                            col_w,
                                            row_h,
                                            false,
                                            selected,
                                            active_hit,
                                            tokens,
                                            entity.clone(),
                                        )
                                    })
                                    .collect()
                            })
                            .track_scroll(&sp.list_scroll)
                            .size_full(),
                        )
                        .child(crate::components::scrollbar::uniform_list_scrollbar(
                            "sheet-scrollbar",
                            &sp.list_scroll,
                            tokens,
                        )),
                ),
        )
        // Bottom multi-sheet tab bar (when workbook has > 1 sheet)
        .when(sheet_names.len() > 1, |this| {
            this.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .h(px(30.))
                    .px_2()
                    .gap_1()
                    .bg(tokens.surface)
                    .border_t_1()
                    .border_color(tokens.border_subtle)
                    .children(sheet_names.into_iter().enumerate().map(|(idx, name)| {
                        let is_active = idx == active_sheet_idx;
                        div()
                            .id(("sheet-tab", idx))
                            .flex_none()
                            .px_2p5()
                            .py_0p5()
                            .rounded(px(5.))
                            .bg(if is_active {
                                tokens.paper
                            } else {
                                gpui::rgba(0x00000000)
                            })
                            .when(is_active, |this| {
                                this.border_1().border_color(tokens.border_subtle)
                            })
                            .text_xs()
                            .text_color(if is_active {
                                tokens.accent
                            } else {
                                tokens.text_secondary
                            })
                            .font_weight(if is_active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .cursor_pointer()
                            .hover(|s| s.bg(tokens.surface_raised))
                            .on_click(cx.listener(move |this, _ev, _w, cx| {
                                if let Some(s) = this.state.active_spreadsheet_mut() {
                                    s.switch_sheet(idx);
                                    cx.notify();
                                }
                            }))
                            .child(name)
                    })),
            )
        })
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_grid_row(
    r_idx: usize,
    row: &[omniview_format_spreadsheet::CellData],
    col_count: usize,
    col_w: f32,
    row_h: f32,
    is_frozen: bool,
    selected: Option<(usize, usize)>,
    active_hit: Option<(usize, usize)>,
    tokens: ThemeTokens,
    entity: gpui::Entity<OmniViewShell>,
) -> impl IntoElement + use<> {
    div()
        .id(("sheet-row", r_idx))
        .flex_none()
        .flex()
        .items_center()
        .h(px(row_h))
        .bg(if is_frozen {
            tokens.surface_sunken
        } else if r_idx % 2 == 1 {
            tokens.surface
        } else {
            tokens.paper
        })
        .border_b_1()
        .border_color(tokens.border_subtle)
        .child(
            div()
                .flex_none()
                .w(px(ROW_GUTTER_WIDTH))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(tokens.surface)
                .border_r_1()
                .border_color(tokens.border_subtle)
                .text_xs()
                .text_color(tokens.text_disabled)
                .child(format!("{}", r_idx + 1)),
        )
        .children((0..col_count).map(|c_idx| {
            let cell = row.get(c_idx);
            let val = cell.map(|c| c.value.clone()).unwrap_or_default();
            let has_formula = cell.is_some_and(|c| c.formula.is_some());
            let is_sel = selected == Some((r_idx, c_idx));
            let is_hit = active_hit == Some((r_idx, c_idx));
            let ent = entity.clone();

            div()
                .id(("cell", r_idx * 1024 + c_idx))
                .flex_none()
                .w(px(col_w))
                .h_full()
                .px_2()
                .flex()
                .items_center()
                .overflow_hidden()
                .border_r_1()
                .border_color(if is_sel {
                    tokens.accent
                } else {
                    tokens.border_subtle
                })
                .when(is_sel, |this| {
                    this.bg(tokens.accent_soft)
                        .border_1()
                        .border_color(tokens.accent)
                })
                .when(!is_sel && is_hit, |this| this.bg(tokens.accent_soft))
                .text_xs()
                .font_weight(if is_frozen {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if has_formula {
                    tokens.accent
                } else {
                    tokens.text_primary
                })
                .cursor_pointer()
                .on_click(move |_ev, _w, cx| {
                    ent.update(cx, |shell, cx| {
                        if let Some(s) = shell.state.active_spreadsheet_mut() {
                            s.selected_cell = Some((r_idx, c_idx));
                            cx.notify();
                        }
                    });
                })
                .child(div().min_w(px(0.)).truncate().child(val))
        }))
}
