//! Theme-independent tab state management for the OmniView workspace.

use std::path::{Path, PathBuf};

use omniview_core::{IdGenerator, TabId};
use omniview_document_session::SessionTab;

/// Visual state for a single workspace tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceTab {
    pub id: TabId,
    pub title: String,
    pub path: PathBuf,
    pub format_label: &'static str,
    pub group: Option<String>,
    pub exists: bool,
    pub byte_len: Option<u64>,
}

impl WorkspaceTab {
    pub fn from_path(id: TabId, path: PathBuf, group: Option<String>) -> Self {
        let title = path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| "Untitled".to_owned());
        let format_label = classify_extension(&path);
        let metadata = std::fs::metadata(&path).ok();
        let exists = metadata.is_some();
        let byte_len = metadata.map(|m| m.len());

        Self {
            id,
            title,
            path,
            format_label,
            group,
            exists,
            byte_len,
        }
    }

    pub fn to_session_tab(&self) -> SessionTab {
        SessionTab {
            title: self.title.clone(),
            path: self.path.clone(),
            group: self.group.clone(),
        }
    }
}

/// Manages open tabs, active selection, ordering, and recently closed stack.
#[derive(Debug)]
pub struct TabManager {
    ids: IdGenerator,
    tabs: Vec<WorkspaceTab>,
    active_index: Option<usize>,
    closed_stack: Vec<SessionTab>,
}

impl Default for TabManager {
    fn default() -> Self {
        Self::new()
    }
}

impl TabManager {
    pub const MAX_CLOSED_HISTORY: usize = 25;

    pub fn new() -> Self {
        Self {
            ids: IdGenerator::new(),
            tabs: Vec::new(),
            active_index: None,
            closed_stack: Vec::new(),
        }
    }

    pub fn tabs(&self) -> &[WorkspaceTab] {
        &self.tabs
    }

    pub fn active_index(&self) -> Option<usize> {
        self.active_index
    }

    pub fn active_tab(&self) -> Option<&WorkspaceTab> {
        self.active_index.and_then(|idx| self.tabs.get(idx))
    }

    /// Opens `path` in a tab, focusing an existing tab if the same path is already open.
    pub fn open_path(&mut self, path: PathBuf, group: Option<String>) -> TabId {
        if let Some(idx) = self.tabs.iter().position(|t| t.path == path) {
            self.active_index = Some(idx);
            return self.tabs[idx].id;
        }

        let id = self.ids.next_tab_id();
        self.tabs.push(WorkspaceTab::from_path(id, path, group));
        self.active_index = Some(self.tabs.len() - 1);
        id
    }

    /// Opens a duplicate tab for the active document.
    pub fn duplicate_active(&mut self) -> Option<TabId> {
        let active = self.active_tab()?.clone();
        let id = self.ids.next_tab_id();
        let insert_at = self.active_index.map_or(self.tabs.len(), |i| i + 1);
        self.tabs.insert(
            insert_at,
            WorkspaceTab::from_path(id, active.path, active.group),
        );
        self.active_index = Some(insert_at);
        Some(id)
    }

    pub fn select_index(&mut self, index: usize) -> bool {
        if index < self.tabs.len() {
            self.active_index = Some(index);
            true
        } else {
            false
        }
    }

    pub fn next_tab(&mut self) {
        if self.tabs.len() > 1 {
            let current = self.active_index.unwrap_or(0);
            self.active_index = Some((current + 1) % self.tabs.len());
        }
    }

    pub fn prev_tab(&mut self) {
        if self.tabs.len() > 1 {
            let current = self.active_index.unwrap_or(0);
            self.active_index = Some((current + self.tabs.len() - 1) % self.tabs.len());
        }
    }

    pub fn close_index(&mut self, index: usize) -> Option<SessionTab> {
        if index >= self.tabs.len() {
            return None;
        }
        let removed = self.tabs.remove(index);
        let session_tab = removed.to_session_tab();
        self.closed_stack.push(session_tab.clone());
        if self.closed_stack.len() > Self::MAX_CLOSED_HISTORY {
            self.closed_stack.remove(0);
        }

        self.active_index = if self.tabs.is_empty() {
            None
        } else if let Some(active) = self.active_index {
            if active >= self.tabs.len() {
                Some(self.tabs.len() - 1)
            } else if index < active {
                Some(active - 1)
            } else {
                Some(active)
            }
        } else {
            Some(0)
        };

        Some(session_tab)
    }

    pub fn close_active(&mut self) -> Option<SessionTab> {
        let idx = self.active_index?;
        self.close_index(idx)
    }

    pub fn close_others(&mut self) {
        if let Some(active_idx) = self.active_index {
            let kept = self.tabs.remove(active_idx);
            for tab in self.tabs.drain(..) {
                self.closed_stack.push(tab.to_session_tab());
            }
            if self.closed_stack.len() > Self::MAX_CLOSED_HISTORY {
                let overflow = self.closed_stack.len() - Self::MAX_CLOSED_HISTORY;
                self.closed_stack.drain(..overflow);
            }
            self.tabs.push(kept);
            self.active_index = Some(0);
        }
    }

    pub fn close_all(&mut self) {
        for tab in self.tabs.drain(..) {
            self.closed_stack.push(tab.to_session_tab());
        }
        if self.closed_stack.len() > Self::MAX_CLOSED_HISTORY {
            let overflow = self.closed_stack.len() - Self::MAX_CLOSED_HISTORY;
            self.closed_stack.drain(..overflow);
        }
        self.active_index = None;
    }

    pub fn reopen_last_closed(&mut self) -> Option<TabId> {
        let tab = self.closed_stack.pop()?;
        let id = self.ids.next_tab_id();
        self.tabs
            .push(WorkspaceTab::from_path(id, tab.path, tab.group));
        self.active_index = Some(self.tabs.len() - 1);
        Some(id)
    }

    pub fn move_tab(&mut self, from: usize, to: usize) -> bool {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return false;
        }
        let active_id = self.active_tab().map(|t| t.id);
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        if let Some(id) = active_id {
            self.active_index = self.tabs.iter().position(|t| t.id == id);
        }
        true
    }

    pub fn restore_from_session(
        &mut self,
        session_tabs: &[SessionTab],
        active_index: Option<usize>,
    ) {
        self.tabs.clear();
        for st in session_tabs {
            let id = self.ids.next_tab_id();
            self.tabs.push(WorkspaceTab::from_path(
                id,
                st.path.clone(),
                st.group.clone(),
            ));
        }
        self.active_index = if self.tabs.is_empty() {
            None
        } else {
            Some(active_index.unwrap_or(0).min(self.tabs.len() - 1))
        };
    }

    pub fn to_session_tabs(&self) -> Vec<SessionTab> {
        self.tabs.iter().map(WorkspaceTab::to_session_tab).collect()
    }
}

/// Maps common file extensions to concise format labels (hint only; magic sniffing arrives in Phase 3).
pub fn classify_extension(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("pdf") => "PDF",
        Some("md" | "markdown" | "mdx") => "MD",
        Some("docx" | "doc" | "odt" | "rtf") => "DOC",
        Some("xlsx" | "xls" | "ods" | "csv" | "tsv") => "SHEET",
        Some("pptx" | "ppt" | "odp") => "SLIDE",
        Some("epub" | "fb2") => "EBOOK",
        Some("png" | "jpg" | "jpeg" | "webp" | "gif" | "tiff" | "bmp" | "svg") => "IMG",
        Some("json" | "xml" | "yaml" | "yml" | "toml" | "xhtml") => "DATA",
        Some("html" | "htm") => "HTML",
        Some("cbz" | "cbr") => "COMIC",
        Some("log" | "out" | "syslog") => "LOG",
        Some("txt" | "text" | "cfg" | "conf" | "ini" | "env") => "TXT",
        _ => "FILE",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_reorders_closes_and_reopens_tabs() {
        let mut mgr = TabManager::new();
        let a = mgr.open_path(PathBuf::from("/tmp/a.pdf"), None);
        let b = mgr.open_path(PathBuf::from("/tmp/b.md"), None);
        assert_eq!(mgr.tabs().len(), 2);
        assert_eq!(mgr.active_tab().unwrap().id, b);

        // Re-opening existing focuses it without duplicating.
        assert_eq!(mgr.open_path(PathBuf::from("/tmp/a.pdf"), None), a);
        assert_eq!(mgr.tabs().len(), 2);

        // Move tab preserves active identity.
        assert!(mgr.move_tab(0, 1));
        assert_eq!(mgr.active_index(), Some(1));
        assert_eq!(mgr.active_tab().unwrap().id, a);

        // Close and reopen restores path.
        mgr.close_active();
        assert_eq!(mgr.tabs().len(), 1);
        assert!(mgr.reopen_last_closed().is_some());
        assert_eq!(mgr.tabs().len(), 2);
        assert_eq!(mgr.active_tab().unwrap().title, "a.pdf");

        mgr.close_others();
        assert_eq!(mgr.tabs().len(), 1);
        mgr.close_all();
        assert!(mgr.tabs().is_empty());
        assert!(mgr.active_tab().is_none());
    }

    #[test]
    fn cycles_tabs_and_classifies_formats() {
        let mut mgr = TabManager::new();
        mgr.open_path(PathBuf::from("/tmp/one.pdf"), None);
        mgr.open_path(PathBuf::from("/tmp/two.md"), None);
        mgr.prev_tab();
        assert_eq!(mgr.active_index(), Some(0));
        mgr.next_tab();
        assert_eq!(mgr.active_index(), Some(1));

        assert_eq!(classify_extension(Path::new("report.PDF")), "PDF");
        assert_eq!(classify_extension(Path::new("notes.markdown")), "MD");
        assert_eq!(classify_extension(Path::new("sheet.xlsx")), "SHEET");
        assert_eq!(classify_extension(Path::new("unknown.xyz")), "FILE");
    }
}
