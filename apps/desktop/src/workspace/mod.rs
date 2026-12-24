//! Non-rendering workspace state coordinating tabs, session persistence, and history.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use omniview_core::{LogEvent, TabId};
use omniview_document_jobs::{CancellationToken, JobScheduler};
use omniview_document_registry::FormatRegistry;
use omniview_document_security::SecurityLimits;
use omniview_document_session::{
    HistoryEntry, HistoryStore, SESSION_SCHEMA_VERSION, SessionSnapshot, load_session,
    save_session_atomic,
};
use omniview_format_ebook::EbookFormatFactory;
use omniview_format_markdown::MarkdownFormatFactory;
use omniview_format_media::{ComicFormatFactory, ImageFormatFactory};
use omniview_format_office::OfficeFormatFactory;
use omniview_format_pdf::PdfFormatFactory;
use omniview_format_spreadsheet::SpreadsheetFormatFactory;
use omniview_format_structured_data::StructuredFormatFactory;
use omniview_format_text::TextFormatFactory;
use omniview_platform::AppPaths;
use zeroize::Zeroizing;

pub mod tabs;

use self::tabs::{TabManager, WorkspaceTab};
use crate::commands::{CommandDescriptor, filter_commands};
use crate::themes::ThemeMode;
use crate::views::ebook::LoadedEbook;
use crate::views::markdown::LoadedMarkdown;
use crate::views::media::{LoadedComic, LoadedImage};
use crate::views::office::{DocxPdfState, LoadedOffice, OfficeViewMode};
use crate::views::pdf::LoadedPdf;
use crate::views::spreadsheet::LoadedSpreadsheet;
use crate::views::structured::LoadedStructured;
use crate::views::text::LoadedText;

/// Contextual sidebar navigation panels (Okular-inspired, ready for Phase D PDF).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SidebarSection {
    #[default]
    Library,
    Contents,
    Thumbnails,
    Bookmarks,
    Annotations,
}

impl SidebarSection {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Library => "Library",
            Self::Contents => "Contents",
            Self::Thumbnails => "Pages",
            Self::Bookmarks => "Marks",
            Self::Annotations => "Notes",
        }
    }

    pub const fn icon(self) -> &'static str {
        match self {
            Self::Library => "▤",
            Self::Contents => "≡",
            Self::Thumbnails => "▦",
            Self::Bookmarks => "★",
            Self::Annotations => "✎",
        }
    }
}

pub const SIDEBAR_MIN_WIDTH: f32 = 200.0;
pub const SIDEBAR_MAX_WIDTH: f32 = 440.0;
pub const SIDEBAR_DEFAULT_WIDTH: f32 = 276.0;

/// Loaded runtime document state associated with a tab ID.
pub enum TabContent {
    Loading,
    Markdown(Box<LoadedMarkdown>),
    Pdf(Box<LoadedPdf>),
    Structured(Box<LoadedStructured>),
    Text(Box<LoadedText>),
    Image(Box<LoadedImage>),
    Comic(Box<LoadedComic>),
    Spreadsheet(Box<LoadedSpreadsheet>),
    Office(Box<LoadedOffice>),
    Ebook(Box<LoadedEbook>),
    PasswordRequired {
        path: PathBuf,
        wrong_attempt: bool,
        buffer: Zeroizing<String>,
    },
    Unsupported(String),
    Failed(String),
}

impl TabContent {
    /// Returns the active PDFium viewer state (native PDF tabs and DOCX/ODT/PPTX Original view).
    pub fn as_pdf(&self) -> Option<&LoadedPdf> {
        match self {
            Self::Pdf(pdf) => Some(pdf),
            Self::Office(off)
                if off.uses_pdf_original_view() && off.view_mode == OfficeViewMode::Original =>
            {
                match &off.docx_pdf {
                    DocxPdfState::Ready(pdf) => Some(pdf),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Mutable counterpart to [`Self::as_pdf`].
    pub fn as_pdf_mut(&mut self) -> Option<&mut LoadedPdf> {
        match self {
            Self::Pdf(pdf) => Some(pdf),
            Self::Office(off)
                if off.uses_pdf_original_view() && off.view_mode == OfficeViewMode::Original =>
            {
                match &mut off.docx_pdf {
                    DocxPdfState::Ready(pdf) => Some(pdf),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

/// Holds the active workspace state independently of GPUI element construction.
pub struct WorkspaceState {
    pub tabs: TabManager,
    pub contents: HashMap<TabId, TabContent>,
    pub cancel_tokens: HashMap<TabId, CancellationToken>,
    pub registry: Arc<FormatRegistry>,
    pub scheduler: JobScheduler,
    pub theme_mode: ThemeMode,
    pub sidebar_open: bool,
    pub sidebar_section: SidebarSection,
    pub sidebar_width: f32,
    pub resizing_sidebar: bool,
    pub paths_ready: bool,
    pub session_path: Option<PathBuf>,
    pub conversion_cache_dir: PathBuf,
    pub history: HistoryStore,
    pub recent_entries: Vec<HistoryEntry>,
    pub favorite_entries: Vec<HistoryEntry>,
    pub palette_open: bool,
    pub palette_query: String,
    pub palette_selected: usize,
    pub more_menu_open: bool,
    pub info_open: bool,
    pub search_open: bool,
    pub home_open: bool,
    pub home_context_menu_path: Option<PathBuf>,
    pub status_notice: Option<String>,
    pub error_banner: Option<String>,
    pub load_generation: u64,
}

impl WorkspaceState {
    /// Initializes workspace state from platform directories and any CLI file arguments.
    pub fn initialize(cli_paths: Vec<PathBuf>) -> Self {
        let (paths_ready, session_path, conversion_cache_dir, history) = match AppPaths::discover()
            .and_then(|paths| {
                paths.ensure_dirs()?;
                Ok(paths)
            }) {
            Ok(paths) => {
                let session_file = paths.data_dir.join("session.json");
                // Keep existing subdirectory name so previously cached PDFs remain warm.
                let conv_cache = paths.cache_dir.join("wordcraft");
                let db_file = paths.data_dir.join("history.sqlite");
                let store = match HistoryStore::open(&db_file) {
                    Ok(store) => store,
                    Err(err) => {
                        tracing::warn!(category = %err.category(), "{}", err.message());
                        HistoryStore::open_in_memory().expect("in-memory sqlite fallback")
                    }
                };
                LogEvent::info("startup", "workspace storage initialized");
                (true, Some(session_file), conv_cache, store)
            }
            Err(err) => {
                tracing::warn!(category = %err.category(), "{}", err.message());
                let store = HistoryStore::open_in_memory().expect("in-memory sqlite fallback");
                let conv_cache = std::env::temp_dir().join("omniview-wordcraft-cache");
                (false, None, conv_cache, store)
            }
        };

        let mut tabs = TabManager::new();
        let mut theme_mode = ThemeMode::Dark;
        let mut sidebar_open = true;
        let mut error_banner = None;

        if let Some(ref path) = session_path {
            match load_session(path) {
                Ok(Some(snapshot)) => {
                    theme_mode = if snapshot.dark_theme {
                        ThemeMode::Dark
                    } else {
                        ThemeMode::Light
                    };
                    sidebar_open = snapshot.sidebar_open;
                    tabs.restore_from_session(&snapshot.tabs, snapshot.active_tab_index);
                }
                Ok(None) => {}
                Err(err) => {
                    tracing::warn!(category = %err.category(), "{}", err.message());
                    error_banner = Some(err.message().to_owned());
                }
            }
        }

        let mut registry = FormatRegistry::new(SecurityLimits::default());
        registry.register(Arc::new(PdfFormatFactory));
        registry.register(Arc::new(MarkdownFormatFactory));
        registry.register(Arc::new(StructuredFormatFactory));
        registry.register(Arc::new(TextFormatFactory));
        registry.register(Arc::new(ImageFormatFactory));
        registry.register(Arc::new(ComicFormatFactory));
        registry.register(Arc::new(SpreadsheetFormatFactory));
        registry.register(Arc::new(OfficeFormatFactory));
        registry.register(Arc::new(EbookFormatFactory));

        let initial_home_open = cli_paths.is_empty() && tabs.tabs().is_empty();
        let mut state = Self {
            tabs,
            contents: HashMap::new(),
            cancel_tokens: HashMap::new(),
            registry: Arc::new(registry),
            scheduler: JobScheduler::new(2, 32),
            theme_mode,
            sidebar_open,
            sidebar_section: SidebarSection::Library,
            sidebar_width: SIDEBAR_DEFAULT_WIDTH,
            resizing_sidebar: false,
            paths_ready,
            session_path,
            conversion_cache_dir,
            history,
            recent_entries: Vec::new(),
            favorite_entries: Vec::new(),
            palette_open: false,
            palette_query: String::new(),
            palette_selected: 0,
            more_menu_open: false,
            info_open: false,
            search_open: false,
            home_open: initial_home_open,
            home_context_menu_path: None,
            status_notice: None,
            error_banner,
            load_generation: 0,
        };

        if !cli_paths.is_empty() {
            state.open_paths(&cli_paths);
        } else {
            state.refresh_history();
        }

        state
    }

    pub fn showing_home(&self) -> bool {
        self.home_open || self.tabs.tabs().is_empty()
    }

    pub fn clear_recent_history(&mut self) {
        if let Err(err) = self.history.clear_recents() {
            tracing::warn!(category = %err.category(), "{}", err.message());
        }
        self.home_context_menu_path = None;
        self.refresh_history();
    }

    pub fn active_tab(&self) -> Option<&WorkspaceTab> {
        self.tabs.active_tab()
    }

    pub fn active_markdown(&self) -> Option<&LoadedMarkdown> {
        let tab = self.active_tab()?;
        match self.contents.get(&tab.id) {
            Some(TabContent::Markdown(md)) => Some(md),
            _ => None,
        }
    }

    pub fn active_markdown_mut(&mut self) -> Option<&mut LoadedMarkdown> {
        let tab_id = self.active_tab()?.id;
        match self.contents.get_mut(&tab_id) {
            Some(TabContent::Markdown(md)) => Some(md),
            _ => None,
        }
    }

    pub fn active_structured(&self) -> Option<&LoadedStructured> {
        let tab = self.active_tab()?;
        match self.contents.get(&tab.id) {
            Some(TabContent::Structured(st)) => Some(st),
            _ => None,
        }
    }

    pub fn active_structured_mut(&mut self) -> Option<&mut LoadedStructured> {
        let tab_id = self.active_tab()?.id;
        match self.contents.get_mut(&tab_id) {
            Some(TabContent::Structured(st)) => Some(st),
            _ => None,
        }
    }

    pub fn active_pdf(&self) -> Option<&LoadedPdf> {
        let tab = self.active_tab()?;
        self.contents.get(&tab.id)?.as_pdf()
    }

    pub fn active_pdf_mut(&mut self) -> Option<&mut LoadedPdf> {
        let tab_id = self.active_tab()?.id;
        self.contents.get_mut(&tab_id)?.as_pdf_mut()
    }

    pub fn active_text(&self) -> Option<&LoadedText> {
        let tab = self.active_tab()?;
        match self.contents.get(&tab.id) {
            Some(TabContent::Text(txt)) => Some(txt),
            _ => None,
        }
    }

    pub fn active_text_mut(&mut self) -> Option<&mut LoadedText> {
        let tab_id = self.active_tab()?.id;
        match self.contents.get_mut(&tab_id) {
            Some(TabContent::Text(txt)) => Some(txt),
            _ => None,
        }
    }

    pub fn active_image(&self) -> Option<&LoadedImage> {
        let tab = self.active_tab()?;
        match self.contents.get(&tab.id) {
            Some(TabContent::Image(img)) => Some(img),
            _ => None,
        }
    }

    pub fn active_image_mut(&mut self) -> Option<&mut LoadedImage> {
        let tab_id = self.active_tab()?.id;
        match self.contents.get_mut(&tab_id) {
            Some(TabContent::Image(img)) => Some(img),
            _ => None,
        }
    }

    pub fn active_comic(&self) -> Option<&LoadedComic> {
        let tab = self.active_tab()?;
        match self.contents.get(&tab.id) {
            Some(TabContent::Comic(comic)) => Some(comic),
            _ => None,
        }
    }

    pub fn active_comic_mut(&mut self) -> Option<&mut LoadedComic> {
        let tab_id = self.active_tab()?.id;
        match self.contents.get_mut(&tab_id) {
            Some(TabContent::Comic(comic)) => Some(comic),
            _ => None,
        }
    }

    pub fn active_spreadsheet(&self) -> Option<&LoadedSpreadsheet> {
        let tab = self.active_tab()?;
        match self.contents.get(&tab.id) {
            Some(TabContent::Spreadsheet(sp)) => Some(sp),
            _ => None,
        }
    }

    pub fn active_spreadsheet_mut(&mut self) -> Option<&mut LoadedSpreadsheet> {
        let tab_id = self.active_tab()?.id;
        match self.contents.get_mut(&tab_id) {
            Some(TabContent::Spreadsheet(sp)) => Some(sp),
            _ => None,
        }
    }

    pub fn active_office(&self) -> Option<&LoadedOffice> {
        let tab = self.active_tab()?;
        match self.contents.get(&tab.id) {
            Some(TabContent::Office(off)) => Some(off),
            _ => None,
        }
    }

    pub fn active_office_mut(&mut self) -> Option<&mut LoadedOffice> {
        let tab_id = self.active_tab()?.id;
        match self.contents.get_mut(&tab_id) {
            Some(TabContent::Office(off)) => Some(off),
            _ => None,
        }
    }

    pub fn active_ebook(&self) -> Option<&LoadedEbook> {
        let tab = self.active_tab()?;
        match self.contents.get(&tab.id) {
            Some(TabContent::Ebook(book)) => Some(book),
            _ => None,
        }
    }

    pub fn active_ebook_mut(&mut self) -> Option<&mut LoadedEbook> {
        let tab_id = self.active_tab()?.id;
        match self.contents.get_mut(&tab_id) {
            Some(TabContent::Ebook(book)) => Some(book),
            _ => None,
        }
    }

    pub fn tab_is_dirty(&self, tab_id: TabId) -> bool {
        match self.contents.get(&tab_id) {
            Some(TabContent::Markdown(md)) => md.editor.is_dirty(),
            Some(TabContent::Structured(st)) => st.editor.is_dirty(),
            Some(TabContent::Text(txt)) => txt.editor.is_dirty(),
            Some(content) => content.as_pdf().is_some_and(|pdf| pdf.dirty),
            None => false,
        }
    }

    /// Returns contextual sidebar sections appropriate for the active document.
    pub fn available_sidebar_sections(&self) -> Vec<SidebarSection> {
        if let Some(tab) = self.active_tab() {
            if self.active_pdf().is_some() || tab.format_label == "PDF" {
                return vec![
                    SidebarSection::Thumbnails,
                    SidebarSection::Contents,
                    SidebarSection::Bookmarks,
                    SidebarSection::Annotations,
                    SidebarSection::Library,
                ];
            }
            if tab.format_label == "COMIC" {
                return vec![SidebarSection::Thumbnails, SidebarSection::Library];
            }
            if tab.format_label == "SLIDE" {
                return vec![SidebarSection::Thumbnails, SidebarSection::Library];
            }
            if let Some(book) = self.active_ebook() {
                if book.chapter_count() > 1 {
                    return vec![
                        SidebarSection::Contents,
                        SidebarSection::Bookmarks,
                        SidebarSection::Library,
                    ];
                }
                if !book.doc.outline.is_empty() {
                    return vec![SidebarSection::Contents, SidebarSection::Library];
                }
            }
            if self
                .active_office()
                .is_some_and(|off| !off.doc.outline().is_empty())
            {
                return vec![SidebarSection::Contents, SidebarSection::Library];
            }
            if self
                .active_markdown()
                .is_some_and(|md| !md.outline.is_empty())
            {
                return vec![SidebarSection::Contents, SidebarSection::Library];
            }
        }
        vec![SidebarSection::Library]
    }

    /// Resolves the active sidebar section, falling back to `Library` when unavailable.
    pub fn effective_sidebar_section(&self) -> SidebarSection {
        let allowed = self.available_sidebar_sections();
        if allowed.contains(&self.sidebar_section) {
            self.sidebar_section
        } else {
            allowed[0]
        }
    }

    pub fn set_sidebar_width(&mut self, width: f32) {
        self.sidebar_width = width.clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH);
    }

    pub fn close_overlays(&mut self) {
        self.close_palette();
        self.more_menu_open = false;
        self.info_open = false;
    }

    pub fn cancel_tab_job(&mut self, tab_id: TabId) {
        if let Some(token) = self.cancel_tokens.remove(&tab_id) {
            token.cancel();
        }
        self.contents.remove(&tab_id);
    }

    pub fn next_generation(&mut self) -> u64 {
        self.load_generation = self.load_generation.wrapping_add(1);
        self.load_generation
    }

    pub fn is_favorite(&self, path: &Path) -> bool {
        self.favorite_entries.iter().any(|entry| entry.path == path)
    }

    pub fn open_paths(&mut self, paths: &[PathBuf]) -> Vec<(TabId, PathBuf)> {
        let mut opened = Vec::with_capacity(paths.len());
        for path in paths {
            let tab_id = self.tabs.open_path(path.clone(), None);
            if let Err(err) = self.history.record_open(path) {
                tracing::warn!(category = %err.category(), "{}", err.message());
            }
            opened.push((tab_id, path.clone()));
        }
        if !opened.is_empty() {
            self.error_banner = None;
            self.status_notice = Some(if opened.len() == 1 {
                "Opened 1 document".to_owned()
            } else {
                format!("Opened {} documents", opened.len())
            });
            self.refresh_history();
            self.persist_session();
        }
        opened
    }

    pub fn toggle_favorite_path(&mut self, path: &Path) {
        match self.history.toggle_favorite(path) {
            Ok(is_fav) => {
                self.status_notice = Some(if is_fav {
                    "Pinned to favorites".to_owned()
                } else {
                    "Removed from favorites".to_owned()
                });
                self.refresh_history();
            }
            Err(err) => {
                self.error_banner = Some(err.message().to_owned());
            }
        }
    }

    pub fn remove_history_path(&mut self, path: &Path) {
        if let Err(err) = self.history.remove(path) {
            self.error_banner = Some(err.message().to_owned());
            return;
        }
        if self
            .home_context_menu_path
            .as_deref()
            .is_some_and(|p| p == path)
        {
            self.home_context_menu_path = None;
        }
        self.refresh_history();
    }

    pub fn refresh_history(&mut self) {
        if let Ok(recents) = self.history.list_recent(12) {
            self.recent_entries = recents;
        }
        if let Ok(favs) = self.history.list_favorites() {
            self.favorite_entries = favs;
        }
    }

    pub fn persist_session(&mut self) {
        let Some(ref path) = self.session_path else {
            return;
        };
        let snapshot = SessionSnapshot {
            schema_version: SESSION_SCHEMA_VERSION,
            tabs: self.tabs.to_session_tabs(),
            active_tab_index: self.tabs.active_index(),
            sidebar_open: self.sidebar_open,
            dark_theme: self.theme_mode.is_dark(),
        };
        if let Err(err) = save_session_atomic(path, &snapshot) {
            tracing::warn!(category = %err.category(), "{}", err.message());
            self.error_banner = Some(err.message().to_owned());
        }
    }

    pub fn toggle_palette(&mut self) {
        self.palette_open = !self.palette_open;
        if self.palette_open {
            self.palette_query.clear();
            self.palette_selected = 0;
        }
    }

    pub fn close_palette(&mut self) {
        self.palette_open = false;
        self.palette_query.clear();
        self.palette_selected = 0;
    }

    pub fn filtered_commands(&self) -> Vec<&'static CommandDescriptor> {
        filter_commands(&self.palette_query)
    }

    pub fn move_palette_selection(&mut self, delta: isize) {
        let len = self.filtered_commands().len();
        if len == 0 {
            self.palette_selected = 0;
            return;
        }
        let next = (self.palette_selected as isize + delta).rem_euclid(len as isize);
        self.palette_selected = next as usize;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use omniview_document_source::MemorySource;

    fn full_registry() -> FormatRegistry {
        let mut registry = FormatRegistry::new(SecurityLimits::default());
        registry.register(Arc::new(PdfFormatFactory));
        registry.register(Arc::new(MarkdownFormatFactory));
        registry.register(Arc::new(StructuredFormatFactory));
        registry.register(Arc::new(TextFormatFactory));
        registry.register(Arc::new(ImageFormatFactory));
        registry.register(Arc::new(ComicFormatFactory));
        registry.register(Arc::new(SpreadsheetFormatFactory));
        registry.register(Arc::new(OfficeFormatFactory));
        registry.register(Arc::new(EbookFormatFactory));
        registry
    }

    #[test]
    fn resolves_all_formats_by_magic_and_case_insensitive_extension() {
        let registry = full_registry();
        let resolve = |name: &str, bytes: &[u8]| {
            let src = MemorySource::new(name, bytes.to_vec());
            registry.resolve(&src).ok().map(|f| f.id())
        };

        // Case-insensitive extensions
        assert_eq!(resolve("A.PDF", b"placeholder"), Some("pdf"));
        assert_eq!(resolve("NOTES.MD", b"# Hi"), Some("markdown"));
        assert_eq!(resolve("BOOK.DocX", b"zip"), Some("office"));
        assert_eq!(resolve("DECK.PptX", b"zip"), Some("office"));
        assert_eq!(resolve("SLIDE.ODP", b"zip"), Some("office"));
        assert_eq!(resolve("SHEET.XlsX", b"zip"), Some("spreadsheet"));
        assert_eq!(resolve("DATA.CSV", b"a,b\n1,2"), Some("spreadsheet"));
        assert_eq!(resolve("DATA.TSV", b"a\tb\n1\t2"), Some("spreadsheet"));
        assert_eq!(resolve("BOOK.EPUB", b"zip"), Some("ebook"));
        assert_eq!(resolve("READ.FB2", b"<FictionBook/>"), Some("ebook"));
        assert_eq!(resolve("PAGE.HTM", b"<p>hi</p>"), Some("ebook"));
        assert_eq!(resolve("CFG.TOML", b"a = 1"), Some("structured-data"));
        assert_eq!(resolve("CFG.YAML", b"a: 1"), Some("structured-data"));
        assert_eq!(resolve("CFG.JSON", b"{}"), Some("structured-data"));
        assert_eq!(resolve("LOG.LOG", b"INFO ok"), Some("text"));
        assert_eq!(resolve("NOTE.TXT", b"hello"), Some("text"));
        assert_eq!(resolve("SCAN.TIF", b"bytes"), Some("image"));
        assert_eq!(resolve("SCAN.WEBP", b"bytes"), Some("image"));
        assert_eq!(resolve("ISSUE.CBZ", b"zip"), Some("comic"));

        // Magic bytes beat wrong or missing extensions
        assert_eq!(
            resolve("renamed.pdf", b"\x89PNG\r\n\x1a\nxxxx"),
            Some("image")
        );
        assert_eq!(resolve("renamed.txt", b"%PDF-1.7\n"), Some("pdf"));
        assert_eq!(resolve("extensionless", b"{\\rtf1\\ansi}"), Some("office"));
        assert_eq!(resolve("scan_no_ext", b"BM\x00\x00\x00\x00"), Some("image"));
        assert_eq!(
            resolve("tiff_no_ext", b"II*\0\x08\x00\x00\x00"),
            Some("image")
        );
        assert_eq!(
            resolve("page.txt", b"<!DOCTYPE html><html></html>"),
            Some("ebook")
        );
        assert_eq!(
            resolve("book.xml", b"<?xml version=\"1.0\"?><FictionBook>"),
            Some("ebook")
        );
        assert_eq!(
            resolve("data.txt", b"\xef\xbb\xbf<?xml version=\"1.0\"?><root/>"),
            Some("structured-data")
        );

        // Uncompressed ZIP mimetype headers detected even without extension
        let mut epub = vec![0u8; 30];
        epub[..4].copy_from_slice(b"PK\x03\x04");
        epub.extend_from_slice(b"mimetypeapplication/epub+zip");
        assert_eq!(resolve("renamed.zip", &epub), Some("ebook"));

        let mut odt = vec![0u8; 30];
        odt[..4].copy_from_slice(b"PK\x03\x04");
        odt.extend_from_slice(b"mimetypeapplication/vnd.oasis.opendocument.text");
        assert_eq!(resolve("no_ext", &odt), Some("office"));

        let mut ods = vec![0u8; 30];
        ods[..4].copy_from_slice(b"PK\x03\x04");
        ods.extend_from_slice(b"mimetypeapplication/vnd.oasis.opendocument.spreadsheet");
        assert_eq!(resolve("no_ext", &ods), Some("spreadsheet"));

        let mut odp = vec![0u8; 30];
        odp[..4].copy_from_slice(b"PK\x03\x04");
        odp.extend_from_slice(b"mimetypeapplication/vnd.oasis.opendocument.presentation");
        assert_eq!(resolve("no_ext", &odp), Some("office"));

        // Unknown / empty files return None (UnsupportedFormat), never panic
        assert_eq!(resolve("mystery.bin", b""), None);
        assert_eq!(resolve("unknown.xyz", b"\x01\x02\x03\x04"), None);
    }

    #[test]
    fn rejects_cbr_and_malformed_inputs_without_panicking() {
        let registry = full_registry();
        let cancel = CancellationToken::new();

        let rar = Arc::new(MemorySource::new(
            "issue.cbr",
            b"Rar!\x1a\x07\x01\x00fake".to_vec(),
        ));
        let err = registry
            .open(rar, None, &cancel)
            .err()
            .expect("cbr must fail honestly");
        assert_eq!(
            err.category(),
            omniview_core::ErrorCategory::UnsupportedFormat
        );

        let empty_zip = Arc::new(MemorySource::new("bad.docx", b"not-a-zip".to_vec()));
        assert!(registry.open(empty_zip, None, &cancel).is_err());

        let unknown = Arc::new(MemorySource::new("foo.unknown", b"\x00\x01\x02".to_vec()));
        let err = registry
            .open(unknown, None, &cancel)
            .err()
            .expect("unknown must return error");
        assert_eq!(
            err.category(),
            omniview_core::ErrorCategory::UnsupportedFormat
        );
    }
}
