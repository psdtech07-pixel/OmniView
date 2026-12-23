//! Root GPUI workspace view for OmniView (Papers simplicity + Okular multi-document power).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    ClipboardItem, Context, ExternalPaths, FocusHandle, Focusable, FontWeight, KeyDownEvent,
    MouseButton, MouseMoveEvent, MouseUpEvent, PathPromptOptions, ScrollDelta, ScrollEvent,
    ScrollHandle, Window, div, prelude::*, px,
};
use omniview_core::{ErrorCategory, LogEvent, TabId};
use omniview_document_editor::{clear_recovery_snapshot, save_file_atomic, save_recovery_snapshot};
use omniview_document_jobs::{CancellationToken, JobOutcome, JobPriority};
use omniview_document_source::{DocumentSource, LocalFileSource};
use omniview_format_ebook::EbookDocument;
use omniview_format_markdown::MarkdownDocument;
use omniview_format_media::{ComicArchive, ImageDocument};
use omniview_format_office::OfficeDocument;
use omniview_format_pdf::{ANNOTATION_COLOR_PRESETS, PdfError, PdfSession, SelectionMode};
use omniview_format_spreadsheet::SpreadsheetDocument;
use omniview_format_structured_data::StructuredDocument;
use omniview_format_text::TextDocument;
use zeroize::Zeroizing;

use crate::commands::{
    CloseActiveTab, CloseAllTabs, CloseOtherTabs, CommandId, CopySelection, DuplicateActiveTab,
    FormatDocument, NextTab, OpenFile, PrevTab, QuitApp, RedoEdit, ReopenClosedTab, ResetZoom,
    SaveAs, SaveFile, ToggleCommandPalette, ToggleDocumentInfo, ToggleEditMode, ToggleFavorite,
    ToggleFullscreen, ToggleSearch, ToggleSidebar, ToggleTheme, UndoEdit, ZoomIn, ZoomOut,
};
use crate::sidebar::render_sidebar;
use crate::themes::ThemeTokens;
use crate::ui::{
    apply_editor_key, badge, compact_primary_button, format_bytes, ghost_button, icon_button,
    menu_row, omniview_mark, pill_group, primary_button, segment_button, segment_icon_button,
    shell_button,
};
use crate::views::ebook::{LoadedEbook, render_ebook_view};
use crate::views::markdown::{
    LoadedMarkdown, MarkdownViewMode, PreparedMarkdown, render_markdown_view,
};
use crate::views::media::{
    ComicLayoutMode, LoadedComic, LoadedImage, render_comic_view, render_image_view,
    schedule_comic_prefetches,
};
use crate::views::office::{DocxPdfState, LoadedOffice, OfficeViewMode, render_office_view};
use crate::views::pdf::{
    LoadedPdf, PdfAnnotationTool, PdfLayoutMode, handle_pdf_mouse_move, handle_pdf_mouse_up,
    render_pdf_view, schedule_pdf_prefetches,
};
use crate::views::spreadsheet::{LoadedSpreadsheet, render_spreadsheet_view};
use crate::views::structured::{
    LoadedStructured, PreparedStructured, StructuredViewMode, render_structured_view,
};
use crate::views::text::{LoadedText, render_text_view};
use crate::workspace::{TabContent, WorkspaceState};

/// Drag payload carrying the source index of a tab being reordered.
#[derive(Debug, Clone, Copy)]
struct DraggedTab(usize);

/// Visual preview while dragging a tab.
struct DraggedTabPreview {
    title: String,
    tokens: ThemeTokens,
}

impl gpui::Render for DraggedTabPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2p5()
            .py_1()
            .rounded(px(6.))
            .bg(self.tokens.paper)
            .border_1()
            .border_color(self.tokens.accent)
            .text_xs()
            .text_color(self.tokens.text_primary)
            .child(self.title.clone())
    }
}

pub struct OmniViewShell {
    pub state: WorkspaceState,
    focus_handle: FocusHandle,
    tabs_scroll: ScrollHandle,
}

impl Focusable for OmniViewShell {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl OmniViewShell {
    pub fn new(cli_paths: Vec<PathBuf>, cx: &mut Context<Self>) -> Self {
        let mut shell = Self {
            state: WorkspaceState::initialize(cli_paths),
            focus_handle: cx.focus_handle(),
            tabs_scroll: ScrollHandle::new(),
        };
        // Kick off background loading for any restored session or CLI tabs.
        let initial_tabs: Vec<(TabId, PathBuf)> = shell
            .state
            .tabs
            .tabs()
            .iter()
            .map(|t| (t.id, t.path.clone()))
            .collect();
        for (tab_id, path) in initial_tabs {
            shell.schedule_load(tab_id, path, cx);
        }
        shell
    }

    pub fn open_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let opened = self.state.open_paths(paths);
        for (tab_id, path) in opened {
            if !self.state.contents.contains_key(&tab_id) {
                self.schedule_load(tab_id, path, cx);
            }
        }
        cx.notify();
    }

    fn schedule_load(&mut self, tab_id: TabId, path: PathBuf, cx: &mut Context<Self>) {
        if !path.exists() {
            self.state.contents.insert(
                tab_id,
                TabContent::Failed("File not found on disk (moved or deleted).".to_owned()),
            );
            return;
        }

        let base_dir = path.parent().map(Path::to_path_buf);
        let source: Arc<dyn DocumentSource> = Arc::new(LocalFileSource::new(path.clone()));
        let resolved_id = self
            .state
            .registry
            .resolve(source.as_ref())
            .ok()
            .map(|factory| factory.id());

        if resolved_id != Some("markdown")
            && resolved_id != Some("structured-data")
            && resolved_id != Some("pdf")
            && resolved_id != Some("text")
            && resolved_id != Some("image")
            && resolved_id != Some("comic")
            && resolved_id != Some("spreadsheet")
            && resolved_id != Some("office")
            && resolved_id != Some("ebook")
        {
            self.state.contents.insert(
                tab_id,
                TabContent::Unsupported(
                    "Dedicated viewer module for this format is queued in the v1.0 roadmap."
                        .to_owned(),
                ),
            );
            return;
        }

        if resolved_id == Some("pdf") {
            self.schedule_pdf_load(tab_id, path, None, cx);
            return;
        }

        let token = CancellationToken::new();
        let generation = self.state.next_generation();
        self.state.cancel_tokens.insert(tab_id, token.clone());
        self.state.contents.insert(tab_id, TabContent::Loading);
        let dark = self.state.theme_mode.is_dark();
        let file_path = path.clone();

        enum PreparedDoc {
            Markdown(PreparedMarkdown),
            Structured(PreparedStructured),
            Text(TextDocument),
            Image(ImageDocument),
            Comic(ComicArchive),
            Spreadsheet(SpreadsheetDocument),
            Office(OfficeDocument),
            Ebook(EbookDocument),
        }

        let ebook_base_dir = base_dir.clone();
        let submit =
            self.state
                .scheduler
                .submit(JobPriority::High, generation, token, move |cancel| {
                    if cancel.is_cancelled() {
                        return Err(omniview_core::AppError::new(
                            ErrorCategory::Cancelled,
                            "open_document",
                            "cancelled",
                        ));
                    }
                    let limits = omniview_document_security::SecurityLimits::default();
                    if resolved_id == Some("structured-data") {
                        let doc = StructuredDocument::from_source(source.as_ref())?;
                        Ok(PreparedDoc::Structured(PreparedStructured::build(
                            doc, dark,
                        )))
                    } else if resolved_id == Some("text") {
                        let doc = TextDocument::from_source(source.as_ref())?;
                        Ok(PreparedDoc::Text(doc))
                    } else if resolved_id == Some("image") {
                        let doc = ImageDocument::from_source(source.as_ref(), &limits)?;
                        Ok(PreparedDoc::Image(doc))
                    } else if resolved_id == Some("comic") {
                        let archive = ComicArchive::from_source(source.as_ref(), &limits)?;
                        Ok(PreparedDoc::Comic(archive))
                    } else if resolved_id == Some("spreadsheet") {
                        let doc = SpreadsheetDocument::from_source(source.as_ref(), &limits)?;
                        Ok(PreparedDoc::Spreadsheet(doc))
                    } else if resolved_id == Some("office") {
                        let doc = OfficeDocument::from_source(source.as_ref(), &limits)?;
                        Ok(PreparedDoc::Office(doc))
                    } else if resolved_id == Some("ebook") {
                        let doc = EbookDocument::from_source(
                            source.as_ref(),
                            ebook_base_dir.as_deref(),
                            &limits,
                        )?;
                        Ok(PreparedDoc::Ebook(doc))
                    } else {
                        let doc = MarkdownDocument::open_from_source(source.as_ref())?;
                        Ok(PreparedDoc::Markdown(PreparedMarkdown::build(doc, dark)))
                    }
                });

        let Ok((_job_id, rx)) = submit else {
            self.state.contents.insert(
                tab_id,
                TabContent::Failed("Background job queue is busy. Try again.".to_owned()),
            );
            return;
        };

        cx.spawn(async move |this, cx| {
            loop {
                match rx.try_recv() {
                    Ok(outcome) => {
                        let _ = this.update(cx, |shell, cx| {
                            shell.state.cancel_tokens.remove(&tab_id);
                            let still_open = shell.state.tabs.tabs().iter().any(|t| t.id == tab_id);
                            if !still_open {
                                return;
                            }
                            match outcome {
                                JobOutcome::Completed {
                                    value: PreparedDoc::Markdown(value),
                                    ..
                                } => {
                                    shell.state.contents.insert(
                                        tab_id,
                                        TabContent::Markdown(Box::new(
                                            LoadedMarkdown::from_prepared(
                                                value,
                                                file_path.clone(),
                                                base_dir.clone(),
                                            ),
                                        )),
                                    );
                                }
                                JobOutcome::Completed {
                                    value: PreparedDoc::Structured(value),
                                    ..
                                } => {
                                    shell.state.contents.insert(
                                        tab_id,
                                        TabContent::Structured(Box::new(
                                            LoadedStructured::from_prepared(
                                                value,
                                                file_path.clone(),
                                            ),
                                        )),
                                    );
                                }
                                JobOutcome::Completed {
                                    value: PreparedDoc::Text(doc),
                                    ..
                                } => {
                                    shell.state.contents.insert(
                                        tab_id,
                                        TabContent::Text(Box::new(LoadedText::from_document(
                                            doc,
                                            file_path.clone(),
                                        ))),
                                    );
                                }
                                JobOutcome::Completed {
                                    value: PreparedDoc::Image(doc),
                                    ..
                                } => {
                                    shell.state.contents.insert(
                                        tab_id,
                                        TabContent::Image(Box::new(LoadedImage::from_document(
                                            doc,
                                        ))),
                                    );
                                }
                                JobOutcome::Completed {
                                    value: PreparedDoc::Comic(archive),
                                    ..
                                } => {
                                    let mut loaded = LoadedComic::from_archive(archive);
                                    if let Ok(Some(pos)) =
                                        shell.state.history.load_reading_position(&file_path)
                                    {
                                        loaded.go_to_page(pos.page_index);
                                        loaded.zoom_percent = pos.zoom_percent.clamp(25, 800);
                                        loaded.rotation_deg = pos.rotation_deg % 360;
                                        loaded.layout = ComicLayoutMode::from_u8(pos.layout_mode);
                                    }
                                    shell
                                        .state
                                        .contents
                                        .insert(tab_id, TabContent::Comic(Box::new(loaded)));
                                    schedule_comic_prefetches(shell, tab_id, cx);
                                }
                                JobOutcome::Completed {
                                    value: PreparedDoc::Spreadsheet(doc),
                                    ..
                                } => {
                                    shell.state.contents.insert(
                                        tab_id,
                                        TabContent::Spreadsheet(Box::new(
                                            LoadedSpreadsheet::from_document(doc),
                                        )),
                                    );
                                }
                                JobOutcome::Completed {
                                    value: PreparedDoc::Office(doc),
                                    ..
                                } => {
                                    let use_helper = matches!(
                                        doc.kind,
                                        omniview_format_office::OfficeKind::Docx
                                            | omniview_format_office::OfficeKind::Odt
                                            | omniview_format_office::OfficeKind::Pptx
                                    );
                                    shell.state.contents.insert(
                                        tab_id,
                                        TabContent::Office(Box::new(LoadedOffice::from_document(
                                            doc,
                                        ))),
                                    );
                                    if use_helper {
                                        shell.schedule_wordcraft_load(
                                            tab_id,
                                            file_path.clone(),
                                            cx,
                                        );
                                    }
                                }
                                JobOutcome::Completed {
                                    value: PreparedDoc::Ebook(doc),
                                    ..
                                } => {
                                    let mut loaded = LoadedEbook::from_document(doc);
                                    if let Ok(Some(pos)) =
                                        shell.state.history.load_reading_position(&file_path)
                                    {
                                        loaded.go_to_chapter(pos.page_index);
                                        if (12..=32).contains(&pos.zoom_percent) {
                                            loaded.font_size_px = pos.zoom_percent;
                                        }
                                        loaded.line_spacing =
                                            crate::views::ebook::LineSpacing::from_u8(
                                                pos.layout_mode,
                                            );
                                    }
                                    shell
                                        .state
                                        .contents
                                        .insert(tab_id, TabContent::Ebook(Box::new(loaded)));
                                }
                                JobOutcome::Failed { error, .. } => {
                                    shell
                                        .state
                                        .contents
                                        .insert(tab_id, TabContent::Failed(error.to_string()));
                                }
                                JobOutcome::Cancelled { .. } => {}
                            }
                            cx.notify();
                        });
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(12))
                            .await;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                }
            }
        })
        .detach();
    }

    fn schedule_pdf_load(
        &mut self,
        tab_id: TabId,
        path: PathBuf,
        password: Option<Zeroizing<String>>,
        cx: &mut Context<Self>,
    ) {
        self.state.contents.insert(tab_id, TabContent::Loading);
        let load_path = path.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    PdfSession::open_path(
                        load_path,
                        password,
                        omniview_document_security::SecurityLimits::default(),
                    )
                })
                .await;
            let _ = this.update(cx, |shell, cx| {
                let still_open = shell.state.tabs.tabs().iter().any(|t| t.id == tab_id);
                if !still_open {
                    return;
                }
                match result {
                    Ok(session) => {
                        let mut loaded = LoadedPdf::new(Arc::new(session), path.clone());
                        if let Ok(Some(pos)) = shell.state.history.load_reading_position(&path) {
                            loaded.zoom_percent = pos.zoom_percent.clamp(25, 400);
                            loaded.rotation_deg = pos.rotation_deg % 360;
                            loaded.layout = PdfLayoutMode::from_u8(pos.layout_mode);
                            loaded.go_to_page(pos.page_index, false);
                        }
                        shell
                            .state
                            .contents
                            .insert(tab_id, TabContent::Pdf(Box::new(loaded)));
                        schedule_pdf_prefetches(shell, tab_id, cx);
                    }
                    Err(PdfError::PasswordRequired) => {
                        shell.state.contents.insert(
                            tab_id,
                            TabContent::PasswordRequired {
                                path: path.clone(),
                                wrong_attempt: false,
                                buffer: Zeroizing::new(String::new()),
                            },
                        );
                    }
                    Err(PdfError::WrongPassword) => {
                        shell.state.contents.insert(
                            tab_id,
                            TabContent::PasswordRequired {
                                path: path.clone(),
                                wrong_attempt: true,
                                buffer: Zeroizing::new(String::new()),
                            },
                        );
                    }
                    Err(err) => {
                        shell
                            .state
                            .contents
                            .insert(tab_id, TabContent::Failed(err.to_string()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn schedule_wordcraft_load(
        &mut self,
        tab_id: TabId,
        doc_path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let (kind_label, is_deckcraft) =
            if let Some(TabContent::Office(off)) = self.state.contents.get_mut(&tab_id) {
                if matches!(off.docx_pdf, DocxPdfState::Loading) {
                    return;
                }
                off.docx_pdf = DocxPdfState::Loading;
                (off.kind().label(), off.uses_deckcraft())
            } else {
                return;
            };
        let engine_name = if is_deckcraft {
            "DeckCraft"
        } else {
            "WordCraft"
        };

        let cache_dir = self.state.wordcraft_cache_dir.clone();
        let path_for_worker = doc_path.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let converted = if is_deckcraft {
                        omniview_format_office::wordcraft::convert_pptx_cached(
                            &path_for_worker,
                            &cache_dir,
                            None,
                        )
                    } else {
                        omniview_format_office::wordcraft::convert_docx_cached(
                            &path_for_worker,
                            &cache_dir,
                            None,
                        )
                    }
                    .map_err(|e| e.to_string())?;
                    let session = PdfSession::open_path(
                        converted.pdf_path.clone(),
                        None,
                        omniview_document_security::SecurityLimits::default(),
                    )
                    .map_err(|e| e.to_string())?;
                    Ok::<_, String>((converted.pdf_path, session, converted.cache_hit))
                })
                .await;

            let _ = this.update(cx, |shell, cx| {
                let Some(TabContent::Office(off)) = shell.state.contents.get_mut(&tab_id) else {
                    return;
                };
                match result {
                    Ok((pdf_path, session, cache_hit)) => {
                        let mut loaded = LoadedPdf::new(Arc::new(session), pdf_path);
                        if let Ok(Some(pos)) = shell.state.history.load_reading_position(&doc_path)
                        {
                            loaded.zoom_percent = pos.zoom_percent.clamp(25, 400);
                            loaded.rotation_deg = pos.rotation_deg % 360;
                            loaded.layout = PdfLayoutMode::from_u8(pos.layout_mode);
                            loaded.go_to_page(pos.page_index, false);
                        }
                        off.docx_pdf = DocxPdfState::Ready(Box::new(loaded));
                        if !cache_hit {
                            shell.state.status_notice = Some(format!(
                                "Rendered {kind_label} Original view via {engine_name}"
                            ));
                        }
                        schedule_pdf_prefetches(shell, tab_id, cx);
                    }
                    Err(msg) => {
                        off.docx_pdf = DocxPdfState::Failed(msg);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn select_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.state.tabs.select_index(index) {
            self.state.persist_session();
            cx.notify();
        }
    }

    pub fn close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        let closing_id = self.state.tabs.tabs().get(index).map(|t| t.id);
        if self.state.tabs.close_index(index).is_some() {
            if let Some(id) = closing_id {
                self.state.cancel_tab_job(id);
            }
            self.state.persist_session();
            cx.notify();
        }
    }

    pub fn move_tab(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        if self.state.tabs.move_tab(from, to) {
            self.state.persist_session();
            cx.notify();
        }
    }

    pub fn toggle_favorite_path(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.state.toggle_favorite_path(path);
        cx.notify();
    }

    fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.state.theme_mode = self.state.theme_mode.toggle();
        let dark = self.state.theme_mode.is_dark();
        for content in self.state.contents.values_mut() {
            match content {
                TabContent::Markdown(md) => md.ensure_highlights_for(dark),
                TabContent::Structured(st) => st.ensure_highlights_for(dark),
                _ => {}
            }
        }
        LogEvent::info(
            "ui.theme",
            format!("switched theme to {}", self.state.theme_mode.label()),
        );
        self.state.persist_session();
        cx.notify();
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.state.sidebar_open = !self.state.sidebar_open;
        self.state.persist_session();
        cx.notify();
    }

    fn prompt_open_file(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Open Document".into()),
        });

        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let _ = this.update(cx, |shell, cx| {
                shell.open_paths(&paths, cx);
            });
        })
        .detach();
    }

    fn prompt_save_as(&mut self, cx: &mut Context<Self>) {
        let Some(active) = self.state.active_tab() else {
            return;
        };
        let suggested = active.title.clone();
        let dir = active
            .path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let tab_id = active.id;
        let receiver = cx.prompt_for_new_path(&dir, Some(&suggested));

        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(dest))) = receiver.await else {
                return;
            };
            let _ = this.update(cx, |shell, cx| {
                let saved = match shell.state.contents.get_mut(&tab_id) {
                    Some(TabContent::Markdown(md)) => md.editor.save_as(&dest),
                    Some(TabContent::Structured(st)) => st.editor.save_as(&dest),
                    Some(TabContent::Text(txt)) => {
                        if txt.truncated {
                            shell.state.status_notice =
                                Some("Large truncated file is read-only".to_owned());
                            cx.notify();
                            return;
                        }
                        txt.editor.save_as(&dest)
                    }
                    Some(content) if content.as_pdf().is_some() => {
                        let pdf = content.as_pdf_mut().expect("checked above");
                        let res = pdf.session.save_as(&dest).and_then(|()| {
                            // Verify saved PDF reopens cleanly before updating baseline & clearing dirty.
                            PdfSession::open_path(
                                dest.clone(),
                                None,
                                omniview_document_security::SecurityLimits::default(),
                            )
                            .map(|_| ())
                            .map_err(|e| e.into_app_error("verify_saved_pdf"))
                        });
                        if res.is_ok() {
                            pdf.baseline_path = dest.clone();
                            pdf.dirty = false;
                            pdf.dirty_depth = 0;
                            pdf.undo_stack.clear();
                            pdf.redo_stack.clear();
                        }
                        res
                    }
                    _ => return,
                };
                match saved {
                    Ok(()) => {
                        if let Some(dir) = shell
                            .state
                            .session_path
                            .as_ref()
                            .and_then(|p| p.parent())
                            .map(|d| d.join("recovery"))
                        {
                            clear_recovery_snapshot(&dir, &tab_id.to_string());
                        }
                        shell.state.status_notice = Some("Saved As".to_owned());
                    }
                    Err(err) => {
                        shell.state.status_notice = Some(err.message().to_owned());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn execute_command(&mut self, id: CommandId, window: &mut Window, cx: &mut Context<Self>) {
        self.state.close_palette();
        match id {
            CommandId::OpenFile => self.prompt_open_file(cx),
            CommandId::ToggleSidebar => self.toggle_sidebar(cx),
            CommandId::ToggleTheme => self.toggle_theme(cx),
            CommandId::ToggleFullscreen => window.toggle_fullscreen(),
            CommandId::ToggleSearch => {
                self.state.search_open = !self.state.search_open;
            }
            CommandId::ToggleDocumentInfo => {
                self.state.more_menu_open = false;
                self.state.info_open = !self.state.info_open;
            }
            CommandId::ZoomIn => {
                if let Some(tab_id) = self.state.active_tab().map(|t| t.id)
                    && let Some(pdf) = self.state.active_pdf_mut()
                {
                    pdf.zoom_in();
                    schedule_pdf_prefetches(self, tab_id, cx);
                } else if let Some(md) = self.state.active_markdown_mut() {
                    md.zoom_in();
                } else if let Some(img) = self.state.active_image_mut() {
                    img.zoom_in();
                } else if let Some(comic) = self.state.active_comic_mut() {
                    comic.zoom_in();
                } else if let Some(sp) = self.state.active_spreadsheet_mut() {
                    sp.zoom_in();
                } else if let Some(off) = self.state.active_office_mut() {
                    off.zoom_in();
                } else if let Some(book) = self.state.active_ebook_mut() {
                    book.zoom_in();
                }
            }
            CommandId::ZoomOut => {
                if let Some(tab_id) = self.state.active_tab().map(|t| t.id)
                    && let Some(pdf) = self.state.active_pdf_mut()
                {
                    pdf.zoom_out();
                    schedule_pdf_prefetches(self, tab_id, cx);
                } else if let Some(md) = self.state.active_markdown_mut() {
                    md.zoom_out();
                } else if let Some(img) = self.state.active_image_mut() {
                    img.zoom_out();
                } else if let Some(comic) = self.state.active_comic_mut() {
                    comic.zoom_out();
                } else if let Some(sp) = self.state.active_spreadsheet_mut() {
                    sp.zoom_out();
                } else if let Some(off) = self.state.active_office_mut() {
                    off.zoom_out();
                } else if let Some(book) = self.state.active_ebook_mut() {
                    book.zoom_out();
                }
            }
            CommandId::ResetZoom => {
                if let Some(tab_id) = self.state.active_tab().map(|t| t.id)
                    && let Some(pdf) = self.state.active_pdf_mut()
                {
                    pdf.reset_zoom();
                    schedule_pdf_prefetches(self, tab_id, cx);
                } else if let Some(md) = self.state.active_markdown_mut() {
                    md.reset_zoom();
                } else if let Some(img) = self.state.active_image_mut() {
                    img.fit_window();
                } else if let Some(comic) = self.state.active_comic_mut() {
                    comic.fit_window();
                } else if let Some(sp) = self.state.active_spreadsheet_mut() {
                    sp.reset_zoom();
                } else if let Some(off) = self.state.active_office_mut() {
                    off.reset_zoom();
                } else if let Some(book) = self.state.active_ebook_mut() {
                    book.reset_zoom();
                }
            }
            CommandId::CopySelection => {
                if let Some(pdf) = self.state.active_pdf() {
                    let (text, notice) = pdf.copy_text();
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    self.state.status_notice = Some(notice.to_owned());
                } else if let Some(md) = self.state.active_markdown() {
                    let (text, notice) = md.copy_text();
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    self.state.status_notice = Some(notice.to_owned());
                } else if let Some(st) = self.state.active_structured() {
                    let (text, notice) = st.copy_text();
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    self.state.status_notice = Some(notice.to_owned());
                } else if let Some(txt) = self.state.active_text() {
                    let (text, notice) = txt.copy_text();
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    self.state.status_notice = Some(notice.to_owned());
                } else if let Some(sp) = self.state.active_spreadsheet() {
                    let (text, notice) = sp.copy_text();
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    self.state.status_notice = Some(notice.to_owned());
                } else if let Some(off) = self.state.active_office() {
                    let (text, notice) = off.copy_text();
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    self.state.status_notice = Some(notice.to_owned());
                }
            }
            CommandId::SaveFile => {
                let rec_dir = self
                    .state
                    .session_path
                    .as_ref()
                    .and_then(|p| p.parent())
                    .map(|d| d.join("recovery"));
                let active_key = self.state.active_tab().map(|t| t.id.to_string());
                if let Some(md) = self.state.active_markdown_mut() {
                    match md.editor.save(false) {
                        Ok(()) => {
                            if let (Some(dir), Some(key)) = (&rec_dir, &active_key) {
                                clear_recovery_snapshot(dir, key);
                            }
                            self.state.status_notice = Some("Saved Markdown".to_owned());
                        }
                        Err(err) => self.state.status_notice = Some(err.message().to_owned()),
                    }
                } else if let Some(st) = self.state.active_structured_mut() {
                    match st.editor.save(false) {
                        Ok(()) => {
                            if let (Some(dir), Some(key)) = (&rec_dir, &active_key) {
                                clear_recovery_snapshot(dir, key);
                            }
                            self.state.status_notice = Some("Saved".to_owned());
                        }
                        Err(err) => self.state.status_notice = Some(err.message().to_owned()),
                    }
                } else if let Some(txt) = self.state.active_text_mut() {
                    if txt.truncated {
                        self.state.status_notice =
                            Some("Large truncated file is read-only".to_owned());
                    } else {
                        match txt.editor.save(false) {
                            Ok(()) => {
                                if let (Some(dir), Some(key)) = (&rec_dir, &active_key) {
                                    clear_recovery_snapshot(dir, key);
                                }
                                self.state.status_notice = Some("Saved".to_owned());
                            }
                            Err(err) => self.state.status_notice = Some(err.message().to_owned()),
                        }
                    }
                }
            }
            CommandId::SaveAs => self.prompt_save_as(cx),
            CommandId::ToggleEditMode => {
                if let Some(md) = self.state.active_markdown_mut() {
                    md.editing = !md.editing;
                    if md.editing && md.mode == MarkdownViewMode::Rendered {
                        md.mode = MarkdownViewMode::Split;
                    }
                    self.state.status_notice = Some(if md.editing {
                        "Edit mode on (Ctrl+S to save)".to_owned()
                    } else {
                        "Edit mode off".to_owned()
                    });
                } else if let Some(st) = self.state.active_structured_mut() {
                    st.editing = !st.editing;
                    if st.editing && st.mode == StructuredViewMode::Tree {
                        st.mode = StructuredViewMode::Split;
                    }
                    self.state.status_notice = Some(if st.editing {
                        "Edit mode on (Ctrl+S to save)".to_owned()
                    } else {
                        "Edit mode off".to_owned()
                    });
                } else if let Some(txt) = self.state.active_text_mut() {
                    if !txt.can_edit() {
                        self.state.status_notice =
                            Some("Large truncated file opens read-only".to_owned());
                    } else {
                        txt.editing = !txt.editing;
                        self.state.status_notice = Some(if txt.editing {
                            "Edit mode on (Ctrl+S to save)".to_owned()
                        } else {
                            "Edit mode off".to_owned()
                        });
                    }
                }
            }
            CommandId::FormatDocument => {
                let dark = self.state.theme_mode.is_dark();
                if let Some(st) = self.state.active_structured_mut() {
                    match st.format_in_place(dark) {
                        Ok(()) => self.state.status_notice = Some("Formatted".to_owned()),
                        Err(diag) => {
                            self.state.status_notice =
                                Some(format!("Format failed (line {})", diag.line));
                        }
                    }
                }
            }
            CommandId::UndoEdit => {
                let dark = self.state.theme_mode.is_dark();
                if let Some(tab_id) = self.state.active_tab().map(|t| t.id)
                    && self.state.active_pdf().is_some_and(LoadedPdf::can_undo)
                {
                    let res = self.state.active_pdf_mut().map(LoadedPdf::undo_annotation);
                    if let Some(Ok(msg)) = res {
                        self.state.status_notice = Some(msg.to_owned());
                        schedule_pdf_prefetches(self, tab_id, cx);
                    } else if let Some(Err(e)) = res {
                        self.state.status_notice = Some(format!("Undo failed: {e}"));
                    }
                } else if let Some(md) = self.state.active_markdown_mut()
                    && md.editor.undo()
                {
                    md.refresh_after_edit(dark);
                    self.state.status_notice = Some("Undid edit".to_owned());
                } else if let Some(st) = self.state.active_structured_mut()
                    && st.editor.undo()
                {
                    st.revalidate(dark);
                    self.state.status_notice = Some("Undid edit".to_owned());
                } else if let Some(txt) = self.state.active_text_mut()
                    && txt.editor.undo()
                {
                    self.state.status_notice = Some("Undid edit".to_owned());
                }
            }
            CommandId::RedoEdit => {
                let dark = self.state.theme_mode.is_dark();
                if let Some(tab_id) = self.state.active_tab().map(|t| t.id)
                    && self.state.active_pdf().is_some_and(LoadedPdf::can_redo)
                {
                    let res = self.state.active_pdf_mut().map(LoadedPdf::redo_annotation);
                    if let Some(Ok(msg)) = res {
                        self.state.status_notice = Some(msg.to_owned());
                        schedule_pdf_prefetches(self, tab_id, cx);
                    } else if let Some(Err(e)) = res {
                        self.state.status_notice = Some(format!("Redo failed: {e}"));
                    }
                } else if let Some(md) = self.state.active_markdown_mut()
                    && md.editor.redo()
                {
                    md.refresh_after_edit(dark);
                    self.state.status_notice = Some("Redid edit".to_owned());
                } else if let Some(st) = self.state.active_structured_mut()
                    && st.editor.redo()
                {
                    st.revalidate(dark);
                    self.state.status_notice = Some("Redid edit".to_owned());
                } else if let Some(txt) = self.state.active_text_mut()
                    && txt.editor.redo()
                {
                    self.state.status_notice = Some("Redid edit".to_owned());
                }
            }
            CommandId::ToggleFavorite => {
                if let Some(path) = self.state.active_tab().map(|t| t.path.clone()) {
                    self.toggle_favorite_path(&path, cx);
                }
            }
            CommandId::DuplicateActiveTab => {
                if let Some(new_id) = self.state.tabs.duplicate_active()
                    && let Some(path) = self.state.active_tab().map(|t| t.path.clone())
                {
                    self.schedule_load(new_id, path, cx);
                    self.state.persist_session();
                }
            }
            CommandId::NextTab => {
                self.state.tabs.next_tab();
                self.state.persist_session();
            }
            CommandId::PrevTab => {
                self.state.tabs.prev_tab();
                self.state.persist_session();
            }
            CommandId::CloseActiveTab => {
                self.persist_active_pdf_position();
                if let Some(id) = self.state.active_tab().map(|t| t.id) {
                    self.state.cancel_tab_job(id);
                }
                if self.state.tabs.close_active().is_some() {
                    self.state.persist_session();
                }
            }
            CommandId::CloseOtherTabs => {
                let keep = self.state.active_tab().map(|t| t.id);
                self.state.contents.retain(|id, _| Some(*id) == keep);
                self.state.cancel_tokens.retain(|id, tok| {
                    if Some(*id) != keep {
                        tok.cancel();
                        false
                    } else {
                        true
                    }
                });
                self.state.tabs.close_others();
                self.state.persist_session();
            }
            CommandId::CloseAllTabs => {
                for (_, tok) in self.state.cancel_tokens.drain() {
                    tok.cancel();
                }
                self.state.contents.clear();
                self.state.tabs.close_all();
                self.state.persist_session();
            }
            CommandId::ReopenClosedTab => {
                if let Some(new_id) = self.state.tabs.reopen_last_closed()
                    && let Some(path) = self.state.active_tab().map(|t| t.path.clone())
                {
                    self.schedule_load(new_id, path, cx);
                    self.state.persist_session();
                }
            }
            CommandId::QuitApp => {
                self.persist_all_pdf_positions();
                cx.quit();
            }
        }
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;

        if key == "escape" {
            if self.state.more_menu_open || self.state.info_open {
                self.state.close_overlays();
                cx.notify();
                return;
            }
            if let Some(tab_id) = self.state.active_tab().map(|t| t.id)
                && self
                    .state
                    .active_pdf()
                    .is_some_and(|p| p.inline_text_box.is_some())
            {
                if let Some(pdf) = self.state.active_pdf_mut() {
                    match pdf.commit_inline_text_box() {
                        Ok(Some(msg)) => {
                            self.state.status_notice = Some(msg.to_owned());
                            schedule_pdf_prefetches(self, tab_id, cx);
                        }
                        Err(err) => self.state.status_notice = Some(err),
                        Ok(None) => {}
                    }
                }
                cx.notify();
                return;
            }
            if let Some(pdf) = self.state.active_pdf_mut()
                && (pdf.note_editor.is_some()
                    || pdf.organize_pages.is_some()
                    || pdf.discard_confirm_open
                    || pdf.color_picker_open)
            {
                pdf.note_editor = None;
                pdf.organize_pages = None;
                pdf.discard_confirm_open = false;
                pdf.color_picker_open = false;
                cx.notify();
                return;
            }
        }

        // Keyboard input for the Organize Pages range field (e.g. "1-3, 5").
        if self
            .state
            .active_pdf()
            .is_some_and(|p| p.organize_pages.is_some())
        {
            if key == "backspace" {
                if let Some(pdf) = self.state.active_pdf_mut()
                    && let Some(ref mut org) = pdf.organize_pages
                {
                    org.range_input.pop();
                    org.error = None;
                }
                cx.notify();
                return;
            }
            if key == "enter" {
                if let Some(pdf) = self.state.active_pdf_mut()
                    && let Some(ref mut org) = pdf.organize_pages
                {
                    let total = pdf.info.page_count;
                    match omniview_format_pdf::parse_page_spec(&org.range_input, total) {
                        Ok(idxs) => {
                            org.pages = idxs.into_iter().map(|i| (i, 0)).collect();
                            org.error = None;
                        }
                        Err(e) => org.error = Some(e.to_string()),
                    }
                }
                cx.notify();
                return;
            }
            if !mods.control && !mods.alt && !mods.platform {
                let ch = event.keystroke.key_char.as_deref().or(if key.len() == 1 {
                    Some(key)
                } else {
                    None
                });
                if let Some(s) = ch
                    && s.chars()
                        .all(|c| c.is_ascii_digit() || matches!(c, ',' | '-' | ' '))
                    && let Some(pdf) = self.state.active_pdf_mut()
                    && let Some(ref mut org) = pdf.organize_pages
                {
                    org.range_input.push_str(s);
                    org.error = None;
                    cx.notify();
                }
            }
            return;
        }

        // Keyboard input when the MS-Word-style inline FreeText box is active.
        if let Some(tab_id) = self.state.active_tab().map(|t| t.id)
            && self
                .state
                .active_pdf()
                .is_some_and(|p| p.inline_text_box.is_some())
        {
            match key {
                "enter" if mods.control || mods.platform => {
                    if let Some(pdf) = self.state.active_pdf_mut() {
                        match pdf.commit_inline_text_box() {
                            Ok(Some(msg)) => {
                                self.state.status_notice = Some(msg.to_owned());
                                schedule_pdf_prefetches(self, tab_id, cx);
                            }
                            Err(err) => self.state.status_notice = Some(err),
                            Ok(None) => {}
                        }
                    }
                    cx.notify();
                }
                "enter" => {
                    if let Some(pdf) = self.state.active_pdf_mut()
                        && let Some(ref mut tb) = pdf.inline_text_box
                    {
                        tb.text.push('\n');
                        cx.notify();
                    }
                }
                "backspace" => {
                    if let Some(pdf) = self.state.active_pdf_mut()
                        && let Some(ref mut tb) = pdf.inline_text_box
                    {
                        tb.text.pop();
                        cx.notify();
                    }
                }
                "space" if !mods.control && !mods.alt && !mods.platform => {
                    if let Some(pdf) = self.state.active_pdf_mut()
                        && let Some(ref mut tb) = pdf.inline_text_box
                    {
                        tb.text.push(' ');
                        cx.notify();
                    }
                }
                _ if !mods.control && !mods.alt && !mods.platform => {
                    let ch = event.keystroke.key_char.as_deref().or(if key.len() == 1 {
                        Some(key)
                    } else {
                        None
                    });
                    if let Some(s) = ch
                        && !s.is_empty()
                        && s.chars().all(|c| !c.is_control())
                        && let Some(pdf) = self.state.active_pdf_mut()
                        && let Some(ref mut tb) = pdf.inline_text_box
                    {
                        tb.text.push_str(s);
                        cx.notify();
                    }
                }
                _ => {}
            }
            return;
        }

        // Keyboard input when the PDF Note / Annotation editor modal is open.
        if let Some(tab_id) = self.state.active_tab().map(|t| t.id)
            && self
                .state
                .active_pdf()
                .is_some_and(|p| p.note_editor.is_some())
        {
            match key {
                "enter" if mods.shift => {
                    if let Some(pdf) = self.state.active_pdf_mut()
                        && let Some(ref mut ed) = pdf.note_editor
                    {
                        ed.text.push('\n');
                        cx.notify();
                    }
                }
                "enter" => {
                    self.commit_pdf_note_editor(tab_id, cx);
                }
                "backspace" => {
                    if let Some(pdf) = self.state.active_pdf_mut()
                        && let Some(ref mut ed) = pdf.note_editor
                    {
                        ed.text.pop();
                        cx.notify();
                    }
                }
                "space" if !mods.control && !mods.alt && !mods.platform => {
                    if let Some(pdf) = self.state.active_pdf_mut()
                        && let Some(ref mut ed) = pdf.note_editor
                    {
                        ed.text.push(' ');
                        cx.notify();
                    }
                }
                _ if !mods.control && !mods.alt && !mods.platform => {
                    let ch = event.keystroke.key_char.as_deref().or(if key.len() == 1 {
                        Some(key)
                    } else {
                        None
                    });
                    if let Some(s) = ch
                        && !s.is_empty()
                        && s.chars().all(|c| !c.is_control())
                        && let Some(pdf) = self.state.active_pdf_mut()
                        && let Some(ref mut ed) = pdf.note_editor
                    {
                        ed.text.push_str(s);
                        cx.notify();
                    }
                }
                _ => {}
            }
            return;
        }

        if self.state.palette_open {
            match key {
                "escape" => {
                    self.state.close_palette();
                    cx.notify();
                }
                "up" => {
                    self.state.move_palette_selection(-1);
                    cx.notify();
                }
                "down" => {
                    self.state.move_palette_selection(1);
                    cx.notify();
                }
                "enter" => {
                    let cmds = self.state.filtered_commands();
                    if let Some(cmd) = cmds.get(self.state.palette_selected) {
                        let id = cmd.id;
                        self.execute_command(id, window, cx);
                    }
                }
                "backspace" => {
                    self.state.palette_query.pop();
                    self.state.palette_selected = 0;
                    cx.notify();
                }
                "space" if !mods.control && !mods.alt && !mods.platform => {
                    self.state.palette_query.push(' ');
                    self.state.palette_selected = 0;
                    cx.notify();
                }
                other if !mods.control && !mods.alt && !mods.platform && other.len() == 1 => {
                    self.state.palette_query.push_str(other);
                    self.state.palette_selected = 0;
                    cx.notify();
                }
                _ => {}
            }
            return;
        }

        if let Some(st) = self.state.active_structured()
            && st.editing
        {
            // Forward live keystrokes into the structured-data TextEditor.
            let dark = self.state.theme_mode.is_dark();
            let rec_dir = self
                .state
                .session_path
                .as_ref()
                .and_then(|p| p.parent())
                .map(|d| d.join("recovery"));
            let active_key = self.state.active_tab().map(|t| t.id.to_string());
            if let Some(st) = self.state.active_structured_mut() {
                let (handled, changed) = apply_editor_key(&mut st.editor, event);
                if handled {
                    if changed {
                        st.revalidate(dark);
                        if let (Some(dir), Some(key)) = (&rec_dir, &active_key) {
                            let _ = save_recovery_snapshot(dir, key, st.editor.text());
                        }
                    }
                    cx.notify();
                }
            }
            return;
        }

        if let Some(txt) = self.state.active_text()
            && txt.editing
            && !self.state.search_open
        {
            // Forward live keystrokes into the TXT/LOG TextEditor.
            let rec_dir = self
                .state
                .session_path
                .as_ref()
                .and_then(|p| p.parent())
                .map(|d| d.join("recovery"));
            let active_key = self.state.active_tab().map(|t| t.id.to_string());
            if let Some(txt) = self.state.active_text_mut() {
                let (handled, changed) = apply_editor_key(&mut txt.editor, event);
                if handled {
                    let (ln, _) = txt.editor.cursor_line_col();
                    txt.list_scroll
                        .scroll_to_item(ln.saturating_sub(1), gpui::ScrollStrategy::Center);
                    if changed && let (Some(dir), Some(key)) = (&rec_dir, &active_key) {
                        let _ = save_recovery_snapshot(dir, key, txt.editor.text());
                    }
                    cx.notify();
                }
            }
            return;
        }

        if let Some(md) = self.state.active_markdown()
            && md.editing
            && !self.state.search_open
        {
            // Forward live keystrokes into the Markdown TextEditor (live Split preview!).
            let dark = self.state.theme_mode.is_dark();
            let rec_dir = self
                .state
                .session_path
                .as_ref()
                .and_then(|p| p.parent())
                .map(|d| d.join("recovery"));
            let active_key = self.state.active_tab().map(|t| t.id.to_string());
            if let Some(md) = self.state.active_markdown_mut() {
                let (handled, changed) = apply_editor_key(&mut md.editor, event);
                if handled {
                    if changed {
                        md.refresh_after_edit(dark);
                        if let (Some(dir), Some(key)) = (&rec_dir, &active_key) {
                            let _ = save_recovery_snapshot(dir, key, md.editor.text());
                        }
                    }
                    cx.notify();
                }
            }
            return;
        }

        if let Some(active_id) = self.state.active_tab().map(|t| t.id)
            && matches!(
                self.state.contents.get(&active_id),
                Some(TabContent::PasswordRequired { .. })
            )
        {
            match key {
                "enter" => {
                    let submitted =
                        if let Some(TabContent::PasswordRequired { path, buffer, .. }) =
                            self.state.contents.get_mut(&active_id)
                        {
                            let pw = std::mem::take(buffer);
                            Some((path.clone(), pw))
                        } else {
                            None
                        };
                    if let Some((path, pw)) = submitted {
                        self.schedule_pdf_load(active_id, path, Some(pw), cx);
                        cx.notify();
                    }
                }
                "backspace" => {
                    if let Some(TabContent::PasswordRequired { buffer, .. }) =
                        self.state.contents.get_mut(&active_id)
                    {
                        buffer.pop();
                        cx.notify();
                    }
                }
                "space" if !mods.control && !mods.alt && !mods.platform => {
                    if let Some(TabContent::PasswordRequired { buffer, .. }) =
                        self.state.contents.get_mut(&active_id)
                    {
                        buffer.push(' ');
                        cx.notify();
                    }
                }
                other if !mods.control && !mods.alt && !mods.platform && other.len() == 1 => {
                    if let Some(TabContent::PasswordRequired { buffer, .. }) =
                        self.state.contents.get_mut(&active_id)
                    {
                        buffer.push_str(other);
                        cx.notify();
                    }
                }
                _ => {}
            }
            return;
        }

        if self.state.search_open {
            match key {
                "escape" => {
                    self.state.search_open = false;
                    if let Some(md) = self.state.active_markdown_mut() {
                        md.update_search(String::new());
                    } else if let Some(pdf) = self.state.active_pdf_mut() {
                        pdf.update_search(String::new());
                    } else if let Some(txt) = self.state.active_text_mut() {
                        txt.update_search(String::new());
                    } else if let Some(sp) = self.state.active_spreadsheet_mut() {
                        sp.update_search(String::new());
                    } else if let Some(off) = self.state.active_office_mut() {
                        off.update_search(String::new());
                    } else if let Some(book) = self.state.active_ebook_mut() {
                        book.run_search("");
                    }
                    cx.notify();
                }
                "backspace" => {
                    if let Some(md) = self.state.active_markdown_mut() {
                        let mut q = md.search_query.clone();
                        q.pop();
                        md.update_search(q);
                    } else if let Some(pdf) = self.state.active_pdf_mut() {
                        let mut q = pdf.search_query.clone();
                        q.pop();
                        pdf.update_search(q);
                    } else if let Some(txt) = self.state.active_text_mut() {
                        let mut q = txt.search_query.clone();
                        q.pop();
                        txt.update_search(q);
                    } else if let Some(sp) = self.state.active_spreadsheet_mut() {
                        let mut q = sp.search_query.clone();
                        q.pop();
                        sp.update_search(q);
                    } else if let Some(off) = self.state.active_office_mut() {
                        let mut q = off.search_query.clone();
                        q.pop();
                        off.update_search(q);
                    } else if let Some(book) = self.state.active_ebook_mut() {
                        let mut q = book.search_query.clone();
                        q.pop();
                        book.run_search(&q);
                    }
                    cx.notify();
                }
                "enter" => {
                    if let Some(tab_id) = self.state.active_tab().map(|t| t.id)
                        && let Some(pdf) = self.state.active_pdf_mut()
                        && !pdf.search_hits.is_empty()
                    {
                        pdf.active_hit = (pdf.active_hit + 1) % pdf.search_hits.len();
                        let pg = pdf.search_hits[pdf.active_hit].page_index;
                        pdf.go_to_page(pg, true);
                        schedule_pdf_prefetches(self, tab_id, cx);
                    } else if let Some(md) = self.state.active_markdown_mut()
                        && !md.search_matches.is_empty()
                    {
                        md.active_match = (md.active_match + 1) % md.search_matches.len();
                        let line = md.search_matches[md.active_match].page_index.unwrap_or(0) + 1;
                        md.jump_to_source_line(line);
                    } else if let Some(txt) = self.state.active_text_mut()
                        && !txt.search_hits.is_empty()
                    {
                        txt.next_hit();
                    } else if let Some(sp) = self.state.active_spreadsheet_mut()
                        && !sp.search_hits.is_empty()
                    {
                        sp.next_hit();
                    } else if let Some(off) = self.state.active_office_mut()
                        && !off.search_hits.is_empty()
                    {
                        off.next_hit();
                    } else if let Some(book) = self.state.active_ebook_mut()
                        && !book.search_hits.is_empty()
                    {
                        book.step_search(true);
                    }
                    cx.notify();
                }
                "space" if !mods.control && !mods.alt && !mods.platform => {
                    if let Some(md) = self.state.active_markdown_mut() {
                        let mut q = md.search_query.clone();
                        q.push(' ');
                        md.update_search(q);
                    } else if let Some(pdf) = self.state.active_pdf_mut() {
                        let mut q = pdf.search_query.clone();
                        q.push(' ');
                        pdf.update_search(q);
                    } else if let Some(txt) = self.state.active_text_mut() {
                        let mut q = txt.search_query.clone();
                        q.push(' ');
                        txt.update_search(q);
                    } else if let Some(sp) = self.state.active_spreadsheet_mut() {
                        let mut q = sp.search_query.clone();
                        q.push(' ');
                        sp.update_search(q);
                    } else if let Some(off) = self.state.active_office_mut() {
                        let mut q = off.search_query.clone();
                        q.push(' ');
                        off.update_search(q);
                    } else if let Some(book) = self.state.active_ebook_mut() {
                        let mut q = book.search_query.clone();
                        q.push(' ');
                        book.run_search(&q);
                    }
                    cx.notify();
                }
                other if !mods.control && !mods.alt && !mods.platform => {
                    let ch = event.keystroke.key_char.as_deref().or(if other.len() == 1 {
                        Some(other)
                    } else {
                        None
                    });
                    if let Some(s) = ch
                        && !s.is_empty()
                        && s.chars().all(|c| !c.is_control())
                    {
                        if let Some(md) = self.state.active_markdown_mut() {
                            let mut q = md.search_query.clone();
                            q.push_str(s);
                            md.update_search(q);
                        } else if let Some(tab_id) = self.state.active_tab().map(|t| t.id)
                            && let Some(pdf) = self.state.active_pdf_mut()
                        {
                            let mut q = pdf.search_query.clone();
                            q.push_str(s);
                            pdf.update_search(q);
                            schedule_pdf_prefetches(self, tab_id, cx);
                        } else if let Some(txt) = self.state.active_text_mut() {
                            let mut q = txt.search_query.clone();
                            q.push_str(s);
                            txt.update_search(q);
                        } else if let Some(sp) = self.state.active_spreadsheet_mut() {
                            let mut q = sp.search_query.clone();
                            q.push_str(s);
                            sp.update_search(q);
                        } else if let Some(off) = self.state.active_office_mut() {
                            let mut q = off.search_query.clone();
                            q.push_str(s);
                            off.update_search(q);
                        } else if let Some(book) = self.state.active_ebook_mut() {
                            let mut q = book.search_query.clone();
                            q.push_str(s);
                            book.run_search(&q);
                        }
                        cx.notify();
                    }
                }
                _ => {}
            }
            return;
        }

        // Keyboard arrow page navigation for PDFs (when no overlay/search/input is active).
        if !mods.control
            && !mods.alt
            && !mods.platform
            && let Some(tab_id) = self.state.active_tab().map(|t| t.id)
            && self.state.active_pdf().is_some()
        {
            let jumped = match key {
                "left" | "up" | "pageup" => {
                    if let Some(p) = self.state.active_pdf_mut() {
                        p.go_to_page(p.current_page.saturating_sub(1), true);
                    }
                    true
                }
                "right" | "down" | "pagedown" | "space" => {
                    if let Some(p) = self.state.active_pdf_mut() {
                        p.go_to_page(p.current_page + 1, true);
                    }
                    true
                }
                "home" => {
                    if let Some(p) = self.state.active_pdf_mut() {
                        p.go_to_page(0, true);
                    }
                    true
                }
                "end" => {
                    if let Some(p) = self.state.active_pdf_mut() {
                        let last = p.page_count().saturating_sub(1);
                        p.go_to_page(last, true);
                    }
                    true
                }
                _ => false,
            };
            if jumped {
                schedule_pdf_prefetches(self, tab_id, cx);
                cx.notify();
            }
        } else if !mods.control
            && !mods.alt
            && !mods.platform
            && let Some(tab_id) = self.state.active_tab().map(|t| t.id)
            && let Some(comic) = self.state.active_comic_mut()
        {
            let rtl = comic.rtl;
            let jumped = match key {
                "left" => {
                    comic.step_page(if rtl { 1 } else { -1 });
                    true
                }
                "right" => {
                    comic.step_page(if rtl { -1 } else { 1 });
                    true
                }
                "up" | "pageup" => {
                    comic.step_page(-1);
                    true
                }
                "down" | "pagedown" | "space" => {
                    comic.step_page(1);
                    true
                }
                "home" => {
                    comic.go_to_page(0);
                    true
                }
                "end" => {
                    let last = comic.page_count().saturating_sub(1);
                    comic.go_to_page(last);
                    true
                }
                _ => false,
            };
            if jumped {
                schedule_comic_prefetches(self, tab_id, cx);
                cx.notify();
            }
        } else if !mods.control
            && !mods.alt
            && !mods.platform
            && let Some(off) = self.state.active_office_mut()
            && off.is_presentation()
        {
            let jumped = match key {
                "left" | "up" | "pageup" => {
                    off.step_slide(-1);
                    true
                }
                "right" | "down" | "pagedown" | "space" => {
                    off.step_slide(1);
                    true
                }
                "home" => {
                    off.go_to_slide(0);
                    true
                }
                "end" => {
                    let last = off.slide_count().saturating_sub(1);
                    off.go_to_slide(last);
                    true
                }
                _ => false,
            };
            if jumped {
                cx.notify();
            }
        }
    }

    fn render_tab_bar(&self, tokens: ThemeTokens, cx: &mut Context<Self>) -> impl IntoElement {
        let active_idx = self.state.tabs.active_index();
        let has_searchable = self.state.active_markdown().is_some()
            || self.state.active_pdf().is_some()
            || self.state.active_text().is_some()
            || self.state.active_spreadsheet().is_some()
            || self.state.active_office().is_some();

        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .h(px(44.))
            .px_3()
            .gap_3()
            .bg(tokens.surface)
            .border_b_1()
            .border_color(tokens.border_subtle)
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_1()
                    .min_w(px(0.))
                    .gap_1p5()
                    .child(ghost_button(
                        "toggle-sidebar",
                        "◧",
                        tokens,
                        self.state.sidebar_open,
                        cx.listener(|this, _ev, _w, cx| this.toggle_sidebar(cx)),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap_2()
                            .pl_1()
                            .pr_2()
                            .child(omniview_mark(tokens, 18.0))
                            .when(self.state.tabs.tabs().is_empty(), |this| {
                                this.child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_primary)
                                        .child("OmniView"),
                                )
                            }),
                    )
                    .child(icon_button(
                        "tabs-scroll-left",
                        "‹",
                        "Scroll Tabs Left",
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            let cur = f32::from(this.tabs_scroll.offset().x);
                            let next = (cur + 180.0).min(0.0);
                            this.tabs_scroll.set_offset(gpui::point(px(next), px(0.)));
                            cx.notify();
                        }),
                    ))
                    .child(
                        div()
                            .id("tabs-scroll")
                            .flex()
                            .items_center()
                            .flex_1()
                            .min_w(px(0.))
                            .gap_1()
                            .overflow_x_scroll()
                            .track_scroll(&self.tabs_scroll)
                            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _w, cx| {
                                let (dx, dy) = match ev.delta {
                                    ScrollDelta::Lines(pt) => (pt.x * 28.0, pt.y * 28.0),
                                    ScrollDelta::Pixels(pt) => (f32::from(pt.x), f32::from(pt.y)),
                                };
                                let delta = if dx.abs() > 0.1 { dx } else { dy };
                                if delta.abs() > 0.1 {
                                    let cur = f32::from(this.tabs_scroll.offset().x);
                                    let next = (cur + delta).min(0.0);
                                    this.tabs_scroll.set_offset(gpui::point(px(next), px(0.)));
                                    cx.notify();
                                }
                            }))
                            .children(self.state.tabs.tabs().iter().enumerate().map(
                                |(idx, tab)| {
                                    let is_active = active_idx == Some(idx);
                                    let is_dirty = self.state.tab_is_dirty(tab.id);
                                    let drag_title = tab.title.clone();
                                    div()
                                        .id(("tab", idx))
                                        .relative()
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .gap_2()
                                        .h(px(30.))
                                        .max_w(px(230.))
                                        .px_3()
                                        .rounded(px(7.))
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
                                        .on_mouse_down(
                                            MouseButton::Middle,
                                            cx.listener(move |this, _ev, _w, cx| {
                                                cx.stop_propagation();
                                                this.close_tab(idx, cx);
                                            }),
                                        )
                                        .on_drag(
                                            DraggedTab(idx),
                                            move |_dragged, _pos, _window, cx| {
                                                cx.new(|_| DraggedTabPreview {
                                                    title: drag_title.clone(),
                                                    tokens,
                                                })
                                            },
                                        )
                                        .on_drop(cx.listener(
                                            move |this, dragged: &DraggedTab, _w, cx| {
                                                this.move_tab(dragged.0, idx, cx);
                                            },
                                        ))
                                        .when(is_active, |this| {
                                            this.child(
                                                div()
                                                    .absolute()
                                                    .bottom_0()
                                                    .left_3()
                                                    .right_3()
                                                    .h(px(2.))
                                                    .rounded(px(1.))
                                                    .bg(tokens.accent),
                                            )
                                        })
                                        .when(is_dirty, |this| {
                                            this.child(
                                                div()
                                                    .flex_none()
                                                    .size(px(6.))
                                                    .rounded(px(3.))
                                                    .bg(tokens.warning),
                                            )
                                        })
                                        .child(
                                            div()
                                                .min_w(px(0.))
                                                .overflow_hidden()
                                                .text_xs()
                                                .text_color(if is_active {
                                                    tokens.text_primary
                                                } else {
                                                    tokens.text_disabled
                                                })
                                                .font_weight(if is_active {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::NORMAL
                                                })
                                                .truncate()
                                                .child(tab.title.clone()),
                                        )
                                        .child(
                                            div()
                                                .id(("tab-close", idx))
                                                .flex_none()
                                                .px_1()
                                                .rounded(px(4.))
                                                .text_xs()
                                                .text_color(tokens.text_disabled)
                                                .hover(|s| {
                                                    s.bg(tokens.surface_sunken)
                                                        .text_color(tokens.text_primary)
                                                })
                                                .on_click(cx.listener(move |this, _ev, _w, cx| {
                                                    cx.stop_propagation();
                                                    this.close_tab(idx, cx);
                                                }))
                                                .child("×"),
                                        )
                                },
                            )),
                    )
                    .child(icon_button(
                        "tabs-scroll-right",
                        "›",
                        "Scroll Tabs Right",
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            let cur = f32::from(this.tabs_scroll.offset().x);
                            let next = cur - 180.0;
                            this.tabs_scroll.set_offset(gpui::point(px(next), px(0.)));
                            cx.notify();
                        }),
                    ))
                    .child(icon_button(
                        "open-tab-btn",
                        "+",
                        "Open Document (Ctrl+O)",
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| this.prompt_open_file(cx)),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .when(has_searchable, |this| {
                        this.child(icon_button(
                            "header-find",
                            "⌕",
                            "Find in Document (Ctrl+F)",
                            tokens,
                            self.state.search_open,
                            cx.listener(|this, _ev, _w, cx| {
                                this.state.search_open = !this.state.search_open;
                                cx.notify();
                            }),
                        ))
                    })
                    .child(icon_button(
                        "toggle-theme",
                        self.state.theme_mode.badge_label(),
                        "Switch Light / Dark Theme",
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| this.toggle_theme(cx)),
                    ))
                    .child(icon_button(
                        "more-menu-btn",
                        "⋯",
                        "More Actions",
                        tokens,
                        self.state.more_menu_open,
                        cx.listener(|this, _ev, _w, cx| {
                            this.state.info_open = false;
                            this.state.more_menu_open = !this.state.more_menu_open;
                            cx.notify();
                        }),
                    )),
            )
    }

    fn render_context_toolbar(
        &self,
        tokens: ThemeTokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(active) = self.state.active_tab().cloned() else {
            return div().into_any_element();
        };
        if let Some(pdf) = self.state.active_pdf() {
            return self
                .render_pdf_toolbar(active.id, pdf, tokens, cx)
                .into_any_element();
        }
        if let Some(txt) = self.state.active_text() {
            return self
                .render_text_toolbar(&active, txt, tokens, cx)
                .into_any_element();
        }
        if let Some(img) = self.state.active_image() {
            return self
                .render_image_toolbar(&active, img, tokens, cx)
                .into_any_element();
        }
        if let Some(comic) = self.state.active_comic() {
            return self
                .render_comic_toolbar(active.id, &active, comic, tokens, cx)
                .into_any_element();
        }
        if let Some(sp) = self.state.active_spreadsheet() {
            return self
                .render_spreadsheet_toolbar(&active, sp, tokens, cx)
                .into_any_element();
        }
        if let Some(off) = self.state.active_office() {
            return self
                .render_office_toolbar(&active, off, tokens, cx)
                .into_any_element();
        }
        if let Some(book) = self.state.active_ebook() {
            return self
                .render_ebook_toolbar(&active, book, tokens, cx)
                .into_any_element();
        }
        let md_info = self.state.active_markdown().map(|md| {
            (
                md.mode,
                md.reading_width,
                md.zoom_percent,
                md.editing,
                md.editor.is_dirty(),
            )
        });
        let st_info = self.state.active_structured().map(|st| {
            (
                st.mode,
                st.kind.label(),
                st.editor.is_dirty(),
                st.diagnostic.as_ref().map(|d| d.line),
                st.editing,
            )
        });
        let fav_path = active.path.clone();
        let is_fav = self.state.is_favorite(&active.path);

        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .h(px(38.))
            .px_3p5()
            .gap_3()
            .bg(tokens.surface)
            .border_b_1()
            .border_color(tokens.border_subtle)
            // Left: format-specific mode segmented control.
            .child(match (md_info, st_info) {
                (Some((mode, _width, _zoom, _editing, _dirty)), _) => pill_group(tokens)
                    .child(segment_button(
                        "md-mode-rendered",
                        MarkdownViewMode::Rendered.label(),
                        tokens,
                        mode == MarkdownViewMode::Rendered,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(md) = this.state.active_markdown_mut() {
                                md.mode = MarkdownViewMode::Rendered;
                                md.editing = false;
                                cx.notify();
                            }
                        }),
                    ))
                    .child(segment_button(
                        "md-mode-split",
                        MarkdownViewMode::Split.label(),
                        tokens,
                        mode == MarkdownViewMode::Split,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(md) = this.state.active_markdown_mut() {
                                md.mode = MarkdownViewMode::Split;
                                cx.notify();
                            }
                        }),
                    ))
                    .child(segment_button(
                        "md-mode-source",
                        MarkdownViewMode::Source.label(),
                        tokens,
                        mode == MarkdownViewMode::Source,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(md) = this.state.active_markdown_mut() {
                                md.mode = MarkdownViewMode::Source;
                                cx.notify();
                            }
                        }),
                    ))
                    .into_any_element(),
                (None, Some((mode, kind_label, _dirty, err_line, _editing))) => div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        pill_group(tokens)
                            .child(segment_button(
                                "st-mode-tree",
                                StructuredViewMode::Tree.label(),
                                tokens,
                                mode == StructuredViewMode::Tree,
                                cx.listener(|this, _ev, _w, cx| {
                                    if let Some(st) = this.state.active_structured_mut() {
                                        st.mode = StructuredViewMode::Tree;
                                        st.editing = false;
                                        cx.notify();
                                    }
                                }),
                            ))
                            .child(segment_button(
                                "st-mode-split",
                                StructuredViewMode::Split.label(),
                                tokens,
                                mode == StructuredViewMode::Split,
                                cx.listener(|this, _ev, _w, cx| {
                                    if let Some(st) = this.state.active_structured_mut() {
                                        st.mode = StructuredViewMode::Split;
                                        cx.notify();
                                    }
                                }),
                            ))
                            .child(segment_button(
                                "st-mode-source",
                                StructuredViewMode::Source.label(),
                                tokens,
                                mode == StructuredViewMode::Source,
                                cx.listener(|this, _ev, _w, cx| {
                                    if let Some(st) = this.state.active_structured_mut() {
                                        st.mode = StructuredViewMode::Source;
                                        cx.notify();
                                    }
                                }),
                            )),
                    )
                    .child(badge(
                        match err_line {
                            None => format!("{kind_label} · Valid"),
                            Some(line) => format!("{kind_label} · Line {line}"),
                        },
                        if err_line.is_none() {
                            tokens.surface_sunken
                        } else {
                            tokens.danger
                        },
                        if err_line.is_none() {
                            tokens.success
                        } else {
                            tokens.on_accent
                        },
                    ))
                    .into_any_element(),
                (None, None) => div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(badge(
                        active.format_label,
                        tokens.accent_soft,
                        tokens.accent,
                    ))
                    .when(!active.exists, |this| {
                        this.child(badge("Missing", tokens.warning, tokens.on_accent))
                    })
                    .into_any_element(),
            })
            // Center: reading zoom pill for Markdown (clean empty spacer otherwise).
            .child(match md_info {
                Some((_mode, _width, zoom, _editing, _dirty)) => pill_group(tokens)
                    .child(segment_button(
                        "zoom-out",
                        "−",
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(md) = this.state.active_markdown_mut() {
                                md.zoom_out();
                                cx.notify();
                            }
                        }),
                    ))
                    .child(segment_button(
                        "zoom-reset",
                        format!("{zoom}%"),
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(md) = this.state.active_markdown_mut() {
                                md.reset_zoom();
                                cx.notify();
                            }
                        }),
                    ))
                    .child(segment_button(
                        "zoom-in",
                        "+",
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(md) = this.state.active_markdown_mut() {
                                md.zoom_in();
                                cx.notify();
                            }
                        }),
                    ))
                    .into_any_element(),
                None => div().flex_1().into_any_element(),
            })
            // Right: quiet primary reading/editing actions (secondary items live in ⋯ menu).
            .child(match (md_info, st_info) {
                (Some((_mode, width, _zoom, editing, dirty)), _) => div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(ghost_button(
                        "md-width",
                        width.label(),
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(md) = this.state.active_markdown_mut() {
                                md.reading_width = md.reading_width.toggle();
                                cx.notify();
                            }
                        }),
                    ))
                    .child(ghost_button(
                        "toolbar-fav",
                        if is_fav { "★" } else { "☆" },
                        tokens,
                        is_fav,
                        cx.listener(move |this, _ev, _w, cx| {
                            this.toggle_favorite_path(&fav_path, cx);
                        }),
                    ))
                    .child(ghost_button(
                        "md-edit",
                        if editing { "Done Editing" } else { "Edit" },
                        tokens,
                        editing,
                        cx.listener(|this, _ev, window, cx| {
                            this.execute_command(CommandId::ToggleEditMode, window, cx);
                        }),
                    ))
                    .when(dirty, |this| {
                        this.child(compact_primary_button(
                            "md-save",
                            "Save",
                            tokens,
                            cx.listener(|this, _ev, window, cx| {
                                this.execute_command(CommandId::SaveFile, window, cx);
                            }),
                        ))
                    })
                    .into_any_element(),
                (None, Some((_mode, _kind_label, dirty, _err_line, editing))) => div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .when(editing, |this| {
                        this.child(ghost_button(
                            "st-undo",
                            "Undo",
                            tokens,
                            false,
                            cx.listener(|this, _ev, window, cx| {
                                this.execute_command(CommandId::UndoEdit, window, cx);
                            }),
                        ))
                        .child(ghost_button(
                            "st-redo",
                            "Redo",
                            tokens,
                            false,
                            cx.listener(|this, _ev, window, cx| {
                                this.execute_command(CommandId::RedoEdit, window, cx);
                            }),
                        ))
                    })
                    .child(ghost_button(
                        "st-format",
                        "Format",
                        tokens,
                        false,
                        cx.listener(|this, _ev, window, cx| {
                            this.execute_command(CommandId::FormatDocument, window, cx);
                        }),
                    ))
                    .child(ghost_button(
                        "st-edit",
                        if editing { "Done" } else { "Edit" },
                        tokens,
                        editing,
                        cx.listener(|this, _ev, window, cx| {
                            this.execute_command(CommandId::ToggleEditMode, window, cx);
                        }),
                    ))
                    .when(dirty, |this| {
                        this.child(compact_primary_button(
                            "st-save",
                            "Save",
                            tokens,
                            cx.listener(|this, _ev, window, cx| {
                                this.execute_command(CommandId::SaveFile, window, cx);
                            }),
                        ))
                    })
                    .into_any_element(),
                (None, None) => div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(ghost_button(
                        "toolbar-fav",
                        if is_fav { "★" } else { "☆" },
                        tokens,
                        is_fav,
                        cx.listener(move |this, _ev, _w, cx| {
                            this.toggle_favorite_path(&fav_path, cx);
                        }),
                    ))
                    .child(ghost_button(
                        "toolbar-info",
                        "Info",
                        tokens,
                        self.state.info_open,
                        cx.listener(|this, _ev, window, cx| {
                            this.execute_command(CommandId::ToggleDocumentInfo, window, cx);
                        }),
                    ))
                    .into_any_element(),
            })
            .into_any_element()
    }

    fn render_pdf_toolbar(
        &self,
        tab_id: TabId,
        pdf: &LoadedPdf,
        tokens: ThemeTokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cur = pdf.current_page;
        let total = pdf.page_count();
        let label = pdf.page_label(cur);
        let zoom = pdf.zoom_percent;
        let layout = pdf.layout;
        let is_bookmarked = pdf.bookmarks.contains(&cur);

        let use_wc = self
            .state
            .active_office()
            .is_some_and(LoadedOffice::uses_pdf_original_view);

        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .h(px(40.))
            .px_4()
            .gap_3()
            .bg(tokens.surface)
            .border_b_1()
            .border_color(tokens.border_subtle)
            // Left: optional DOCX/ODT view toggle + single unified page navigation pill.
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(use_wc, |this| {
                        this.child(
                            pill_group(tokens)
                                .child(segment_button(
                                    "docx-pdf-mode-original",
                                    OfficeViewMode::Original.label(),
                                    tokens,
                                    true,
                                    cx.listener(|_this, _ev, _w, _cx| {}),
                                ))
                                .child(segment_button(
                                    "docx-pdf-mode-simple",
                                    OfficeViewMode::Simple.label(),
                                    tokens,
                                    false,
                                    cx.listener(|this, _ev, _w, cx| {
                                        if let Some(o) = this.state.active_office_mut() {
                                            o.view_mode = OfficeViewMode::Simple;
                                            cx.notify();
                                        }
                                    }),
                                )),
                        )
                    })
                    .child(
                        pill_group(tokens)
                            .child(segment_icon_button(
                                "pdf-prev",
                                "◀",
                                "Previous Page",
                                tokens,
                                false,
                                cx.listener(move |this, _ev, _w, cx| {
                                    if let Some(p) = this.state.active_pdf_mut() {
                                        p.go_to_page(p.current_page.saturating_sub(1), true);
                                    }
                                    schedule_pdf_prefetches(this, tab_id, cx);
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .flex_none()
                                    .px_2p5()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(tokens.text_primary)
                                    .child(format!("{label} / {total}")),
                            )
                            .child(segment_icon_button(
                                "pdf-next",
                                "▶",
                                "Next Page",
                                tokens,
                                false,
                                cx.listener(move |this, _ev, _w, cx| {
                                    if let Some(p) = this.state.active_pdf_mut() {
                                        p.go_to_page(p.current_page + 1, true);
                                    }
                                    schedule_pdf_prefetches(this, tab_id, cx);
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            // Center: zoom pill + Fit Width (Fit Page lives in ⋯).
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        pill_group(tokens)
                            .child(segment_icon_button(
                                "pdf-zoom-out",
                                "−",
                                "Zoom Out (Ctrl+-)",
                                tokens,
                                false,
                                cx.listener(move |this, _ev, _w, cx| {
                                    if let Some(p) = this.state.active_pdf_mut() {
                                        p.zoom_out();
                                    }
                                    schedule_pdf_prefetches(this, tab_id, cx);
                                    cx.notify();
                                }),
                            ))
                            .child(segment_icon_button(
                                "pdf-zoom-reset",
                                format!("{zoom}%"),
                                "Reset Zoom (Ctrl+0)",
                                tokens,
                                false,
                                cx.listener(move |this, _ev, _w, cx| {
                                    if let Some(p) = this.state.active_pdf_mut() {
                                        p.reset_zoom();
                                    }
                                    schedule_pdf_prefetches(this, tab_id, cx);
                                    cx.notify();
                                }),
                            ))
                            .child(segment_icon_button(
                                "pdf-zoom-in",
                                "+",
                                "Zoom In (Ctrl+=)",
                                tokens,
                                false,
                                cx.listener(move |this, _ev, _w, cx| {
                                    if let Some(p) = this.state.active_pdf_mut() {
                                        p.zoom_in();
                                    }
                                    schedule_pdf_prefetches(this, tab_id, cx);
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        pill_group(tokens)
                            .child(segment_icon_button(
                                "pdf-fit-w",
                                "Fit W",
                                "Fit Page Width",
                                tokens,
                                false,
                                cx.listener(move |this, _ev, window, cx| {
                                    let avail = f32::from(window.viewport_size().width)
                                        - if this.state.sidebar_open {
                                            this.state.sidebar_width
                                        } else {
                                            0.0
                                        };
                                    if let Some(p) = this.state.active_pdf_mut() {
                                        p.fit_width(avail);
                                        p.scroll_to_page(p.current_page);
                                    }
                                    schedule_pdf_prefetches(this, tab_id, cx);
                                    cx.notify();
                                }),
                            ))
                            .child(segment_icon_button(
                                "pdf-fit-p",
                                "Fit P",
                                "Fit Whole Page",
                                tokens,
                                false,
                                cx.listener(move |this, _ev, window, cx| {
                                    let avail_w = f32::from(window.viewport_size().width)
                                        - if this.state.sidebar_open {
                                            this.state.sidebar_width
                                        } else {
                                            0.0
                                        };
                                    let avail_h = f32::from(window.viewport_size().height) - 108.0;
                                    if let Some(p) = this.state.active_pdf_mut() {
                                        p.fit_page(avail_w, avail_h);
                                        p.scroll_to_page(p.current_page);
                                    }
                                    schedule_pdf_prefetches(this, tab_id, cx);
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            // Right: compact layout pill + rotate icons + bookmark star.
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        pill_group(tokens)
                            .child(segment_icon_button(
                                "pdf-layout-cont",
                                "Scroll",
                                "Continuous Scrolling",
                                tokens,
                                layout == PdfLayoutMode::Continuous,
                                cx.listener(move |this, _ev, _w, cx| {
                                    if let Some(p) = this.state.active_pdf_mut() {
                                        p.layout = PdfLayoutMode::Continuous;
                                        p.scroll_to_page(p.current_page);
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(segment_icon_button(
                                "pdf-layout-single",
                                "Page",
                                "Single Page View",
                                tokens,
                                layout == PdfLayoutMode::Single,
                                cx.listener(move |this, _ev, _w, cx| {
                                    if let Some(p) = this.state.active_pdf_mut() {
                                        p.layout = PdfLayoutMode::Single;
                                        p.scroll_to_page(p.current_page);
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(segment_icon_button(
                                "pdf-layout-facing",
                                "Spread",
                                "Two-Page Spread",
                                tokens,
                                matches!(layout, PdfLayoutMode::Facing | PdfLayoutMode::Book),
                                cx.listener(move |this, _ev, _w, cx| {
                                    if let Some(p) = this.state.active_pdf_mut() {
                                        p.layout = PdfLayoutMode::Facing;
                                        p.scroll_to_page(p.current_page);
                                    }
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(icon_button(
                        "pdf-rot-ccw",
                        "↺",
                        "Rotate Left (90°)",
                        tokens,
                        false,
                        cx.listener(move |this, _ev, _w, cx| {
                            if let Some(p) = this.state.active_pdf_mut() {
                                p.rotate_ccw();
                            }
                            schedule_pdf_prefetches(this, tab_id, cx);
                            cx.notify();
                        }),
                    ))
                    .child(icon_button(
                        "pdf-rot-cw",
                        "↻",
                        "Rotate Right (90°)",
                        tokens,
                        false,
                        cx.listener(move |this, _ev, _w, cx| {
                            if let Some(p) = this.state.active_pdf_mut() {
                                p.rotate_cw();
                            }
                            schedule_pdf_prefetches(this, tab_id, cx);
                            cx.notify();
                        }),
                    ))
                    .child(icon_button(
                        "pdf-annotate-toggle",
                        "✎",
                        "Annotate & Select Tools",
                        tokens,
                        pdf.annotate_bar_open,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(p) = this.state.active_pdf_mut() {
                                p.annotate_bar_open = !p.annotate_bar_open;
                            }
                            cx.notify();
                        }),
                    ))
                    .child(icon_button(
                        "pdf-bookmark-btn",
                        if is_bookmarked { "★" } else { "☆" },
                        if is_bookmarked {
                            "Remove Page Bookmark"
                        } else {
                            "Bookmark Current Page"
                        },
                        tokens,
                        is_bookmarked,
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
                    )),
            )
    }

    fn commit_pdf_note_editor(&mut self, tab_id: TabId, cx: &mut Context<Self>) {
        let Some(pdf) = self.state.active_pdf_mut() else {
            return;
        };
        let Some(ed) = pdf.note_editor.take() else {
            return;
        };
        let text = ed.text.trim().to_owned();
        if ed.annot_index.is_none() && text.is_empty() {
            self.state.status_notice = Some("Annotation cancelled (empty text)".to_owned());
            cx.notify();
            return;
        }
        let is_freetext = ed.kind == omniview_format_pdf::PdfAnnotationKind::FreeText;
        if is_freetext {
            pdf.default_text_size_pt = ed.font_size_pt.clamp(8.0, 48.0);
        }
        pdf.push_undo_snapshot();
        let res = match ed.annot_index {
            Some(idx) => pdf.session.update_annotation_with_style(
                ed.page_index,
                idx,
                Some(text),
                Some(ed.color_rgba),
                if is_freetext {
                    Some(ed.font_size_pt)
                } else {
                    None
                },
            ),
            None => pdf.session.add_annotation_with_style(
                ed.page_index,
                ed.kind,
                vec![ed.rect_pt],
                text,
                ed.color_rgba,
                if is_freetext {
                    Some(ed.font_size_pt)
                } else {
                    None
                },
            ),
        };
        match res {
            Ok(updated) => {
                pdf.annotations = updated;
                pdf.record_mutation_done();
                pdf.invalidate_page_images(ed.page_index);
                self.state.status_notice = Some(if ed.annot_index.is_some() {
                    format!("Updated {} (unsaved)", ed.kind.label())
                } else {
                    format!(
                        "Added {} on page {} (unsaved)",
                        ed.kind.label(),
                        ed.page_index + 1
                    )
                });
            }
            Err(err) => {
                pdf.undo_stack.pop();
                self.state.status_notice = Some(err.to_string());
            }
        }
        schedule_pdf_prefetches(self, tab_id, cx);
        cx.notify();
    }

    fn discard_pdf_changes(&mut self, tab_id: TabId, cx: &mut Context<Self>) {
        let Some(baseline) = self.state.active_pdf().map(|p| p.baseline_path.clone()) else {
            return;
        };
        match PdfSession::open_path(
            baseline,
            None,
            omniview_document_security::SecurityLimits::default(),
        ) {
            Ok(fresh) => {
                if let Some(pdf) = self.state.active_pdf_mut() {
                    pdf.restore_from_session(Arc::new(fresh));
                }
                self.state.status_notice =
                    Some("Discarded unsaved annotations (restored baseline)".to_owned());
                schedule_pdf_prefetches(self, tab_id, cx);
            }
            Err(err) => {
                self.state.status_notice = Some(format!("Discard failed: {err}"));
            }
        }
        cx.notify();
    }

    fn render_pdf_annotate_bar(
        &self,
        pdf: &LoadedPdf,
        tokens: ThemeTokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sel_mode = pdf.selection_mode;
        let active_tool = pdf.annot_tool;
        let dirty = pdf.dirty;
        let ac = pdf.active_color;
        let swatch_rgb = ((ac[0] as u32) << 16) | ((ac[1] as u32) << 8) | (ac[2] as u32);
        let markup_tools = [
            PdfAnnotationTool::Highlight,
            PdfAnnotationTool::Underline,
            PdfAnnotationTool::Strikeout,
            PdfAnnotationTool::Squiggly,
        ];
        let insert_tools = [
            PdfAnnotationTool::AddText,
            PdfAnnotationTool::StickyNote,
            PdfAnnotationTool::Draw,
            PdfAnnotationTool::Rect,
        ];

        let divider = |tokens: ThemeTokens| {
            div()
                .flex_none()
                .w(px(1.))
                .h(px(18.))
                .bg(tokens.border_subtle)
        };

        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .h(px(40.))
            .px_4()
            .gap_3()
            .bg(tokens.paper)
            .border_b_1()
            .border_color(tokens.border_subtle)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    // 1. Independent Selection Mode: [ Text | Area ]
                    .child(
                        pill_group(tokens)
                            .child(segment_icon_button(
                                "pdf-sel-text",
                                "Text",
                                "Text Selection — drag across glyphs, double/triple click (applies to all markup tools)",
                                tokens,
                                sel_mode == SelectionMode::Text,
                                cx.listener(|this, _ev, _w, cx| {
                                    if let Some(p) = this.state.active_pdf_mut() {
                                        p.set_selection_mode(SelectionMode::Text);
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(segment_icon_button(
                                "pdf-sel-area",
                                "Area",
                                "Area Selection — drag rectangle to target selectable text inside region",
                                tokens,
                                sel_mode == SelectionMode::Area,
                                cx.listener(|this, _ev, _w, cx| {
                                    if let Some(p) = this.state.active_pdf_mut() {
                                        p.set_selection_mode(SelectionMode::Area);
                                    }
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(divider(tokens))
                    // 2. Markup Tools: [ Highlight | Underline | Strike | Squiggly ]
                    .child(pill_group(tokens).children(markup_tools.into_iter().map(|t| {
                        segment_icon_button(
                            ("pdf-markup", t as usize),
                            t.label(),
                            t.tooltip(),
                            tokens,
                            active_tool == t,
                            cx.listener(move |this, _ev, _w, cx| {
                                if let Some(p) = this.state.active_pdf_mut() {
                                    p.set_annot_tool(t);
                                }
                                cx.notify();
                            }),
                        )
                    })))
                    .child(divider(tokens))
                    // 3. Separate Insert Tools: [ Add Text | Note ]
                    .child(pill_group(tokens).children(insert_tools.into_iter().map(|t| {
                        segment_icon_button(
                            ("pdf-insert", t as usize),
                            t.label(),
                            t.tooltip(),
                            tokens,
                            active_tool == t,
                            cx.listener(move |this, _ev, _w, cx| {
                                if let Some(p) = this.state.active_pdf_mut() {
                                    p.set_annot_tool(t);
                                }
                                cx.notify();
                            }),
                        )
                    })))
                    .child(divider(tokens))
                    // 4. Annotation Colour Selector
                    .child(
                        div()
                            .id("pdf-color-btn")
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap_1p5()
                            .h(px(26.))
                            .px_2()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(if pdf.color_picker_open {
                                tokens.accent
                            } else {
                                tokens.border_subtle
                            })
                            .bg(tokens.surface_sunken)
                            .cursor_pointer()
                            .hover(|s| s.bg(tokens.surface_raised))
                            .tooltip(move |_w, cx| {
                                crate::ui::text_tooltip("Annotation colour", tokens, cx)
                            })
                            .on_click(cx.listener(|this, _ev, _w, cx| {
                                if let Some(p) = this.state.active_pdf_mut() {
                                    p.color_picker_open = !p.color_picker_open;
                                }
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .size(px(12.))
                                    .rounded(px(6.))
                                    .bg(gpui::rgb(swatch_rgb))
                                    .border_1()
                                    .border_color(tokens.border_subtle),
                            )
                            .child(div().text_xs().text_color(tokens.text_secondary).child("▾")),
                    ),
            )
            // 5. Undo / Redo + Conditional Document Changes: [ ↩ ↪ | Discard | Save As… ]
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        pill_group(tokens)
                            .child(
                                div()
                                    .opacity(if pdf.can_undo() { 1.0 } else { 0.4 })
                                    .child(segment_icon_button(
                                        "pdf-annot-undo",
                                        "↩",
                                        "Undo Annotation (Ctrl+Z)",
                                        tokens,
                                        false,
                                        cx.listener(|this, _ev, window, cx| {
                                            if this
                                                .state
                                                .active_pdf()
                                                .is_some_and(LoadedPdf::can_undo)
                                            {
                                                this.execute_command(
                                                    CommandId::UndoEdit,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }),
                                    )),
                            )
                            .child(
                                div()
                                    .opacity(if pdf.can_redo() { 1.0 } else { 0.4 })
                                    .child(segment_icon_button(
                                        "pdf-annot-redo",
                                        "↪",
                                        "Redo Annotation (Ctrl+Shift+Z)",
                                        tokens,
                                        false,
                                        cx.listener(|this, _ev, window, cx| {
                                            if this
                                                .state
                                                .active_pdf()
                                                .is_some_and(LoadedPdf::can_redo)
                                            {
                                                this.execute_command(
                                                    CommandId::RedoEdit,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }),
                                    )),
                            ),
                    )
                    .when(dirty, |this| {
                        this.child(divider(tokens))
                            .child(ghost_button(
                                "pdf-discard",
                                "Discard",
                                tokens,
                                false,
                                cx.listener(|this, _ev, _w, cx| {
                                    if let Some(p) = this.state.active_pdf_mut() {
                                        p.discard_confirm_open = true;
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(compact_primary_button(
                                "pdf-save-as",
                                "Save As…",
                                tokens,
                                cx.listener(|this, _ev, window, cx| {
                                    this.execute_command(CommandId::SaveAs, window, cx);
                                }),
                            ))
                    }),
            )
    }

    fn render_pdf_color_popover(
        &self,
        active_color: [u8; 4],
        tokens: ThemeTokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let popover_left = if self.state.sidebar_open {
            (self.state.sidebar_width + 440.0).min(880.0)
        } else {
            440.0
        };
        div()
            .id("pdf-color-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_click(cx.listener(|this, _ev, _w, cx| {
                if let Some(p) = this.state.active_pdf_mut() {
                    p.color_picker_open = false;
                }
                cx.notify();
            }))
            .child(
                div()
                    .id("pdf-color-popover")
                    .absolute()
                    .top(px(124.))
                    .left(px(popover_left))
                    .p_2p5()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .rounded(px(9.))
                    .bg(tokens.paper)
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .on_click(|_ev, _w, cx| cx.stop_propagation())
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tokens.text_secondary)
                            .child("Annotation Colour"),
                    )
                    .child(div().flex().items_center().gap_2().children(
                        ANNOTATION_COLOR_PRESETS.iter().enumerate().map(
                            |(idx, (name, rgba_val))| {
                                let val = *rgba_val;
                                let rgb_u32 = ((val[0] as u32) << 16)
                                    | ((val[1] as u32) << 8)
                                    | (val[2] as u32);
                                let selected = val[..3] == active_color[..3];
                                div()
                                    .id(("pdf-swatch", idx))
                                    .size(px(22.))
                                    .rounded(px(11.))
                                    .bg(gpui::rgb(rgb_u32))
                                    .border_color(if selected {
                                        tokens.text_primary
                                    } else {
                                        tokens.border_subtle
                                    })
                                    .when(selected, |this| this.border_2())
                                    .when(!selected, |this| this.border_1())
                                    .cursor_pointer()
                                    .tooltip(move |_w, cx| {
                                        crate::ui::text_tooltip(*name, tokens, cx)
                                    })
                                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                                        if let Some(p) = this.state.active_pdf_mut() {
                                            p.active_color = val;
                                            p.color_picker_open = false;
                                        }
                                        cx.notify();
                                    }))
                            },
                        ),
                    )),
            )
    }

    fn render_pdf_note_modal(
        &self,
        tab_id: TabId,
        ed: &crate::views::pdf::NoteEditorState,
        tokens: ThemeTokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_edit = ed.annot_index.is_some();
        let is_freetext = ed.kind == omniview_format_pdf::PdfAnnotationKind::FreeText;
        let title = match (is_edit, ed.kind) {
            (false, omniview_format_pdf::PdfAnnotationKind::FreeText) => "Add Text on Page",
            (false, _) => "New Sticky Note",
            (true, omniview_format_pdf::PdfAnnotationKind::FreeText) => "Edit Text on Page",
            (true, omniview_format_pdf::PdfAnnotationKind::TextNote) => "Edit Sticky Note",
            (true, _) => "Edit Annotation",
        };
        let placeholder = if is_freetext {
            "Type text to place on page…"
        } else {
            "Type your sticky note…"
        };
        let text_display = if ed.text.is_empty() {
            placeholder.to_owned()
        } else {
            format!("{}▏", ed.text)
        };
        let text_empty = ed.text.is_empty();
        let active_rgb = ed.color_rgba;
        let font_size_pt = ed.font_size_pt;

        div()
            .id("pdf-note-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(tokens.backdrop)
            .on_click(cx.listener(|this, _ev, _w, cx| {
                if let Some(p) = this.state.active_pdf_mut() {
                    p.note_editor = None;
                }
                cx.notify();
            }))
            .child(
                div()
                    .id("pdf-note-modal")
                    .w(px(420.))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_5()
                    .rounded(px(10.))
                    .bg(tokens.paper)
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .on_click(|_ev, _w, cx| cx.stop_propagation())
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tokens.text_primary)
                            .child(title),
                    )
                    .child(
                        div()
                            .min_h(px(72.))
                            .p_3()
                            .rounded(px(6.))
                            .bg(tokens.surface_sunken)
                            .border_1()
                            .border_color(tokens.accent)
                            .text_xs()
                            .text_color(if text_empty {
                                tokens.text_disabled
                            } else {
                                tokens.text_primary
                            })
                            .child(text_display),
                    )
                    .when(is_freetext, |this| {
                        this.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(tokens.text_secondary)
                                        .child("Font size"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(ghost_button(
                                            "ft-size-dec",
                                            "−",
                                            tokens,
                                            false,
                                            cx.listener(|this, _ev, _w, cx| {
                                                if let Some(p) = this.state.active_pdf_mut()
                                                    && let Some(ref mut ne) = p.note_editor
                                                {
                                                    ne.font_size_pt =
                                                        (ne.font_size_pt - 2.0).max(8.0);
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                        .child(
                                            div()
                                                .w(px(44.))
                                                .text_center()
                                                .text_xs()
                                                .text_color(tokens.text_primary)
                                                .child(format!("{font_size_pt:.0} pt")),
                                        )
                                        .child(ghost_button(
                                            "ft-size-inc",
                                            "+",
                                            tokens,
                                            false,
                                            cx.listener(|this, _ev, _w, cx| {
                                                if let Some(p) = this.state.active_pdf_mut()
                                                    && let Some(ref mut ne) = p.note_editor
                                                {
                                                    ne.font_size_pt =
                                                        (ne.font_size_pt + 2.0).min(48.0);
                                                }
                                                cx.notify();
                                            }),
                                        )),
                                ),
                        )
                    })
                    .child(div().flex().items_center().gap_2().children(
                        ANNOTATION_COLOR_PRESETS.iter().enumerate().map(
                            |(idx, (_name, rgba_val))| {
                                let val = *rgba_val;
                                let rgb_u32 = ((val[0] as u32) << 16)
                                    | ((val[1] as u32) << 8)
                                    | (val[2] as u32);
                                let sel = val[..3] == active_rgb[..3];
                                div()
                                    .id(("note-swatch", idx))
                                    .size(px(20.))
                                    .rounded(px(10.))
                                    .bg(gpui::rgb(rgb_u32))
                                    .border_color(if sel {
                                        tokens.text_primary
                                    } else {
                                        tokens.border_subtle
                                    })
                                    .when(sel, |this| this.border_2())
                                    .when(!sel, |this| this.border_1())
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                                        if let Some(p) = this.state.active_pdf_mut()
                                            && let Some(ref mut ne) = p.note_editor
                                        {
                                            ne.color_rgba = val;
                                        }
                                        cx.notify();
                                    }))
                            },
                        ),
                    ))
                    .child({
                        let del_target = ed.annot_index.map(|idx| (ed.page_index, idx));
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(div().when_some(del_target, |this, (pg, idx)| {
                                this.child(ghost_button(
                                    "note-delete",
                                    "Delete",
                                    tokens,
                                    false,
                                    cx.listener(move |this, _ev, _w, cx| {
                                        if let Some(p) = this.state.active_pdf_mut() {
                                            p.note_editor = None;
                                            p.push_undo_snapshot();
                                            match p.session.delete_annotation(pg, idx) {
                                                Ok(updated) => {
                                                    p.annotations = updated;
                                                    p.record_mutation_done();
                                                    p.invalidate_page_images(pg);
                                                    this.state.status_notice = Some(
                                                        "Deleted annotation (unsaved)".to_owned(),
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
                                    }),
                                ))
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(ghost_button(
                                        "note-cancel",
                                        "Cancel",
                                        tokens,
                                        false,
                                        cx.listener(|this, _ev, _w, cx| {
                                            if let Some(p) = this.state.active_pdf_mut() {
                                                p.note_editor = None;
                                            }
                                            cx.notify();
                                        }),
                                    ))
                                    .child(compact_primary_button(
                                        "note-save",
                                        "Save",
                                        tokens,
                                        cx.listener(move |this, _ev, _w, cx| {
                                            this.commit_pdf_note_editor(tab_id, cx);
                                        }),
                                    )),
                            )
                    }),
            )
    }

    fn persist_active_pdf_position(&self) {
        let Some(tab) = self.state.active_tab() else {
            return;
        };
        if let Some(pdf) = self
            .state
            .contents
            .get(&tab.id)
            .and_then(TabContent::as_pdf)
        {
            let _ = self.state.history.save_reading_position(
                &tab.path,
                omniview_document_session::ReadingPosition {
                    page_index: pdf.current_page,
                    zoom_percent: pdf.zoom_percent,
                    rotation_deg: pdf.rotation_deg,
                    layout_mode: pdf.layout.to_u8(),
                },
            );
        } else if let Some(TabContent::Comic(comic)) = self.state.contents.get(&tab.id) {
            let _ = self.state.history.save_reading_position(
                &tab.path,
                omniview_document_session::ReadingPosition {
                    page_index: comic.current_page,
                    zoom_percent: comic.zoom_percent,
                    rotation_deg: comic.rotation_deg,
                    layout_mode: comic.layout.to_u8(),
                },
            );
        } else if let Some(TabContent::Ebook(book)) = self.state.contents.get(&tab.id) {
            let _ = self.state.history.save_reading_position(
                &tab.path,
                omniview_document_session::ReadingPosition {
                    page_index: book.current_chapter,
                    zoom_percent: book.font_size_px,
                    rotation_deg: 0,
                    layout_mode: book.line_spacing.to_u8(),
                },
            );
        }
    }

    fn persist_all_pdf_positions(&self) {
        for tab in self.state.tabs.tabs() {
            if let Some(pdf) = self
                .state
                .contents
                .get(&tab.id)
                .and_then(TabContent::as_pdf)
            {
                let _ = self.state.history.save_reading_position(
                    &tab.path,
                    omniview_document_session::ReadingPosition {
                        page_index: pdf.current_page,
                        zoom_percent: pdf.zoom_percent,
                        rotation_deg: pdf.rotation_deg,
                        layout_mode: pdf.layout.to_u8(),
                    },
                );
            } else if let Some(TabContent::Comic(comic)) = self.state.contents.get(&tab.id) {
                let _ = self.state.history.save_reading_position(
                    &tab.path,
                    omniview_document_session::ReadingPosition {
                        page_index: comic.current_page,
                        zoom_percent: comic.zoom_percent,
                        rotation_deg: comic.rotation_deg,
                        layout_mode: comic.layout.to_u8(),
                    },
                );
            } else if let Some(TabContent::Ebook(book)) = self.state.contents.get(&tab.id) {
                let _ = self.state.history.save_reading_position(
                    &tab.path,
                    omniview_document_session::ReadingPosition {
                        page_index: book.current_chapter,
                        zoom_percent: book.font_size_px,
                        rotation_deg: 0,
                        layout_mode: book.line_spacing.to_u8(),
                    },
                );
            }
        }
    }

    fn render_organize_pages_modal(
        &self,
        org: &crate::views::pdf::OrganizePagesState,
        tokens: ThemeTokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pages_snapshot = org.pages.clone();
        let total = pages_snapshot.len();
        let range_display = if org.range_input.is_empty() {
            "e.g. 1-3, 5".to_owned()
        } else {
            format!("{}▏", org.range_input)
        };
        let range_empty = org.range_input.is_empty();
        let err_opt = org.error.clone();

        div()
            .id("pdf-org-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(tokens.backdrop)
            .on_click(cx.listener(|this, _ev, _w, cx| {
                if let Some(p) = this.state.active_pdf_mut() {
                    p.organize_pages = None;
                }
                cx.notify();
            }))
            .child(
                div()
                    .id("pdf-org-modal")
                    .w(px(460.))
                    .max_h(px(560.))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_5()
                    .rounded(px(10.))
                    .bg(tokens.paper)
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .on_click(|_ev, _w, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(tokens.text_primary)
                                    .child("Organize Pages"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(tokens.text_disabled)
                                    .child(format!("{total} selected · Original untouched")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .h(px(28.))
                                    .px_2p5()
                                    .flex()
                                    .items_center()
                                    .rounded(px(6.))
                                    .bg(tokens.surface_sunken)
                                    .border_1()
                                    .border_color(tokens.accent)
                                    .text_xs()
                                    .text_color(if range_empty {
                                        tokens.text_disabled
                                    } else {
                                        tokens.text_primary
                                    })
                                    .child(range_display),
                            )
                            .child(ghost_button(
                                "org-apply-range",
                                "Apply Range",
                                tokens,
                                false,
                                cx.listener(|this, _ev, _w, cx| {
                                    if let Some(pdf) = this.state.active_pdf_mut()
                                        && let Some(ref mut org) = pdf.organize_pages
                                    {
                                        let doc_total = pdf.info.page_count;
                                        match omniview_format_pdf::parse_page_spec(
                                            &org.range_input,
                                            doc_total,
                                        ) {
                                            Ok(idxs) => {
                                                org.pages =
                                                    idxs.into_iter().map(|i| (i, 0)).collect();
                                                org.error = None;
                                            }
                                            Err(e) => org.error = Some(e.to_string()),
                                        }
                                    }
                                    cx.notify();
                                }),
                            )),
                    )
                    .when_some(err_opt, |this, err| {
                        this.child(div().text_xs().text_color(tokens.danger).child(err))
                    })
                    .child(
                        div()
                            .id("org-pages-list")
                            .flex_1()
                            .min_h(px(140.))
                            .max_h(px(280.))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(pages_snapshot.into_iter().enumerate().map(
                                |(pos, (src_idx, rot_deg))| {
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded(px(6.))
                                        .bg(tokens.surface_sunken)
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .text_xs()
                                                .text_color(tokens.text_primary)
                                                .child(format!("{}. Page {}", pos + 1, src_idx + 1))
                                                .when(rot_deg != 0, |this| {
                                                    this.child(badge(
                                                        format!("+{rot_deg}°"),
                                                        tokens.accent_soft,
                                                        tokens.accent,
                                                    ))
                                                }),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .child(ghost_button(
                                                    ("org-up", pos),
                                                    "↑",
                                                    tokens,
                                                    false,
                                                    cx.listener(move |this, _ev, _w, cx| {
                                                        if pos > 0
                                                            && let Some(p) =
                                                                this.state.active_pdf_mut()
                                                            && let Some(ref mut o) =
                                                                p.organize_pages
                                                        {
                                                            o.pages.swap(pos, pos - 1);
                                                        }
                                                        cx.notify();
                                                    }),
                                                ))
                                                .child(ghost_button(
                                                    ("org-dn", pos),
                                                    "↓",
                                                    tokens,
                                                    false,
                                                    cx.listener(move |this, _ev, _w, cx| {
                                                        if let Some(p) = this.state.active_pdf_mut()
                                                            && let Some(ref mut o) =
                                                                p.organize_pages
                                                            && pos + 1 < o.pages.len()
                                                        {
                                                            o.pages.swap(pos, pos + 1);
                                                        }
                                                        cx.notify();
                                                    }),
                                                ))
                                                .child(ghost_button(
                                                    ("org-rot", pos),
                                                    "↻",
                                                    tokens,
                                                    false,
                                                    cx.listener(move |this, _ev, _w, cx| {
                                                        if let Some(p) = this.state.active_pdf_mut()
                                                            && let Some(ref mut o) =
                                                                p.organize_pages
                                                            && let Some(entry) =
                                                                o.pages.get_mut(pos)
                                                        {
                                                            entry.1 = (entry.1 + 90) % 360;
                                                        }
                                                        cx.notify();
                                                    }),
                                                ))
                                                .child(ghost_button(
                                                    ("org-rm", pos),
                                                    "×",
                                                    tokens,
                                                    false,
                                                    cx.listener(move |this, _ev, _w, cx| {
                                                        if let Some(p) = this.state.active_pdf_mut()
                                                            && let Some(ref mut o) =
                                                                p.organize_pages
                                                            && pos < o.pages.len()
                                                        {
                                                            o.pages.remove(pos);
                                                        }
                                                        cx.notify();
                                                    }),
                                                )),
                                        )
                                },
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .pt_1()
                            .child(ghost_button(
                                "org-merge",
                                "Merge PDF…",
                                tokens,
                                false,
                                cx.listener(|this, _ev, _w, cx| {
                                    let Some(sess) =
                                        this.state.active_pdf().map(|p| Arc::clone(&p.session))
                                    else {
                                        return;
                                    };
                                    let pick = cx.prompt_for_paths(PathPromptOptions {
                                        files: true,
                                        directories: false,
                                        multiple: true,
                                        prompt: Some("Select PDF(s) to append".into()),
                                    });
                                    let save_dir = this
                                        .state
                                        .active_tab()
                                        .and_then(|t| t.path.parent().map(Path::to_path_buf))
                                        .unwrap_or_else(|| PathBuf::from("."));
                                    let save =
                                        cx.prompt_for_new_path(&save_dir, Some("merged.pdf"));
                                    cx.spawn(async move |this, cx| {
                                        let Ok(Ok(Some(extra_paths))) = pick.await else {
                                            return;
                                        };
                                        let Ok(Ok(Some(dest))) = save.await else {
                                            return;
                                        };
                                        let res = cx
                                            .background_executor()
                                            .spawn(async move {
                                                sess.merge_with_paths(extra_paths, &dest)
                                                    .map(|()| dest)
                                            })
                                            .await;
                                        let _ = this.update(cx, |shell, cx| {
                                            match res {
                                                Ok(dest_path) => {
                                                    if let Some(p) = shell.state.active_pdf_mut() {
                                                        p.organize_pages = None;
                                                    }
                                                    shell.state.status_notice = Some(
                                                        "Merged PDF saved successfully".to_owned(),
                                                    );
                                                    shell.open_paths(&[dest_path], cx);
                                                }
                                                Err(e) => {
                                                    shell.state.status_notice =
                                                        Some(format!("Merge failed: {e}"));
                                                }
                                            }
                                            cx.notify();
                                        });
                                    })
                                    .detach();
                                }),
                            ))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(ghost_button(
                                        "org-cancel",
                                        "Cancel",
                                        tokens,
                                        false,
                                        cx.listener(|this, _ev, _w, cx| {
                                            if let Some(p) = this.state.active_pdf_mut() {
                                                p.organize_pages = None;
                                            }
                                            cx.notify();
                                        }),
                                    ))
                                    .child(compact_primary_button(
                                        "org-export",
                                        "Export PDF…",
                                        tokens,
                                        cx.listener(|this, _ev, _w, cx| {
                                            let Some((sess, pages)) =
                                                this.state.active_pdf().and_then(|p| {
                                                    p.organize_pages.as_ref().map(|o| {
                                                        (Arc::clone(&p.session), o.pages.clone())
                                                    })
                                                })
                                            else {
                                                return;
                                            };
                                            if pages.is_empty() {
                                                if let Some(p) = this.state.active_pdf_mut()
                                                    && let Some(ref mut o) = p.organize_pages
                                                {
                                                    o.error = Some(
                                                        "Select at least one page to export"
                                                            .to_owned(),
                                                    );
                                                }
                                                cx.notify();
                                                return;
                                            }
                                            let save_dir = this
                                                .state
                                                .active_tab()
                                                .and_then(|t| {
                                                    t.path.parent().map(Path::to_path_buf)
                                                })
                                                .unwrap_or_else(|| PathBuf::from("."));
                                            let save = cx.prompt_for_new_path(
                                                &save_dir,
                                                Some("organized.pdf"),
                                            );
                                            cx.spawn(async move |this, cx| {
                                                let Ok(Ok(Some(dest))) = save.await else {
                                                    return;
                                                };
                                                let idxs: Vec<usize> =
                                                    pages.iter().map(|(i, _)| *i).collect();
                                                let rots: Vec<u16> =
                                                    pages.iter().map(|(_, r)| *r).collect();
                                                let res = cx
                                                    .background_executor()
                                                    .spawn(async move {
                                                        sess.export_pages(idxs, rots, &dest)
                                                            .map(|()| dest)
                                                    })
                                                    .await;
                                                let _ = this.update(cx, |shell, cx| {
                                                    match res {
                                                        Ok(dest_path) => {
                                                            if let Some(p) =
                                                                shell.state.active_pdf_mut()
                                                            {
                                                                p.organize_pages = None;
                                                            }
                                                            shell.state.status_notice = Some(
                                                                "Exported PDF saved".to_owned(),
                                                            );
                                                            shell.open_paths(&[dest_path], cx);
                                                        }
                                                        Err(e) => {
                                                            shell.state.status_notice =
                                                                Some(format!("Export failed: {e}"));
                                                        }
                                                    }
                                                    cx.notify();
                                                });
                                            })
                                            .detach();
                                        }),
                                    )),
                            ),
                    ),
            )
    }

    fn render_pdf_discard_modal(
        &self,
        tab_id: TabId,
        tokens: ThemeTokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id("pdf-discard-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(tokens.backdrop)
            .on_click(cx.listener(|this, _ev, _w, cx| {
                if let Some(p) = this.state.active_pdf_mut() {
                    p.discard_confirm_open = false;
                }
                cx.notify();
            }))
            .child(
                div()
                    .id("pdf-discard-modal")
                    .w(px(380.))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_5()
                    .rounded(px(10.))
                    .bg(tokens.paper)
                    .border_1()
                    .border_color(tokens.danger)
                    .on_click(|_ev, _w, cx| cx.stop_propagation())
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tokens.text_primary)
                            .child("Discard Unsaved Annotations?"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(tokens.text_secondary)
                            .child(
                                "All unsaved annotation additions, edits, and deletions will be discarded and the document restored to its last saved state.",
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(ghost_button(
                                "discard-cancel",
                                "Cancel",
                                tokens,
                                false,
                                cx.listener(|this, _ev, _w, cx| {
                                    if let Some(p) = this.state.active_pdf_mut() {
                                        p.discard_confirm_open = false;
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .id("discard-confirm")
                                    .flex()
                                    .items_center()
                                    .h(px(26.))
                                    .px_3()
                                    .rounded(px(6.))
                                    .bg(tokens.danger)
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(tokens.on_accent)
                                    .cursor_pointer()
                                    .hover(|s| s.opacity(0.9))
                                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                                        this.discard_pdf_changes(tab_id, cx);
                                    }))
                                    .child("Discard"),
                            ),
                    ),
            )
    }

    fn render_text_toolbar(
        &self,
        active: &crate::tabs::WorkspaceTab,
        txt: &LoadedText,
        tokens: ThemeTokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let editing = txt.editing;
        let can_edit = txt.can_edit();
        let word_wrap = txt.word_wrap;
        let line_numbers = txt.line_numbers;
        let encoding_label = txt.encoding.label();
        let kind_label = txt.kind.label();
        let dirty = txt.editor.is_dirty();
        let fav_path = active.path.clone();
        let is_fav = self.state.is_favorite(&active.path);

        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .h(px(38.))
            .px_3p5()
            .gap_3()
            .bg(tokens.surface)
            .border_b_1()
            .border_color(tokens.border_subtle)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        pill_group(tokens)
                            .child(segment_button(
                                "txt-mode-read",
                                "Read",
                                tokens,
                                !editing,
                                cx.listener(|this, _ev, _w, cx| {
                                    if let Some(t) = this.state.active_text_mut() {
                                        t.editing = false;
                                        cx.notify();
                                    }
                                }),
                            ))
                            .child(segment_button(
                                "txt-mode-edit",
                                "Edit",
                                tokens,
                                editing,
                                cx.listener(|this, _ev, _w, cx| {
                                    if let Some(t) = this.state.active_text_mut() {
                                        if t.can_edit() {
                                            t.editing = true;
                                        } else {
                                            this.state.status_notice = Some(
                                                "Large truncated file opens read-only".to_owned(),
                                            );
                                        }
                                        cx.notify();
                                    }
                                }),
                            )),
                    )
                    .child(badge(kind_label, tokens.accent_soft, tokens.accent))
                    .when(!can_edit, |this| {
                        this.child(badge(
                            "Read-Only",
                            tokens.surface_sunken,
                            tokens.text_secondary,
                        ))
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(ghost_button(
                        "txt-wrap",
                        "Wrap",
                        tokens,
                        word_wrap,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(t) = this.state.active_text_mut() {
                                t.word_wrap = !t.word_wrap;
                                cx.notify();
                            }
                        }),
                    ))
                    .child(ghost_button(
                        "txt-gutter",
                        "#",
                        tokens,
                        line_numbers,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(t) = this.state.active_text_mut() {
                                t.line_numbers = !t.line_numbers;
                                cx.notify();
                            }
                        }),
                    ))
                    .child(ghost_button(
                        "txt-enc",
                        encoding_label,
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(t) = this.state.active_text_mut() {
                                match t.cycle_encoding() {
                                    Ok(enc) => {
                                        this.state.status_notice =
                                            Some(format!("Decoded as {}", enc.label()));
                                    }
                                    Err(msg) => {
                                        this.state.status_notice = Some(msg.to_owned());
                                    }
                                }
                                cx.notify();
                            }
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .when(editing, |this| {
                        this.child(ghost_button(
                            "txt-undo",
                            "Undo",
                            tokens,
                            false,
                            cx.listener(|this, _ev, window, cx| {
                                this.execute_command(CommandId::UndoEdit, window, cx);
                            }),
                        ))
                        .child(ghost_button(
                            "txt-redo",
                            "Redo",
                            tokens,
                            false,
                            cx.listener(|this, _ev, window, cx| {
                                this.execute_command(CommandId::RedoEdit, window, cx);
                            }),
                        ))
                    })
                    .child(ghost_button(
                        "txt-fav",
                        if is_fav { "★" } else { "☆" },
                        tokens,
                        is_fav,
                        cx.listener(move |this, _ev, _w, cx| {
                            this.toggle_favorite_path(&fav_path, cx);
                        }),
                    ))
                    .when(dirty, |this| {
                        this.child(compact_primary_button(
                            "txt-save",
                            "Save",
                            tokens,
                            cx.listener(|this, _ev, window, cx| {
                                this.execute_command(CommandId::SaveFile, window, cx);
                            }),
                        ))
                    }),
            )
    }

    fn render_image_toolbar(
        &self,
        active: &crate::tabs::WorkspaceTab,
        image: &LoadedImage,
        tokens: ThemeTokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let fit = image.fit_mode;
        let zoom = image.zoom_percent;
        let fav_path = active.path.clone();
        let is_fav = self.state.is_favorite(&active.path);
        let fmt = image.doc.format_label;

        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .h(px(38.))
            .px_3p5()
            .gap_3()
            .bg(tokens.surface)
            .border_b_1()
            .border_color(tokens.border_subtle)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        pill_group(tokens)
                            .child(segment_button(
                                "img-fit",
                                "Fit",
                                tokens,
                                fit,
                                cx.listener(|this, _ev, _w, cx| {
                                    if let Some(i) = this.state.active_image_mut() {
                                        i.fit_window();
                                        cx.notify();
                                    }
                                }),
                            ))
                            .child(segment_button(
                                "img-actual",
                                "1:1",
                                tokens,
                                !fit && zoom == 100,
                                cx.listener(|this, _ev, _w, cx| {
                                    if let Some(i) = this.state.active_image_mut() {
                                        i.actual_size();
                                        cx.notify();
                                    }
                                }),
                            )),
                    )
                    .child(badge(fmt, tokens.accent_soft, tokens.accent)),
            )
            .child(
                pill_group(tokens)
                    .child(segment_button(
                        "img-zoom-out",
                        "−",
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(i) = this.state.active_image_mut() {
                                i.zoom_out();
                                cx.notify();
                            }
                        }),
                    ))
                    .child(segment_button(
                        "img-zoom-val",
                        if fit {
                            "Fit".to_owned()
                        } else {
                            format!("{zoom}%")
                        },
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(i) = this.state.active_image_mut() {
                                i.actual_size();
                                cx.notify();
                            }
                        }),
                    ))
                    .child(segment_button(
                        "img-zoom-in",
                        "+",
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(i) = this.state.active_image_mut() {
                                i.zoom_in();
                                cx.notify();
                            }
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(icon_button(
                        "img-rot-ccw",
                        "↺",
                        "Rotate Left 90°",
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(i) = this.state.active_image_mut() {
                                i.rotate_ccw();
                                cx.notify();
                            }
                        }),
                    ))
                    .child(icon_button(
                        "img-rot-cw",
                        "↻",
                        "Rotate Right 90°",
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(i) = this.state.active_image_mut() {
                                i.rotate_cw();
                                cx.notify();
                            }
                        }),
                    ))
                    .child(ghost_button(
                        "img-fav",
                        if is_fav { "★" } else { "☆" },
                        tokens,
                        is_fav,
                        cx.listener(move |this, _ev, _w, cx| {
                            this.toggle_favorite_path(&fav_path, cx);
                        }),
                    )),
            )
    }

    fn render_comic_toolbar(
        &self,
        tab_id: TabId,
        active: &crate::tabs::WorkspaceTab,
        comic: &LoadedComic,
        tokens: ThemeTokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cur = comic.current_page;
        let total = comic.page_count();
        let layout = comic.layout;
        let rtl = comic.rtl;
        let fit = comic.fit_mode;
        let zoom = comic.zoom_percent;
        let fav_path = active.path.clone();
        let is_fav = self.state.is_favorite(&active.path);

        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .h(px(38.))
            .px_3p5()
            .gap_3()
            .bg(tokens.surface)
            .border_b_1()
            .border_color(tokens.border_subtle)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        pill_group(tokens)
                            .child(segment_button(
                                "comic-prev",
                                "◀",
                                tokens,
                                false,
                                cx.listener(move |this, _ev, _w, cx| {
                                    if let Some(c) = this.state.active_comic_mut() {
                                        c.step_page(-1);
                                    }
                                    schedule_comic_prefetches(this, tab_id, cx);
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .px_2()
                                    .text_xs()
                                    .text_color(tokens.text_primary)
                                    .child(format!("{} / {total}", cur + 1)),
                            )
                            .child(segment_button(
                                "comic-next",
                                "▶",
                                tokens,
                                false,
                                cx.listener(move |this, _ev, _w, cx| {
                                    if let Some(c) = this.state.active_comic_mut() {
                                        c.step_page(1);
                                    }
                                    schedule_comic_prefetches(this, tab_id, cx);
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        pill_group(tokens).children(
                            [
                                ComicLayoutMode::Single,
                                ComicLayoutMode::Continuous,
                                ComicLayoutMode::Spread,
                            ]
                            .into_iter()
                            .map(|m| {
                                segment_button(
                                    ("comic-layout", m as usize),
                                    m.label(),
                                    tokens,
                                    layout == m,
                                    cx.listener(move |this, _ev, _w, cx| {
                                        if let Some(c) = this.state.active_comic_mut() {
                                            c.layout = m;
                                        }
                                        schedule_comic_prefetches(this, tab_id, cx);
                                        cx.notify();
                                    }),
                                )
                            }),
                        ),
                    )
                    .child(ghost_button(
                        "comic-rtl",
                        "RTL",
                        tokens,
                        rtl,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(c) = this.state.active_comic_mut() {
                                c.rtl = !c.rtl;
                                cx.notify();
                            }
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        pill_group(tokens)
                            .child(segment_button(
                                "comic-zoom-out",
                                "−",
                                tokens,
                                false,
                                cx.listener(|this, _ev, _w, cx| {
                                    if let Some(c) = this.state.active_comic_mut() {
                                        c.zoom_out();
                                        cx.notify();
                                    }
                                }),
                            ))
                            .child(segment_button(
                                "comic-zoom-fit",
                                if fit {
                                    "Fit".to_owned()
                                } else {
                                    format!("{zoom}%")
                                },
                                tokens,
                                fit,
                                cx.listener(|this, _ev, _w, cx| {
                                    if let Some(c) = this.state.active_comic_mut() {
                                        c.fit_window();
                                        cx.notify();
                                    }
                                }),
                            ))
                            .child(segment_button(
                                "comic-zoom-in",
                                "+",
                                tokens,
                                false,
                                cx.listener(|this, _ev, _w, cx| {
                                    if let Some(c) = this.state.active_comic_mut() {
                                        c.zoom_in();
                                        cx.notify();
                                    }
                                }),
                            )),
                    )
                    .child(icon_button(
                        "comic-rot-cw",
                        "↻",
                        "Rotate Right 90°",
                        tokens,
                        false,
                        cx.listener(move |this, _ev, _w, cx| {
                            if let Some(c) = this.state.active_comic_mut() {
                                c.rotate_cw();
                            }
                            schedule_comic_prefetches(this, tab_id, cx);
                            cx.notify();
                        }),
                    ))
                    .child(ghost_button(
                        "comic-fav",
                        if is_fav { "★" } else { "☆" },
                        tokens,
                        is_fav,
                        cx.listener(move |this, _ev, _w, cx| {
                            this.toggle_favorite_path(&fav_path, cx);
                        }),
                    )),
            )
    }

    fn prompt_export_csv(&mut self, cx: &mut Context<Self>) {
        let Some(active) = self.state.active_tab() else {
            return;
        };
        let Some(sp) = self.state.active_spreadsheet() else {
            return;
        };
        let Some(sheet) = sp.current_sheet() else {
            return;
        };
        let csv_bytes = sheet.to_csv().into_bytes();
        let dir = active
            .path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let suggested = format!("{}.csv", sheet.name.replace(' ', "_"));
        let receiver = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(dest))) = receiver.await else {
                return;
            };
            let res = save_file_atomic(&dest, &csv_bytes);
            let _ = this.update(cx, |shell, cx| {
                shell.state.status_notice = Some(match res {
                    Ok(()) => "Exported sheet to CSV".to_owned(),
                    Err(e) => e.message().to_owned(),
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn render_spreadsheet_toolbar(
        &self,
        active: &crate::tabs::WorkspaceTab,
        sp: &LoadedSpreadsheet,
        tokens: ThemeTokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let kind_label = sp.kind().label();
        let sheet_count = sp.doc.sheets.len();
        let zoom = sp.zoom_percent;
        let fav_path = active.path.clone();
        let is_fav = self.state.is_favorite(&active.path);

        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .h(px(38.))
            .px_3p5()
            .gap_3()
            .bg(tokens.surface)
            .border_b_1()
            .border_color(tokens.border_subtle)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(badge(kind_label, tokens.accent_soft, tokens.accent))
                    .child(
                        div()
                            .text_xs()
                            .text_color(tokens.text_secondary)
                            .child(format!(
                                "{sheet_count} sheet{} · Read-only",
                                if sheet_count == 1 { "" } else { "s" }
                            )),
                    ),
            )
            .child(
                pill_group(tokens)
                    .child(segment_button(
                        "sp-zoom-out",
                        "−",
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(s) = this.state.active_spreadsheet_mut() {
                                s.zoom_out();
                                cx.notify();
                            }
                        }),
                    ))
                    .child(segment_button(
                        "sp-zoom-reset",
                        format!("{zoom}%"),
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(s) = this.state.active_spreadsheet_mut() {
                                s.reset_zoom();
                                cx.notify();
                            }
                        }),
                    ))
                    .child(segment_button(
                        "sp-zoom-in",
                        "+",
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(s) = this.state.active_spreadsheet_mut() {
                                s.zoom_in();
                                cx.notify();
                            }
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(ghost_button(
                        "sp-export-csv",
                        "Export CSV…",
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            this.prompt_export_csv(cx);
                        }),
                    ))
                    .child(ghost_button(
                        "sp-fav",
                        if is_fav { "★" } else { "☆" },
                        tokens,
                        is_fav,
                        cx.listener(move |this, _ev, _w, cx| {
                            this.toggle_favorite_path(&fav_path, cx);
                        }),
                    )),
            )
    }

    fn render_office_toolbar(
        &self,
        active: &crate::tabs::WorkspaceTab,
        off: &LoadedOffice,
        tokens: ThemeTokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let kind_label = off.kind().label();
        let is_pres = off.is_presentation();
        let cur = off.current_slide;
        let total = off.slide_count();
        let show_notes = off.show_notes;
        let use_wc = off.uses_pdf_original_view();
        let tab_id = active.id;
        let doc_path = active.path.clone();
        let zoom = off.zoom_percent;
        let fav_path = active.path.clone();
        let is_fav = self.state.is_favorite(&active.path);

        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .h(px(38.))
            .px_3p5()
            .gap_3()
            .bg(tokens.surface)
            .border_b_1()
            .border_color(tokens.border_subtle)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(badge(kind_label, tokens.accent_soft, tokens.accent))
                    .when(is_pres, |this| {
                        this.child(
                            pill_group(tokens)
                                .child(segment_button(
                                    "slide-prev",
                                    "◀",
                                    tokens,
                                    false,
                                    cx.listener(|this, _ev, _w, cx| {
                                        if let Some(o) = this.state.active_office_mut() {
                                            o.step_slide(-1);
                                            cx.notify();
                                        }
                                    }),
                                ))
                                .child(
                                    div()
                                        .px_2()
                                        .text_xs()
                                        .text_color(tokens.text_primary)
                                        .child(format!("{} / {total}", cur + 1)),
                                )
                                .child(segment_button(
                                    "slide-next",
                                    "▶",
                                    tokens,
                                    false,
                                    cx.listener(|this, _ev, _w, cx| {
                                        if let Some(o) = this.state.active_office_mut() {
                                            o.step_slide(1);
                                            cx.notify();
                                        }
                                    }),
                                )),
                        )
                    })
                    .when(!is_pres || use_wc, |this| {
                        let mode = off.view_mode;
                        this.child(
                            pill_group(tokens)
                                .child(segment_button(
                                    "off-mode-original",
                                    crate::views::office::OfficeViewMode::Original.label(),
                                    tokens,
                                    mode == crate::views::office::OfficeViewMode::Original,
                                    cx.listener(move |this, _ev, _w, cx| {
                                        let needs_load = if let Some(o) =
                                            this.state.active_office_mut()
                                        {
                                            o.view_mode = OfficeViewMode::Original;
                                            use_wc
                                                && matches!(
                                                    o.docx_pdf,
                                                    DocxPdfState::Idle | DocxPdfState::Failed(_)
                                                )
                                        } else {
                                            false
                                        };
                                        if needs_load {
                                            this.schedule_wordcraft_load(
                                                tab_id,
                                                doc_path.clone(),
                                                cx,
                                            );
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(segment_button(
                                    "off-mode-simple",
                                    crate::views::office::OfficeViewMode::Simple.label(),
                                    tokens,
                                    mode == crate::views::office::OfficeViewMode::Simple,
                                    cx.listener(|this, _ev, _w, cx| {
                                        if let Some(o) = this.state.active_office_mut() {
                                            o.view_mode =
                                                crate::views::office::OfficeViewMode::Simple;
                                            cx.notify();
                                        }
                                    }),
                                )),
                        )
                    }),
            )
            .child(
                pill_group(tokens)
                    .child(segment_button(
                        "off-zoom-out",
                        "−",
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(o) = this.state.active_office_mut() {
                                o.zoom_out();
                                cx.notify();
                            }
                        }),
                    ))
                    .child(segment_button(
                        "off-zoom-reset",
                        format!("{zoom}%"),
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(o) = this.state.active_office_mut() {
                                o.reset_zoom();
                                cx.notify();
                            }
                        }),
                    ))
                    .child(segment_button(
                        "off-zoom-in",
                        "+",
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(o) = this.state.active_office_mut() {
                                o.zoom_in();
                                cx.notify();
                            }
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .when(is_pres, |this| {
                        this.child(ghost_button(
                            "slide-notes-toggle",
                            "Notes",
                            tokens,
                            show_notes,
                            cx.listener(|this, _ev, _w, cx| {
                                if let Some(o) = this.state.active_office_mut() {
                                    o.show_notes = !o.show_notes;
                                    cx.notify();
                                }
                            }),
                        ))
                    })
                    .child(ghost_button(
                        "off-fav",
                        if is_fav { "★" } else { "☆" },
                        tokens,
                        is_fav,
                        cx.listener(move |this, _ev, _w, cx| {
                            this.toggle_favorite_path(&fav_path, cx);
                        }),
                    )),
            )
    }

    fn render_ebook_toolbar(
        &self,
        active: &crate::tabs::WorkspaceTab,
        book: &LoadedEbook,
        tokens: ThemeTokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let kind_label = book.kind().label();
        let ch = book.current_chapter;
        let total = book.chapter_count();
        let font_label = book.font_family.label();
        let font_px = book.font_size_px;
        let spacing_label = book.line_spacing.label();
        let width_label = book.width.label();
        let is_marked = book.bookmarks.contains(&ch);
        let fav_path = active.path.clone();
        let is_fav = self.state.is_favorite(&active.path);

        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .h(px(38.))
            .px_3p5()
            .gap_3()
            .bg(tokens.surface)
            .border_b_1()
            .border_color(tokens.border_subtle)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(badge(kind_label, tokens.accent_soft, tokens.accent))
                    .when(total > 1, |this| {
                        this.child(
                            pill_group(tokens)
                                .child(segment_button(
                                    "book-prev",
                                    "◀",
                                    tokens,
                                    false,
                                    cx.listener(|this, _ev, _w, cx| {
                                        if let Some(b) = this.state.active_ebook_mut() {
                                            b.step_chapter(-1);
                                            cx.notify();
                                        }
                                    }),
                                ))
                                .child(
                                    div()
                                        .px_2()
                                        .text_xs()
                                        .text_color(tokens.text_primary)
                                        .child(format!("{} / {total}", ch + 1)),
                                )
                                .child(segment_button(
                                    "book-next",
                                    "▶",
                                    tokens,
                                    false,
                                    cx.listener(|this, _ev, _w, cx| {
                                        if let Some(b) = this.state.active_ebook_mut() {
                                            b.step_chapter(1);
                                            cx.notify();
                                        }
                                    }),
                                )),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(ghost_button(
                        "book-font-family",
                        font_label,
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(b) = this.state.active_ebook_mut() {
                                b.font_family = b.font_family.toggle();
                                cx.notify();
                            }
                        }),
                    ))
                    .child(
                        pill_group(tokens)
                            .child(segment_button(
                                "book-font-dec",
                                "A−",
                                tokens,
                                false,
                                cx.listener(|this, _ev, _w, cx| {
                                    if let Some(b) = this.state.active_ebook_mut() {
                                        b.zoom_out();
                                        cx.notify();
                                    }
                                }),
                            ))
                            .child(segment_button(
                                "book-font-reset",
                                format!("{font_px}px"),
                                tokens,
                                false,
                                cx.listener(|this, _ev, _w, cx| {
                                    if let Some(b) = this.state.active_ebook_mut() {
                                        b.reset_zoom();
                                        cx.notify();
                                    }
                                }),
                            ))
                            .child(segment_button(
                                "book-font-inc",
                                "A+",
                                tokens,
                                false,
                                cx.listener(|this, _ev, _w, cx| {
                                    if let Some(b) = this.state.active_ebook_mut() {
                                        b.zoom_in();
                                        cx.notify();
                                    }
                                }),
                            )),
                    )
                    .child(ghost_button(
                        "book-spacing",
                        spacing_label,
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(b) = this.state.active_ebook_mut() {
                                b.line_spacing = b.line_spacing.cycle();
                                cx.notify();
                            }
                        }),
                    ))
                    .child(ghost_button(
                        "book-width",
                        width_label,
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            if let Some(b) = this.state.active_ebook_mut() {
                                b.width = b.width.cycle();
                                cx.notify();
                            }
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .when(total > 1, |this| {
                        this.child(ghost_button(
                            "book-mark",
                            if is_marked { "★ Ch" } else { "☆ Ch" },
                            tokens,
                            is_marked,
                            cx.listener(|this, _ev, _w, cx| {
                                if let Some(b) = this.state.active_ebook_mut() {
                                    b.toggle_bookmark();
                                    cx.notify();
                                }
                            }),
                        ))
                    })
                    .child(ghost_button(
                        "book-fav",
                        if is_fav { "★" } else { "☆" },
                        tokens,
                        is_fav,
                        cx.listener(move |this, _ev, _w, cx| {
                            this.toggle_favorite_path(&fav_path, cx);
                        }),
                    )),
            )
    }

    fn render_search_bar(&self, tokens: ThemeTokens, cx: &mut Context<Self>) -> impl IntoElement {
        let (query, match_count, active_match) = self
            .state
            .active_pdf()
            .map(|pdf| {
                (
                    pdf.search_query.clone(),
                    pdf.search_hits.len(),
                    pdf.active_hit,
                )
            })
            .or_else(|| {
                self.state.active_markdown().map(|md| {
                    (
                        md.search_query.clone(),
                        md.search_matches.len(),
                        md.active_match,
                    )
                })
            })
            .or_else(|| {
                self.state.active_text().map(|txt| {
                    (
                        txt.search_query.clone(),
                        txt.search_hits.len(),
                        txt.active_hit,
                    )
                })
            })
            .or_else(|| {
                self.state
                    .active_spreadsheet()
                    .map(|sp| (sp.search_query.clone(), sp.search_hits.len(), sp.active_hit))
            })
            .or_else(|| {
                self.state.active_office().map(|off| {
                    (
                        off.search_query.clone(),
                        off.search_hits.len(),
                        off.active_hit,
                    )
                })
            })
            .or_else(|| {
                self.state.active_ebook().map(|book| {
                    (
                        book.search_query.clone(),
                        book.search_hits.len(),
                        book.active_hit,
                    )
                })
            })
            .unwrap_or_default();

        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .h(px(38.))
            .px_4()
            .gap_3()
            .bg(tokens.paper)
            .border_b_1()
            .border_color(tokens.border_subtle)
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_1()
                    .min_w(px(0.))
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(tokens.text_disabled)
                            .child("Find"),
                    )
                    .child(
                        div()
                            .px_2p5()
                            .py_1()
                            .rounded(px(6.))
                            .bg(tokens.surface_sunken)
                            .border_1()
                            .border_color(tokens.border_subtle)
                            .min_w(px(220.))
                            .text_xs()
                            .text_color(if query.is_empty() {
                                tokens.text_disabled
                            } else {
                                tokens.text_primary
                            })
                            .child(if query.is_empty() {
                                "Type to search document…".to_owned()
                            } else {
                                query.clone()
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .pr_2()
                            .text_xs()
                            .text_color(tokens.text_disabled)
                            .child(if query.is_empty() {
                                String::new()
                            } else if match_count == 0 {
                                "No matches".to_owned()
                            } else {
                                format!("{} / {match_count}", active_match + 1)
                            }),
                    )
                    .when(match_count > 0, |this| {
                        this.child(ghost_button(
                            "search-prev",
                            "↑",
                            tokens,
                            false,
                            cx.listener(|this, _ev, _w, cx| {
                                if let Some(tab_id) = this.state.active_tab().map(|t| t.id)
                                    && let Some(pdf) = this.state.active_pdf_mut()
                                    && !pdf.search_hits.is_empty()
                                {
                                    let len = pdf.search_hits.len();
                                    pdf.active_hit = (pdf.active_hit + len - 1) % len;
                                    let pg = pdf.search_hits[pdf.active_hit].page_index;
                                    pdf.go_to_page(pg, true);
                                    schedule_pdf_prefetches(this, tab_id, cx);
                                    cx.notify();
                                } else if let Some(md) = this.state.active_markdown_mut()
                                    && !md.search_matches.is_empty()
                                {
                                    let len = md.search_matches.len();
                                    md.active_match = (md.active_match + len - 1) % len;
                                    let line =
                                        md.search_matches[md.active_match].page_index.unwrap_or(0)
                                            + 1;
                                    md.jump_to_source_line(line);
                                    cx.notify();
                                } else if let Some(txt) = this.state.active_text_mut()
                                    && !txt.search_hits.is_empty()
                                {
                                    txt.prev_hit();
                                    cx.notify();
                                } else if let Some(sp) = this.state.active_spreadsheet_mut()
                                    && !sp.search_hits.is_empty()
                                {
                                    sp.prev_hit();
                                    cx.notify();
                                } else if let Some(off) = this.state.active_office_mut()
                                    && !off.search_hits.is_empty()
                                {
                                    off.prev_hit();
                                    cx.notify();
                                }
                            }),
                        ))
                        .child(ghost_button(
                            "search-next",
                            "↓",
                            tokens,
                            false,
                            cx.listener(|this, _ev, _w, cx| {
                                if let Some(tab_id) = this.state.active_tab().map(|t| t.id)
                                    && let Some(pdf) = this.state.active_pdf_mut()
                                    && !pdf.search_hits.is_empty()
                                {
                                    pdf.active_hit = (pdf.active_hit + 1) % pdf.search_hits.len();
                                    let pg = pdf.search_hits[pdf.active_hit].page_index;
                                    pdf.go_to_page(pg, true);
                                    schedule_pdf_prefetches(this, tab_id, cx);
                                    cx.notify();
                                } else if let Some(md) = this.state.active_markdown_mut()
                                    && !md.search_matches.is_empty()
                                {
                                    md.active_match =
                                        (md.active_match + 1) % md.search_matches.len();
                                    let line =
                                        md.search_matches[md.active_match].page_index.unwrap_or(0)
                                            + 1;
                                    md.jump_to_source_line(line);
                                    cx.notify();
                                } else if let Some(txt) = this.state.active_text_mut()
                                    && !txt.search_hits.is_empty()
                                {
                                    txt.next_hit();
                                    cx.notify();
                                } else if let Some(sp) = this.state.active_spreadsheet_mut()
                                    && !sp.search_hits.is_empty()
                                {
                                    sp.next_hit();
                                    cx.notify();
                                } else if let Some(off) = this.state.active_office_mut()
                                    && !off.search_hits.is_empty()
                                {
                                    off.next_hit();
                                    cx.notify();
                                }
                            }),
                        ))
                    })
                    .child(ghost_button(
                        "search-close",
                        "×",
                        tokens,
                        false,
                        cx.listener(|this, _ev, _w, cx| {
                            this.state.search_open = false;
                            if let Some(md) = this.state.active_markdown_mut() {
                                md.update_search(String::new());
                            } else if let Some(pdf) = this.state.active_pdf_mut() {
                                pdf.update_search(String::new());
                            } else if let Some(txt) = this.state.active_text_mut() {
                                txt.update_search(String::new());
                            } else if let Some(sp) = this.state.active_spreadsheet_mut() {
                                sp.update_search(String::new());
                            } else if let Some(off) = this.state.active_office_mut() {
                                off.update_search(String::new());
                            }
                            cx.notify();
                        }),
                    )),
            )
    }

    fn render_canvas(&self, tokens: ThemeTokens, cx: &mut Context<Self>) -> gpui::AnyElement {
        if let Some(tab) = self.state.active_tab() {
            match self.state.contents.get(&tab.id) {
                Some(TabContent::Markdown(md)) => {
                    return div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .h_full()
                        .min_h(px(0.))
                        .min_w(px(0.))
                        .overflow_hidden()
                        .when(self.state.search_open, |this| {
                            this.child(self.render_search_bar(tokens, cx))
                        })
                        .child(render_markdown_view(md, tokens, cx))
                        .into_any_element();
                }
                Some(TabContent::Structured(st)) => {
                    return render_structured_view(st, tokens, cx).into_any_element();
                }
                Some(TabContent::Text(txt)) => {
                    return div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .h_full()
                        .min_h(px(0.))
                        .min_w(px(0.))
                        .overflow_hidden()
                        .when(self.state.search_open, |this| {
                            this.child(self.render_search_bar(tokens, cx))
                        })
                        .child(render_text_view(txt, tokens, cx))
                        .into_any_element();
                }
                Some(TabContent::Image(image)) => {
                    return render_image_view(image, tokens, cx).into_any_element();
                }
                Some(TabContent::Comic(comic)) => {
                    return render_comic_view(comic, tokens, cx).into_any_element();
                }
                Some(TabContent::Spreadsheet(sp)) => {
                    return div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .h_full()
                        .min_h(px(0.))
                        .min_w(px(0.))
                        .overflow_hidden()
                        .when(self.state.search_open, |this| {
                            this.child(self.render_search_bar(tokens, cx))
                        })
                        .child(render_spreadsheet_view(sp, tokens, cx))
                        .into_any_element();
                }
                Some(TabContent::Office(off)) => {
                    if off.uses_pdf_original_view() && off.view_mode == OfficeViewMode::Original {
                        let kind_label = off.kind().label();
                        let engine_name = if off.uses_deckcraft() {
                            "DeckCraft"
                        } else {
                            "WordCraft"
                        };
                        match &off.docx_pdf {
                            DocxPdfState::Ready(pdf) => {
                                return div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .h_full()
                                    .min_h(px(0.))
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .when(pdf.annotate_bar_open, |this| {
                                        this.child(self.render_pdf_annotate_bar(pdf, tokens, cx))
                                    })
                                    .when(self.state.search_open, |this| {
                                        this.child(self.render_search_bar(tokens, cx))
                                    })
                                    .child(render_pdf_view(tab.id, pdf, tokens, cx))
                                    .into_any_element();
                            }
                            DocxPdfState::Idle | DocxPdfState::Loading => {
                                return div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .h_full()
                                    .items_center()
                                    .justify_center()
                                    .gap_3()
                                    .bg(tokens.window_background)
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(tokens.text_primary)
                                            .child(format!(
                                                "Rendering {kind_label} with {engine_name}…"
                                            )),
                                    )
                                    .child(ghost_button(
                                        "docx-loading-simple",
                                        "Switch to Simple View",
                                        tokens,
                                        false,
                                        cx.listener(|this, _ev, _w, cx| {
                                            if let Some(o) = this.state.active_office_mut() {
                                                o.view_mode = OfficeViewMode::Simple;
                                                cx.notify();
                                            }
                                        }),
                                    ))
                                    .into_any_element();
                            }
                            DocxPdfState::Failed(err_msg) => {
                                let retry_path = tab.path.clone();
                                let retry_id = tab.id;
                                return div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .h_full()
                                    .items_center()
                                    .justify_center()
                                    .p_6()
                                    .bg(tokens.window_background)
                                    .child(
                                        div()
                                            .max_w(px(520.))
                                            .flex()
                                            .flex_col()
                                            .gap_3()
                                            .p_5()
                                            .rounded(px(10.))
                                            .bg(tokens.surface)
                                            .border_1()
                                            .border_color(tokens.border_subtle)
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(tokens.danger)
                                                    .child(format!(
                                                        "Could not render {kind_label} Original view"
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(tokens.text_secondary)
                                                    .child(err_msg.clone()),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .pt_1()
                                                    .child(primary_button(
                                                        "docx-retry-wc",
                                                        "Retry",
                                                        tokens,
                                                        cx.listener(move |this, _ev, _w, cx| {
                                                            this.schedule_wordcraft_load(
                                                                retry_id,
                                                                retry_path.clone(),
                                                                cx,
                                                            );
                                                            cx.notify();
                                                        }),
                                                    ))
                                                    .child(ghost_button(
                                                        "docx-fallback-simple",
                                                        "Switch to Simple View",
                                                        tokens,
                                                        false,
                                                        cx.listener(|this, _ev, _w, cx| {
                                                            if let Some(o) =
                                                                this.state.active_office_mut()
                                                            {
                                                                o.view_mode =
                                                                    OfficeViewMode::Simple;
                                                                cx.notify();
                                                            }
                                                        }),
                                                    )),
                                            ),
                                    )
                                    .into_any_element();
                            }
                        }
                    }
                    return div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .h_full()
                        .min_h(px(0.))
                        .min_w(px(0.))
                        .overflow_hidden()
                        .when(self.state.search_open, |this| {
                            this.child(self.render_search_bar(tokens, cx))
                        })
                        .child(render_office_view(off, tokens, cx))
                        .into_any_element();
                }
                Some(TabContent::Ebook(book)) => {
                    return div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .h_full()
                        .min_h(px(0.))
                        .min_w(px(0.))
                        .overflow_hidden()
                        .when(self.state.search_open, |this| {
                            this.child(self.render_search_bar(tokens, cx))
                        })
                        .child(render_ebook_view(book, tokens, cx))
                        .into_any_element();
                }
                Some(TabContent::Pdf(pdf)) => {
                    return div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .h_full()
                        .min_h(px(0.))
                        .min_w(px(0.))
                        .overflow_hidden()
                        .when(pdf.annotate_bar_open, |this| {
                            this.child(self.render_pdf_annotate_bar(pdf, tokens, cx))
                        })
                        .when(self.state.search_open, |this| {
                            this.child(self.render_search_bar(tokens, cx))
                        })
                        .child(render_pdf_view(tab.id, pdf, tokens, cx))
                        .into_any_element();
                }
                Some(TabContent::PasswordRequired {
                    path,
                    wrong_attempt,
                    buffer,
                }) => {
                    let tab_id = tab.id;
                    let submit_path = path.clone();
                    let wrong = *wrong_attempt;
                    let masked = "•".repeat(buffer.chars().count());
                    return div()
                        .flex()
                        .flex_1()
                        .h_full()
                        .items_center()
                        .justify_center()
                        .p_8()
                        .bg(tokens.window_background)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .w(px(400.))
                                .gap_3()
                                .p_6()
                                .rounded(px(10.))
                                .bg(tokens.paper)
                                .border_1()
                                .border_color(if wrong {
                                    tokens.danger
                                } else {
                                    tokens.border_subtle
                                })
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_primary)
                                        .child("Password Required"),
                                )
                                .child(div().text_xs().text_color(tokens.text_secondary).child(
                                    format!(
                                        "{} is encrypted. Type the password and press Enter.",
                                        tab.title
                                    ),
                                ))
                                .when(wrong, |this| {
                                    this.child(
                                        div()
                                            .text_xs()
                                            .text_color(tokens.danger)
                                            .child("Incorrect password. Please try again."),
                                    )
                                })
                                .child(
                                    div()
                                        .h(px(34.))
                                        .px_3()
                                        .flex()
                                        .items_center()
                                        .rounded(px(6.))
                                        .bg(tokens.surface_sunken)
                                        .border_1()
                                        .border_color(tokens.accent)
                                        .text_sm()
                                        .text_color(tokens.text_primary)
                                        .child(if masked.is_empty() {
                                            "Type password…".to_owned()
                                        } else {
                                            masked
                                        }),
                                )
                                .child(primary_button(
                                    "pdf-pw-unlock",
                                    "Unlock Document",
                                    tokens,
                                    cx.listener(move |this, _ev, _w, cx| {
                                        let pw = if let Some(TabContent::PasswordRequired {
                                            buffer,
                                            ..
                                        }) = this.state.contents.get_mut(&tab_id)
                                        {
                                            std::mem::take(buffer)
                                        } else {
                                            return;
                                        };
                                        this.schedule_pdf_load(
                                            tab_id,
                                            submit_path.clone(),
                                            Some(pw),
                                            cx,
                                        );
                                        cx.notify();
                                    }),
                                )),
                        )
                        .into_any_element();
                }
                Some(TabContent::Loading) => {
                    return div()
                        .flex()
                        .flex_1()
                        .h_full()
                        .items_center()
                        .justify_center()
                        .bg(tokens.window_background)
                        .child(
                            div()
                                .text_sm()
                                .text_color(tokens.text_secondary)
                                .child(format!("Loading {}...", tab.title)),
                        )
                        .into_any_element();
                }
                Some(TabContent::Failed(msg)) => {
                    let remove_path = tab.path.clone();
                    return div()
                        .flex()
                        .flex_1()
                        .h_full()
                        .items_center()
                        .justify_center()
                        .p_8()
                        .bg(tokens.window_background)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .max_w(px(480.))
                                .gap_3()
                                .p_6()
                                .rounded(px(10.))
                                .bg(tokens.paper)
                                .border_1()
                                .border_color(tokens.danger)
                                .child(badge("Error", tokens.danger, tokens.on_accent))
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(tokens.text_primary)
                                        .child(tab.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(tokens.text_secondary)
                                        .child(msg.clone()),
                                )
                                .child(shell_button(
                                    "remove-failed-btn",
                                    "Remove from recents",
                                    tokens,
                                    false,
                                    cx.listener(move |this, _ev, _w, cx| {
                                        this.state.remove_history_path(&remove_path);
                                        if let Some(id) = this.state.active_tab().map(|t| t.id) {
                                            this.state.cancel_tab_job(id);
                                        }
                                        if this.state.tabs.close_active().is_some() {
                                            this.state.persist_session();
                                        }
                                        cx.notify();
                                    }),
                                )),
                        )
                        .into_any_element();
                }
                Some(TabContent::Unsupported(note)) => {
                    let size_text = tab
                        .byte_len
                        .map(format_bytes)
                        .unwrap_or_else(|| "Unknown size".to_owned());
                    return div()
                        .flex()
                        .flex_1()
                        .h_full()
                        .items_center()
                        .justify_center()
                        .p_8()
                        .bg(tokens.window_background)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .max_w(px(500.))
                                .gap_3()
                                .p_6()
                                .rounded(px(10.))
                                .bg(tokens.paper)
                                .border_1()
                                .border_color(tokens.border_subtle)
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(badge(
                                            tab.format_label,
                                            tokens.accent_soft,
                                            tokens.accent,
                                        ))
                                        .child(
                                            div()
                                                .text_lg()
                                                .text_color(tokens.text_primary)
                                                .child(tab.title.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(tokens.text_secondary)
                                        .child(format!("File size: {size_text}")),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(tokens.text_secondary)
                                        .child(note.clone()),
                                ),
                        )
                        .into_any_element();
                }
                None => {}
            }
        }

        let library_rows: Vec<(PathBuf, String, bool, bool)> = {
            let mut rows = Vec::new();
            for entry in self.state.favorite_entries.iter().take(4) {
                rows.push((
                    entry.path.clone(),
                    entry.display_name.clone(),
                    entry.exists,
                    true,
                ));
            }
            for entry in self.state.recent_entries.iter() {
                if rows.len() >= 8 {
                    break;
                }
                if !rows.iter().any(|(p, _, _, _)| p == &entry.path) {
                    rows.push((
                        entry.path.clone(),
                        entry.display_name.clone(),
                        entry.exists,
                        entry.is_favorite,
                    ));
                }
            }
            rows
        };

        div()
            .id("welcome-scroll")
            .flex_1()
            .size_full()
            .overflow_y_scroll()
            .bg(tokens.window_background)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .px_8()
                    .py_16()
                    .gap_8()
                    .when_some(self.state.error_banner.clone(), |this, err| {
                        this.child(
                            div()
                                .w_full()
                                .max_w(px(560.))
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
                                        cx.listener(|this, _ev, _w, cx| this.prompt_open_file(cx)),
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
                                    .child("Or drop a file anywhere in the window"),
                            ),
                    )
                    .when(!library_rows.is_empty(), |this| {
                        this.child(
                            div()
                                .flex_none()
                                .w_full()
                                .max_w(px(560.))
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
                                        .py_2p5()
                                        .border_b_1()
                                        .border_color(tokens.border_subtle)
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_secondary)
                                        .child("Pinned & Recent"),
                                )
                                .children(library_rows.into_iter().enumerate().map(
                                    |(idx, (path, name, exists, is_fav))| {
                                        let fmt_label = crate::tabs::classify_extension(&path);
                                        div()
                                            .id(("welcome-recent", idx))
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
                                                    .when(is_fav, |this| {
                                                        this.child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(tokens.accent)
                                                                .child("★"),
                                                        )
                                                    })
                                                    .child(
                                                        div()
                                                            .min_w(px(0.))
                                                            .overflow_hidden()
                                                            .text_xs()
                                                            .text_color(if exists {
                                                                tokens.text_primary
                                                            } else {
                                                                tokens.warning
                                                            })
                                                            .child(if exists {
                                                                name
                                                            } else {
                                                                format!("{name} (missing)")
                                                            }),
                                                    ),
                                            )
                                            .child(badge(
                                                fmt_label,
                                                tokens.surface_sunken,
                                                tokens.text_disabled,
                                            ))
                                    },
                                )),
                        )
                    }),
            )
            .into_any_element()
    }

    fn render_palette(&self, tokens: ThemeTokens, cx: &mut Context<Self>) -> impl IntoElement {
        let filtered = self.state.filtered_commands();
        let selected = self.state.palette_selected;
        let query_display = if self.state.palette_query.is_empty() {
            "Type a command...".to_owned()
        } else {
            self.state.palette_query.clone()
        };

        div()
            .id("palette-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .justify_center()
            .pt(px(88.))
            .bg(tokens.backdrop)
            .on_click(cx.listener(|this, _ev, _w, cx| {
                this.state.close_palette();
                cx.notify();
            }))
            .child(
                div()
                    .id("palette-modal")
                    .w(px(480.))
                    .max_h(px(380.))
                    .flex()
                    .flex_col()
                    .rounded(px(10.))
                    .bg(tokens.paper)
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .overflow_hidden()
                    .on_click(|_ev, _w, cx| cx.stop_propagation())
                    .child(
                        div()
                            .px_3()
                            .py_2p5()
                            .border_b_1()
                            .border_color(tokens.border_subtle)
                            .text_sm()
                            .text_color(if self.state.palette_query.is_empty() {
                                tokens.text_disabled
                            } else {
                                tokens.text_primary
                            })
                            .child(query_display),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .p_1p5()
                            .gap_0p5()
                            .when(filtered.is_empty(), |this| {
                                this.child(
                                    div()
                                        .px_3()
                                        .py_2()
                                        .text_xs()
                                        .text_color(tokens.text_disabled)
                                        .child("No matching commands"),
                                )
                            })
                            .children(filtered.into_iter().enumerate().map(|(idx, cmd)| {
                                let cmd_id = cmd.id;
                                let is_sel = idx == selected;
                                div()
                                    .id(("palette-cmd", idx))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded(px(6.))
                                    .bg(if is_sel {
                                        tokens.selection
                                    } else {
                                        tokens.paper
                                    })
                                    .cursor_pointer()
                                    .hover(|s| s.bg(tokens.surface_raised))
                                    .on_click(cx.listener(move |this, _ev, window, cx| {
                                        this.execute_command(cmd_id, window, cx);
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(tokens.text_disabled)
                                                    .child(cmd.category),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(tokens.text_primary)
                                                    .child(cmd.title),
                                            ),
                                    )
                                    .when(!cmd.shortcut.is_empty(), |this| {
                                        this.child(
                                            div()
                                                .text_xs()
                                                .text_color(tokens.text_disabled)
                                                .child(cmd.shortcut),
                                        )
                                    })
                            })),
                    ),
            )
    }

    fn render_more_menu(&self, tokens: ThemeTokens, cx: &mut Context<Self>) -> impl IntoElement {
        let has_tab = self.state.active_tab().is_some();
        let pdf_tab_id = self
            .state
            .active_tab()
            .filter(|_| self.state.active_pdf().is_some())
            .map(|t| t.id);
        let pdf_rtl = self.state.active_pdf().is_some_and(|p| p.rtl);
        let pdf_is_book = self
            .state
            .active_pdf()
            .is_some_and(|p| p.layout == PdfLayoutMode::Book);
        let has_editable =
            self.state.active_markdown().is_some() || self.state.active_structured().is_some();
        let has_structured = self.state.active_structured().is_some();
        let has_multiple_tabs = self.state.tabs.tabs().len() > 1;

        div()
            .id("more-menu-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_click(cx.listener(|this, _ev, _w, cx| {
                this.state.more_menu_open = false;
                cx.notify();
            }))
            .child(
                div()
                    .id("more-menu-popover")
                    .absolute()
                    .top(px(46.))
                    .right(px(12.))
                    .w(px(236.))
                    .p_1p5()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .rounded(px(9.))
                    .bg(tokens.paper)
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .on_click(|_ev, _w, cx| cx.stop_propagation())
                    .child(menu_row(
                        "mm-open",
                        "Open Document…",
                        "Ctrl+O",
                        tokens,
                        cx.listener(|this, _ev, window, cx| {
                            this.state.more_menu_open = false;
                            this.execute_command(CommandId::OpenFile, window, cx);
                        }),
                    ))
                    .when(has_editable, |this| {
                        this.child(menu_row(
                            "mm-save",
                            "Save",
                            "Ctrl+S",
                            tokens,
                            cx.listener(|this, _ev, window, cx| {
                                this.state.more_menu_open = false;
                                this.execute_command(CommandId::SaveFile, window, cx);
                            }),
                        ))
                        .child(menu_row(
                            "mm-save-as",
                            "Save As…",
                            "Ctrl+Shift+S",
                            tokens,
                            cx.listener(|this, _ev, window, cx| {
                                this.state.more_menu_open = false;
                                this.execute_command(CommandId::SaveAs, window, cx);
                            }),
                        ))
                        .child(menu_row(
                            "mm-undo",
                            "Undo",
                            "Ctrl+Z",
                            tokens,
                            cx.listener(|this, _ev, window, cx| {
                                this.state.more_menu_open = false;
                                this.execute_command(CommandId::UndoEdit, window, cx);
                            }),
                        ))
                        .child(menu_row(
                            "mm-redo",
                            "Redo",
                            "Ctrl+Shift+Z",
                            tokens,
                            cx.listener(|this, _ev, window, cx| {
                                this.state.more_menu_open = false;
                                this.execute_command(CommandId::RedoEdit, window, cx);
                            }),
                        ))
                        .child(menu_row(
                            "mm-copy",
                            "Copy Selection / All",
                            "Ctrl+C",
                            tokens,
                            cx.listener(|this, _ev, window, cx| {
                                this.state.more_menu_open = false;
                                this.execute_command(CommandId::CopySelection, window, cx);
                            }),
                        ))
                    })
                    .when_some(pdf_tab_id, |this, tab_id| {
                        this.child(div().my_1().h(px(1.)).w_full().bg(tokens.border_subtle))
                            .child(menu_row(
                                "mm-pdf-fit-page",
                                "Fit Whole Page",
                                "",
                                tokens,
                                cx.listener(move |this, _ev, window, cx| {
                                    this.state.more_menu_open = false;
                                    let avail_w = f32::from(window.viewport_size().width)
                                        - if this.state.sidebar_open {
                                            this.state.sidebar_width
                                        } else {
                                            0.0
                                        };
                                    let avail_h = f32::from(window.viewport_size().height) - 108.0;
                                    if let Some(p) = this.state.active_pdf_mut() {
                                        p.fit_page(avail_w, avail_h);
                                        p.scroll_to_page(p.current_page);
                                    }
                                    schedule_pdf_prefetches(this, tab_id, cx);
                                    cx.notify();
                                }),
                            ))
                            .child(menu_row(
                                "mm-pdf-book",
                                if pdf_is_book {
                                    "Book Layout ✓"
                                } else {
                                    "Book Layout (Cover + Spread)"
                                },
                                "",
                                tokens,
                                cx.listener(|this, _ev, _w, cx| {
                                    this.state.more_menu_open = false;
                                    if let Some(p) = this.state.active_pdf_mut() {
                                        p.layout = PdfLayoutMode::Book;
                                        p.scroll_to_page(p.current_page);
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(menu_row(
                                "mm-pdf-rtl",
                                if pdf_rtl {
                                    "RTL Spread Order ✓"
                                } else {
                                    "RTL Spread Order"
                                },
                                "",
                                tokens,
                                cx.listener(|this, _ev, _w, cx| {
                                    this.state.more_menu_open = false;
                                    if let Some(p) = this.state.active_pdf_mut() {
                                        p.rtl = !p.rtl;
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(menu_row(
                                "mm-pdf-rot-cw",
                                "Rotate Right (90°)",
                                "",
                                tokens,
                                cx.listener(move |this, _ev, _w, cx| {
                                    this.state.more_menu_open = false;
                                    if let Some(p) = this.state.active_pdf_mut() {
                                        p.rotate_cw();
                                    }
                                    schedule_pdf_prefetches(this, tab_id, cx);
                                    cx.notify();
                                }),
                            ))
                            .child(menu_row(
                                "mm-pdf-rot-ccw",
                                "Rotate Left (90°)",
                                "",
                                tokens,
                                cx.listener(move |this, _ev, _w, cx| {
                                    this.state.more_menu_open = false;
                                    if let Some(p) = this.state.active_pdf_mut() {
                                        p.rotate_ccw();
                                    }
                                    schedule_pdf_prefetches(this, tab_id, cx);
                                    cx.notify();
                                }),
                            ))
                            .child(menu_row(
                                "mm-pdf-organize",
                                "Organize Pages…",
                                "",
                                tokens,
                                cx.listener(|this, _ev, _w, cx| {
                                    this.state.more_menu_open = false;
                                    if let Some(p) = this.state.active_pdf_mut() {
                                        let count = p.page_count();
                                        p.organize_pages = Some(
                                            crate::views::pdf::OrganizePagesState::from_page_count(
                                                count,
                                            ),
                                        );
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(menu_row(
                                "mm-pdf-back",
                                "Jump Back",
                                "",
                                tokens,
                                cx.listener(move |this, _ev, _w, cx| {
                                    this.state.more_menu_open = false;
                                    if let Some(p) = this.state.active_pdf_mut() {
                                        p.go_back();
                                    }
                                    schedule_pdf_prefetches(this, tab_id, cx);
                                    cx.notify();
                                }),
                            ))
                            .child(menu_row(
                                "mm-pdf-fwd",
                                "Jump Forward",
                                "",
                                tokens,
                                cx.listener(move |this, _ev, _w, cx| {
                                    this.state.more_menu_open = false;
                                    if let Some(p) = this.state.active_pdf_mut() {
                                        p.go_forward();
                                    }
                                    schedule_pdf_prefetches(this, tab_id, cx);
                                    cx.notify();
                                }),
                            ))
                            .child(menu_row(
                                "mm-pdf-copy",
                                "Copy Page Text",
                                "Ctrl+C",
                                tokens,
                                cx.listener(|this, _ev, window, cx| {
                                    this.state.more_menu_open = false;
                                    this.execute_command(CommandId::CopySelection, window, cx);
                                }),
                            ))
                    })
                    .when(has_structured, |this| {
                        this.child(menu_row(
                            "mm-format",
                            "Format Document",
                            "Ctrl+Shift+F",
                            tokens,
                            cx.listener(|this, _ev, window, cx| {
                                this.state.more_menu_open = false;
                                this.execute_command(CommandId::FormatDocument, window, cx);
                            }),
                        ))
                    })
                    .child(div().my_1().h(px(1.)).w_full().bg(tokens.border_subtle))
                    .when(has_tab, |this| {
                        this.child(menu_row(
                            "mm-info",
                            "Document Properties",
                            "Ctrl+I",
                            tokens,
                            cx.listener(|this, _ev, window, cx| {
                                this.state.more_menu_open = false;
                                this.execute_command(CommandId::ToggleDocumentInfo, window, cx);
                            }),
                        ))
                        .child(menu_row(
                            "mm-dup",
                            "Duplicate Tab",
                            "",
                            tokens,
                            cx.listener(|this, _ev, window, cx| {
                                this.state.more_menu_open = false;
                                this.execute_command(CommandId::DuplicateActiveTab, window, cx);
                            }),
                        ))
                    })
                    .when(has_multiple_tabs, |this| {
                        this.child(menu_row(
                            "mm-close-others",
                            "Close Other Tabs",
                            "",
                            tokens,
                            cx.listener(|this, _ev, window, cx| {
                                this.state.more_menu_open = false;
                                this.execute_command(CommandId::CloseOtherTabs, window, cx);
                            }),
                        ))
                    })
                    .child(menu_row(
                        "mm-fullscreen",
                        "Toggle Fullscreen",
                        "F11",
                        tokens,
                        cx.listener(|this, _ev, window, cx| {
                            this.state.more_menu_open = false;
                            this.execute_command(CommandId::ToggleFullscreen, window, cx);
                        }),
                    ))
                    .child(menu_row(
                        "mm-palette",
                        "All Commands…",
                        "Ctrl+K",
                        tokens,
                        cx.listener(|this, _ev, _w, cx| {
                            this.state.more_menu_open = false;
                            this.state.toggle_palette();
                            cx.notify();
                        }),
                    )),
            )
    }

    fn render_info_modal(&self, tokens: ThemeTokens, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(tab) = self.state.active_tab() else {
            return div().into_any_element();
        };
        let folder = tab
            .path
            .parent()
            .and_then(|p| p.to_str())
            .unwrap_or("—")
            .to_owned();
        let size_text = tab
            .byte_len
            .map(format_bytes)
            .unwrap_or_else(|| "Unknown".to_owned());

        let mut details: Vec<(&'static str, String)> = vec![
            ("Format", tab.format_label.to_owned()),
            ("File size", size_text),
            ("Location", folder),
            (
                "Privacy",
                "Local file · Offline only (no remote loading)".to_owned(),
            ),
        ];

        if let Some(pdf) = self.state.active_pdf() {
            let info = &pdf.info;
            details.push(("Pages", format!("{}", info.page_count)));
            if let Some(t) = &info.title {
                details.push(("Title", t.clone()));
            }
            if let Some(a) = &info.author {
                details.push(("Author", a.clone()));
            }
            if let Some(p0) = info.pages.first() {
                details.push((
                    "Page size",
                    format!("{:.0} × {:.0} pt", p0.width_pt, p0.height_pt),
                ));
            }
            let p = info.permissions;
            details.push((
                "Permissions",
                format!(
                    "Print: {} · Copy: {} · Modify: {}",
                    if p.can_print { "Yes" } else { "No" },
                    if p.can_copy { "Yes" } else { "No" },
                    if p.can_modify { "Yes" } else { "No" }
                ),
            ));
            details.push(("Annotations", format!("{}", pdf.annotations.len())));
            details.push(("Attachments", format!("{}", info.attachments.len())));
        } else if let Some(md) = self.state.active_markdown() {
            let words = md.doc.raw_source.split_whitespace().count();
            let lines = md.doc.raw_source.bytes().filter(|&b| b == b'\n').count() + 1;
            details.push(("Outline", format!("{} headings", md.outline.len())));
            details.push(("Length", format!("{words} words · {lines} lines")));
            details.push((
                "State",
                if md.editor.is_dirty() {
                    "Unsaved changes".to_owned()
                } else {
                    "Saved on disk".to_owned()
                },
            ));
        } else if let Some(st) = self.state.active_structured() {
            details.push(("Type", st.kind.label().to_owned()));
            details.push((
                "Validation",
                match &st.diagnostic {
                    None => "Valid".to_owned(),
                    Some(d) => format!("Line {}, Col {}: {}", d.line, d.column, d.message),
                },
            ));
            details.push((
                "State",
                if st.editor.is_dirty() {
                    "Unsaved changes".to_owned()
                } else {
                    "Saved on disk".to_owned()
                },
            ));
        } else if let Some(img) = self.state.active_image() {
            details.push(("Image type", img.doc.format_label.to_owned()));
            details.push((
                "Dimensions",
                format!("{} × {} px", img.doc.width, img.doc.height),
            ));
            details.push(("Rotation", format!("{}°", img.rotation_deg)));
        } else if let Some(comic) = self.state.active_comic() {
            details.push(("Pages", format!("{}", comic.page_count())));
            details.push((
                "Reading order",
                if comic.rtl {
                    "Right-to-left"
                } else {
                    "Left-to-right"
                }
                .to_owned(),
            ));
            if let Some(name) = comic.archive.page_name(comic.current_page) {
                details.push(("Current page", name.to_owned()));
            }
        } else if let Some(sp) = self.state.active_spreadsheet() {
            details.push(("Type", sp.kind().label().to_owned()));
            details.push(("Sheets", format!("{}", sp.doc.sheets.len())));
            if let Some(sheet) = sp.current_sheet() {
                details.push((
                    "Active sheet",
                    format!(
                        "{} ({} rows × {} cols)",
                        sheet.name,
                        sheet.rows.len(),
                        sheet.col_count
                    ),
                ));
            }
            details.push((
                "Formulas",
                "Shows cached values & formula text (no recalculation)".to_owned(),
            ));
        } else if let Some(off) = self.state.active_office() {
            details.push(("Type", off.kind().label().to_owned()));
            if off.is_presentation() {
                details.push(("Slides", format!("{}", off.slide_count())));
            } else {
                details.push(("Outline", format!("{} headings", off.doc.outline().len())));
            }
            details.push((
                "Fidelity",
                "Structured offline preview (macros disabled)".to_owned(),
            ));
        }

        let attachments: Vec<(usize, String, u64)> = self
            .state
            .active_pdf()
            .map(|pdf| {
                pdf.info
                    .attachments
                    .iter()
                    .map(|a| (a.index, a.name.clone(), a.byte_len))
                    .collect()
            })
            .unwrap_or_default();
        let active_tab_id = tab.id;

        div()
            .id("info-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(tokens.backdrop)
            .on_click(cx.listener(|this, _ev, _w, cx| {
                this.state.info_open = false;
                cx.notify();
            }))
            .child(
                div()
                    .id("info-modal")
                    .w(px(440.))
                    .flex()
                    .flex_col()
                    .rounded(px(10.))
                    .bg(tokens.paper)
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .overflow_hidden()
                    .on_click(|_ev, _w, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_4()
                            .py_3()
                            .border_b_1()
                            .border_color(tokens.border_subtle)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(tokens.text_primary)
                                            .child("Document Properties"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(tokens.text_secondary)
                                            .child(tab.title.clone()),
                                    ),
                            )
                            .child(ghost_button(
                                "info-close",
                                "×",
                                tokens,
                                false,
                                cx.listener(|this, _ev, _w, cx| {
                                    this.state.info_open = false;
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(div().flex().flex_col().p_4().gap_2p5().children(
                        details.into_iter().map(|(label, val)| {
                            div()
                                .flex()
                                .items_start()
                                .gap_3()
                                .text_xs()
                                .child(
                                    div()
                                        .flex_none()
                                        .w(px(86.))
                                        .text_color(tokens.text_disabled)
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .text_color(tokens.text_primary)
                                        .child(val),
                                )
                        }),
                    ))
                    .when(!attachments.is_empty(), |this| {
                        this.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .px_4()
                                .pb_4()
                                .pt_3()
                                .border_t_1()
                                .border_color(tokens.border_subtle)
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_secondary)
                                        .child("Embedded Files"),
                                )
                                .children(attachments.into_iter().map(|(idx, name, len)| {
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .text_xs()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(0.))
                                                .truncate()
                                                .text_color(tokens.text_primary)
                                                .child(format!("{name} ({})", format_bytes(len))),
                                        )
                                        .child(ghost_button(
                                            ("extract-att", idx),
                                            "Extract…",
                                            tokens,
                                            false,
                                            cx.listener(move |_this, _ev, _w, cx| {
                                                let receiver =
                                                    cx.prompt_for_paths(PathPromptOptions {
                                                        files: false,
                                                        directories: true,
                                                        multiple: false,
                                                        prompt: Some(
                                                            "Extract Attachment To".into(),
                                                        ),
                                                    });
                                                let tab_id = active_tab_id;
                                                cx.spawn(async move |this, cx| {
                                                    let Ok(Ok(Some(dirs))) = receiver.await else {
                                                        return;
                                                    };
                                                    let Some(dest_dir) = dirs.into_iter().next()
                                                    else {
                                                        return;
                                                    };
                                                    let _ = this.update(cx, |shell, cx| {
                                                        if let Some(pdf) = shell
                                                            .state
                                                            .contents
                                                            .get(&tab_id)
                                                            .and_then(TabContent::as_pdf)
                                                        {
                                                            match pdf
                                                                .session
                                                                .extract_attachment(idx, &dest_dir)
                                                            {
                                                                Ok(_) => {
                                                                    shell.state.status_notice =
                                                                        Some(
                                                                            "Extracted attachment"
                                                                                .to_owned(),
                                                                        );
                                                                }
                                                                Err(e) => {
                                                                    shell.state.status_notice =
                                                                        Some(
                                                                            e.message().to_owned(),
                                                                        );
                                                                }
                                                            }
                                                            cx.notify();
                                                        }
                                                    });
                                                })
                                                .detach();
                                            }),
                                        ))
                                })),
                        )
                    }),
            )
            .into_any_element()
    }

    fn render_status_bar(&self, tokens: ThemeTokens) -> impl IntoElement {
        let Some(tab) = self.state.active_tab() else {
            return div().into_any_element();
        };

        let left_text = if let Some(ref notice) = self.state.status_notice {
            notice.clone()
        } else if self.state.active_pdf().is_some() {
            format!("{} · PDF", tab.title)
        } else {
            let save_state = if self.state.tab_is_dirty(tab.id) {
                "Unsaved changes"
            } else {
                "Saved"
            };
            format!("{} · {} · {save_state}", tab.title, tab.format_label)
        };

        let right_text = if let Some(pdf) = self.state.active_pdf() {
            let label = pdf.page_label(pdf.current_page);
            if pdf.rotation_deg == 0 {
                format!(
                    "Page {label} of {}  ·  {}%",
                    pdf.page_count(),
                    pdf.zoom_percent
                )
            } else {
                format!(
                    "Page {label} of {}  ·  {}%  ·  {}°",
                    pdf.page_count(),
                    pdf.zoom_percent,
                    pdf.rotation_deg
                )
            }
        } else if let Some(md) = self.state.active_markdown() {
            if md.editing {
                let (ln, col) = md.editor.cursor_line_col();
                format!("Ln {ln}, Col {col} · {}%", md.zoom_percent)
            } else {
                let words = md.doc.raw_source.split_whitespace().count();
                let mins = (words / 220).max(1);
                let headings = md.outline.len();
                if headings > 0 {
                    format!(
                        "{headings} section{} · ~{mins} min read · {}%",
                        if headings == 1 { "" } else { "s" },
                        md.zoom_percent
                    )
                } else {
                    format!("~{mins} min read · {}%", md.zoom_percent)
                }
            }
        } else if let Some(st) = self.state.active_structured() {
            let (ln, col) = st.editor.cursor_line_col();
            let validity = if st.diagnostic.is_none() {
                "Valid"
            } else {
                "Syntax issue"
            };
            if st.editing {
                format!("Ln {ln}, Col {col} · {validity}")
            } else {
                format!("{} lines · {validity}", st.editor.line_count())
            }
        } else if let Some(txt) = self.state.active_text() {
            let (ln, col) = txt.editor.cursor_line_col();
            let wrap = if txt.word_wrap { "Wrap" } else { "No wrap" };
            if txt.editing {
                format!("Ln {ln}, Col {col} · {} · {wrap}", txt.encoding.label())
            } else {
                format!(
                    "{} lines · {} · {wrap}",
                    txt.line_count(),
                    txt.encoding.label()
                )
            }
        } else if let Some(image) = self.state.active_image() {
            let (w, h) = image.display_dims();
            let zoom_s = if image.fit_mode {
                "Fit".to_owned()
            } else {
                format!("{}%", image.zoom_percent)
            };
            if image.rotation_deg == 0 {
                format!("{w} × {h} px · {} · {zoom_s}", image.doc.format_label)
            } else {
                format!(
                    "{w} × {h} px · {} · {zoom_s} · {}°",
                    image.doc.format_label, image.rotation_deg
                )
            }
        } else if let Some(comic) = self.state.active_comic() {
            let zoom_s = if comic.fit_mode {
                "Fit".to_owned()
            } else {
                format!("{}%", comic.zoom_percent)
            };
            let order = if comic.rtl { " · RTL" } else { "" };
            format!(
                "Page {} of {} · {zoom_s}{order}",
                comic.current_page + 1,
                comic.page_count()
            )
        } else if let Some(sp) = self.state.active_spreadsheet() {
            if let Some(sheet) = sp.current_sheet() {
                format!(
                    "{} rows × {} cols · {}%",
                    sheet.rows.len(),
                    sheet.col_count,
                    sp.zoom_percent
                )
            } else {
                format!("{}%", sp.zoom_percent)
            }
        } else if let Some(off) = self.state.active_office() {
            if off.is_presentation() {
                format!(
                    "Slide {} of {} · {}%",
                    off.current_slide + 1,
                    off.slide_count(),
                    off.zoom_percent
                )
            } else {
                format!("{} · {}%", off.kind().label(), off.zoom_percent)
            }
        } else {
            tab.byte_len
                .map(format_bytes)
                .unwrap_or_else(|| "Ready".to_owned())
        };

        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .h(px(24.))
            .px_3p5()
            .bg(tokens.surface)
            .border_t_1()
            .border_color(tokens.border_subtle)
            .text_xs()
            .text_color(tokens.text_disabled)
            .child(left_text)
            .child(right_text)
            .into_any_element()
    }
}

impl gpui::Render for OmniViewShell {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = ThemeTokens::for_mode(self.state.theme_mode);

        div()
            .id("omniview-root")
            .track_focus(&self.focus_handle)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(tokens.window_background)
            .text_color(tokens.text_primary)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _w, cx| {
                if this.state.resizing_sidebar {
                    this.state.set_sidebar_width(f32::from(ev.position.x));
                    cx.notify();
                    return;
                }
                handle_pdf_mouse_move(this, ev, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, _w, cx| {
                    if this.state.resizing_sidebar {
                        this.state.resizing_sidebar = false;
                        cx.notify();
                        return;
                    }
                    handle_pdf_mouse_up(this, ev, cx);
                }),
            )
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _w, cx| {
                this.open_paths(paths.paths(), cx);
            }))
            .on_action(cx.listener(|this, _: &OpenFile, w, cx| {
                this.execute_command(CommandId::OpenFile, w, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleCommandPalette, _w, cx| {
                this.state.toggle_palette();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &CloseActiveTab, w, cx| {
                this.execute_command(CommandId::CloseActiveTab, w, cx);
            }))
            .on_action(cx.listener(|this, _: &CloseOtherTabs, w, cx| {
                this.execute_command(CommandId::CloseOtherTabs, w, cx);
            }))
            .on_action(cx.listener(|this, _: &CloseAllTabs, w, cx| {
                this.execute_command(CommandId::CloseAllTabs, w, cx);
            }))
            .on_action(cx.listener(|this, _: &ReopenClosedTab, w, cx| {
                this.execute_command(CommandId::ReopenClosedTab, w, cx);
            }))
            .on_action(cx.listener(|this, _: &DuplicateActiveTab, w, cx| {
                this.execute_command(CommandId::DuplicateActiveTab, w, cx);
            }))
            .on_action(cx.listener(|this, _: &NextTab, w, cx| {
                this.execute_command(CommandId::NextTab, w, cx);
            }))
            .on_action(cx.listener(|this, _: &PrevTab, w, cx| {
                this.execute_command(CommandId::PrevTab, w, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, w, cx| {
                this.execute_command(CommandId::ToggleSidebar, w, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleTheme, w, cx| {
                this.execute_command(CommandId::ToggleTheme, w, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleFavorite, w, cx| {
                this.execute_command(CommandId::ToggleFavorite, w, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleSearch, w, cx| {
                this.execute_command(CommandId::ToggleSearch, w, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleDocumentInfo, w, cx| {
                this.execute_command(CommandId::ToggleDocumentInfo, w, cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, w, cx| {
                this.execute_command(CommandId::ZoomIn, w, cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, w, cx| {
                this.execute_command(CommandId::ZoomOut, w, cx);
            }))
            .on_action(cx.listener(|this, _: &ResetZoom, w, cx| {
                this.execute_command(CommandId::ResetZoom, w, cx);
            }))
            .on_action(cx.listener(|this, _: &CopySelection, w, cx| {
                this.execute_command(CommandId::CopySelection, w, cx);
            }))
            .on_action(cx.listener(|this, _: &SaveFile, w, cx| {
                this.execute_command(CommandId::SaveFile, w, cx);
            }))
            .on_action(cx.listener(|this, _: &SaveAs, w, cx| {
                this.execute_command(CommandId::SaveAs, w, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleEditMode, w, cx| {
                this.execute_command(CommandId::ToggleEditMode, w, cx);
            }))
            .on_action(cx.listener(|this, _: &FormatDocument, w, cx| {
                this.execute_command(CommandId::FormatDocument, w, cx);
            }))
            .on_action(cx.listener(|this, _: &UndoEdit, w, cx| {
                this.execute_command(CommandId::UndoEdit, w, cx);
            }))
            .on_action(cx.listener(|this, _: &RedoEdit, w, cx| {
                this.execute_command(CommandId::RedoEdit, w, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleFullscreen, w, cx| {
                this.execute_command(CommandId::ToggleFullscreen, w, cx);
            }))
            .on_action(cx.listener(|this, _: &QuitApp, w, cx| {
                this.execute_command(CommandId::QuitApp, w, cx);
            }))
            .overflow_hidden()
            .child(self.render_tab_bar(tokens, cx))
            .child(self.render_context_toolbar(tokens, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.))
                    .min_w(px(0.))
                    .overflow_hidden()
                    .when(self.state.sidebar_open, |this| {
                        this.child(render_sidebar(self, tokens, cx))
                    })
                    .child(self.render_canvas(tokens, cx)),
            )
            .child(self.render_status_bar(tokens))
            .when(self.state.more_menu_open, |this| {
                this.child(self.render_more_menu(tokens, cx))
            })
            .when(self.state.info_open, |this| {
                this.child(self.render_info_modal(tokens, cx))
            })
            .when(self.state.palette_open, |this| {
                this.child(self.render_palette(tokens, cx))
            })
            .when_some(
                self.state
                    .active_pdf()
                    .filter(|p| p.color_picker_open)
                    .map(|p| p.active_color),
                |this, ac| this.child(self.render_pdf_color_popover(ac, tokens, cx)),
            )
            .when_some(
                self.state.active_tab().and_then(|t| {
                    self.state
                        .active_pdf()
                        .and_then(|p| p.note_editor.clone().map(|ne| (t.id, ne)))
                }),
                |this, (tab_id, ne)| {
                    this.child(self.render_pdf_note_modal(tab_id, &ne, tokens, cx))
                },
            )
            .when_some(
                self.state
                    .active_pdf()
                    .and_then(|p| p.organize_pages.clone()),
                |this, org| this.child(self.render_organize_pages_modal(&org, tokens, cx)),
            )
            .when_some(
                self.state
                    .active_tab()
                    .filter(|_| {
                        self.state
                            .active_pdf()
                            .is_some_and(|p| p.discard_confirm_open)
                    })
                    .map(|t| t.id),
                |this, tab_id| this.child(self.render_pdf_discard_modal(tab_id, tokens, cx)),
            )
    }
}
