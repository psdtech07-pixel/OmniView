//! Reusable lightweight text-editing engine for Markdown, JSON, YAML, TXT, and optional LOG.

pub mod io;

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use omniview_core::{AppError, ErrorCategory, Result};

pub use io::{
    clear_recovery_snapshot, file_modified_time, load_recovery_snapshot, save_file_atomic,
    save_recovery_snapshot,
};

const MAX_UNDO_STEPS: usize = 200;

/// Single diagnostic reported by a format validator (JSON, YAML, TOML, XML).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub line: usize,
    pub column: usize,
    pub message: String,
}

/// Match returned by [`TextEditor::find_all`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextMatch {
    pub range: Range<usize>,
    pub line: usize,
    pub column: usize,
}

/// UI-independent editing buffer with undo/redo, find/replace, dirty tracking, and atomic save.
#[derive(Debug, Clone)]
pub struct TextEditor {
    content: String,
    saved_content: String,
    path: Option<PathBuf>,
    last_known_mtime: Option<SystemTime>,
    cursor: usize,
    undo_stack: Vec<String>,
    redo_stack: Vec<String>,
    pub read_only: bool,
}

impl TextEditor {
    /// Creates an editor seeded with `initial` text and optional backing file path.
    pub fn new(initial: impl Into<String>, path: Option<PathBuf>, read_only: bool) -> Self {
        let content = initial.into();
        let last_known_mtime = path.as_deref().and_then(file_modified_time);
        Self {
            saved_content: content.clone(),
            content,
            path,
            last_known_mtime,
            cursor: 0,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            read_only,
        }
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn set_cursor(&mut self, byte_idx: usize) {
        self.cursor = clamp_char_boundary(&self.content, byte_idx);
    }

    pub fn is_dirty(&self) -> bool {
        self.content != self.saved_content
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn line_count(&self) -> usize {
        if self.content.is_empty() {
            1
        } else {
            self.content.bytes().filter(|&b| b == b'\n').count() + 1
        }
    }

    /// Inserts `text` at the cursor (respecting `read_only` and recording undo history).
    pub fn insert_at_cursor(&mut self, text: &str) -> bool {
        if self.read_only || text.is_empty() {
            return false;
        }
        self.push_undo();
        let pos = clamp_char_boundary(&self.content, self.cursor);
        self.content.insert_str(pos, text);
        self.cursor = pos + text.len();
        true
    }

    /// Inserts a newline preserving the current line's leading spaces/tabs.
    pub fn insert_newline_auto_indent(&mut self) -> bool {
        if self.read_only {
            return false;
        }
        let pos = clamp_char_boundary(&self.content, self.cursor);
        let line_start = self.content[..pos].rfind('\n').map_or(0, |i| i + 1);
        let indent: String = self.content[line_start..pos]
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        let insertion = format!("\n{indent}");
        self.insert_at_cursor(&insertion)
    }

    /// Deletes the character immediately before the cursor.
    pub fn backspace(&mut self) -> bool {
        if self.read_only || self.cursor == 0 {
            return false;
        }
        let end = clamp_char_boundary(&self.content, self.cursor);
        let Some((start, _)) = self.content[..end].char_indices().next_back() else {
            return false;
        };
        self.push_undo();
        self.content.replace_range(start..end, "");
        self.cursor = start;
        true
    }

    /// Deletes the character immediately after the cursor.
    pub fn delete_forward(&mut self) -> bool {
        if self.read_only || self.cursor >= self.content.len() {
            return false;
        }
        let start = clamp_char_boundary(&self.content, self.cursor);
        let Some(ch) = self.content[start..].chars().next() else {
            return false;
        };
        self.push_undo();
        self.content.replace_range(start..start + ch.len_utf8(), "");
        true
    }

    pub fn move_left(&mut self) {
        let end = clamp_char_boundary(&self.content, self.cursor);
        if let Some((prev, _)) = self.content[..end].char_indices().next_back() {
            self.cursor = prev;
        }
    }

    pub fn move_right(&mut self) {
        let start = clamp_char_boundary(&self.content, self.cursor);
        if let Some(ch) = self.content[start..].chars().next() {
            self.cursor = start + ch.len_utf8();
        }
    }

    pub fn move_home(&mut self) {
        let pos = clamp_char_boundary(&self.content, self.cursor);
        self.cursor = self.content[..pos].rfind('\n').map_or(0, |i| i + 1);
    }

    pub fn move_end(&mut self) {
        let pos = clamp_char_boundary(&self.content, self.cursor);
        self.cursor = self.content[pos..]
            .find('\n')
            .map_or(self.content.len(), |i| pos + i);
    }

    pub fn move_up(&mut self) {
        let (line, col) = self.cursor_line_col();
        if line > 1 {
            self.set_cursor_line_col(line - 1, col);
        } else {
            self.cursor = 0;
        }
    }

    pub fn move_down(&mut self) {
        let (line, col) = self.cursor_line_col();
        let total = self.line_count();
        if line < total {
            self.set_cursor_line_col(line + 1, col);
        } else {
            self.cursor = self.content.len();
        }
    }

    pub fn move_page(&mut self, line_delta: isize) {
        let (line, col) = self.cursor_line_col();
        let total = self.line_count() as isize;
        let target = (line as isize + line_delta).clamp(1, total) as usize;
        self.set_cursor_line_col(target, col);
    }

    /// Moves cursor to 1-based `(line, col)`, clamping cleanly to line bounds.
    pub fn set_cursor_line_col(&mut self, line_1_based: usize, col_1_based: usize) {
        let target_line = line_1_based.max(1);
        let target_col = col_1_based.max(1);
        let mut line_start = 0usize;
        let mut current_line = 1usize;
        while current_line < target_line {
            match self.content[line_start..].find('\n') {
                Some(rel) => {
                    line_start += rel + 1;
                    current_line += 1;
                }
                None => break,
            }
        }
        let line_end = self.content[line_start..]
            .find('\n')
            .map_or(self.content.len(), |rel| line_start + rel);
        let slice = &self.content[line_start..line_end];
        let byte_col = slice
            .char_indices()
            .nth(target_col - 1)
            .map_or(slice.len(), |(b, _)| b);
        self.cursor = line_start + byte_col;
    }

    /// Returns 1-based `(line, column)` of the current cursor.
    pub fn cursor_line_col(&self) -> (usize, usize) {
        line_col_for_byte(&self.content, self.cursor)
    }

    /// Replaces the entire buffer content (e.g., after formatting) while keeping undo history.
    pub fn replace_all_text(&mut self, new_text: String) -> bool {
        if self.read_only || new_text == self.content {
            return false;
        }
        self.push_undo();
        self.content = new_text;
        self.cursor = self.cursor.min(self.content.len());
        true
    }

    /// Undoes the last edit, returning `true` if state changed.
    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        self.redo_stack
            .push(std::mem::replace(&mut self.content, prev));
        self.cursor = clamp_char_boundary(&self.content, self.cursor);
        true
    }

    /// Redoes the last undone edit, returning `true` if state changed.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        self.undo_stack
            .push(std::mem::replace(&mut self.content, next));
        self.cursor = clamp_char_boundary(&self.content, self.cursor);
        true
    }

    /// Finds all occurrences of `query` with 1-based line/column positions.
    pub fn find_all(&self, query: &str, case_sensitive: bool) -> Vec<TextMatch> {
        if query.is_empty() {
            return Vec::new();
        }
        let mut matches = Vec::new();
        let hay = if case_sensitive {
            self.content.clone()
        } else {
            self.content.to_ascii_lowercase()
        };
        let needle = if case_sensitive {
            query.to_owned()
        } else {
            query.to_ascii_lowercase()
        };
        let mut offset = 0usize;
        while let Some(rel) = hay[offset..].find(&needle) {
            let start = offset + rel;
            let end = start + needle.len();
            let (line, column) = line_col_for_byte(&self.content, start);
            matches.push(TextMatch {
                range: start..end,
                line,
                column,
            });
            offset = start + needle.len().max(1);
            if matches.len() >= 1000 {
                break;
            }
        }
        matches
    }

    /// Replaces all occurrences of `find` with `replace_with`, returning replacement count.
    pub fn replace_all(&mut self, find: &str, replace_with: &str, case_sensitive: bool) -> usize {
        if self.read_only || find.is_empty() {
            return 0;
        }
        let hits = self.find_all(find, case_sensitive);
        if hits.is_empty() {
            return 0;
        }
        self.push_undo();
        let mut out = String::with_capacity(self.content.len());
        let mut cursor = 0usize;
        for hit in &hits {
            out.push_str(&self.content[cursor..hit.range.start]);
            out.push_str(replace_with);
            cursor = hit.range.end;
        }
        out.push_str(&self.content[cursor..]);
        self.content = out;
        self.cursor = self.cursor.min(self.content.len());
        hits.len()
    }

    /// Checks whether the backing file changed on disk since open or last save.
    pub fn has_external_change(&self) -> bool {
        let (Some(path), Some(known)) = (self.path.as_deref(), self.last_known_mtime) else {
            return false;
        };
        file_modified_time(path).is_some_and(|current| current != known)
    }

    /// Saves atomically to the backing path (fails on conflict unless `force` is true).
    pub fn save(&mut self, force: bool) -> Result<()> {
        let path = self.path.clone().ok_or_else(|| {
            AppError::new(
                ErrorCategory::Io,
                "save_document",
                "document has no backing file path",
            )
            .with_next_step("Use Save As to choose a destination file.")
        })?;
        if !force && self.has_external_change() {
            return Err(AppError::new(
                ErrorCategory::Io,
                "save_document",
                "file was modified outside OmniView",
            )
            .with_next_step("Review external changes or use Save As to avoid overwriting them."));
        }
        self.save_as(&path)
    }

    /// Saves atomically to `target_path` and updates dirty state and backing path.
    pub fn save_as(&mut self, target_path: &Path) -> Result<()> {
        save_file_atomic(target_path, self.content.as_bytes())?;
        self.path = Some(target_path.to_path_buf());
        self.saved_content = self.content.clone();
        self.last_known_mtime = file_modified_time(target_path);
        Ok(())
    }

    fn push_undo(&mut self) {
        if self.undo_stack.len() >= MAX_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(self.content.clone());
        self.redo_stack.clear();
    }
}

/// Converts a UTF-8 byte offset to 1-based `(line, column)`.
pub fn line_col_for_byte(text: &str, byte_idx: usize) -> (usize, usize) {
    let idx = clamp_char_boundary(text, byte_idx);
    let prefix = &text[..idx];
    let line = prefix.bytes().filter(|&b| b == b'\n').count() + 1;
    let col = prefix.rfind('\n').map_or(prefix.chars().count(), |nl| {
        prefix[nl + 1..].chars().count()
    }) + 1;
    (line, col)
}

fn clamp_char_boundary(text: &str, idx: usize) -> usize {
    let mut i = idx.min(text.len());
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    #[test]
    fn edits_with_undo_redo_auto_indent_and_find_replace() {
        let mut ed = TextEditor::new("hello", None, false);
        assert!(!ed.is_dirty());
        ed.set_cursor(5);
        assert!(ed.insert_at_cursor(" world"));
        assert!(ed.is_dirty());
        assert_eq!(ed.text(), "hello world");

        assert!(ed.undo());
        assert_eq!(ed.text(), "hello");
        assert!(!ed.is_dirty());
        assert!(ed.redo());
        assert_eq!(ed.text(), "hello world");

        assert_eq!(ed.replace_all("WORLD", "rust", false), 1);
        assert_eq!(ed.text(), "hello rust");

        let mut indented = TextEditor::new("    key: val", None, false);
        indented.set_cursor(indented.text().len());
        assert!(indented.insert_newline_auto_indent());
        assert_eq!(indented.text(), "    key: val\n    ");

        // Cursor navigation and forward delete.
        indented.move_home();
        assert_eq!(indented.cursor_line_col(), (2, 1));
        indented.move_end();
        assert_eq!(indented.cursor_line_col(), (2, 5));
        indented.move_up();
        assert_eq!(indented.cursor_line_col(), (1, 5));
        indented.move_down();
        assert_eq!(indented.cursor_line_col(), (2, 5));
        indented.set_cursor_line_col(1, 3);
        assert_eq!(indented.cursor_line_col(), (1, 3));
        indented.set_cursor_line_col(2, 5);
        indented.move_left();
        assert!(indented.delete_forward());
    }

    #[test]
    fn saves_atomically_and_detects_external_changes() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("omniview-ed-{stamp}"));
        let file = dir.join("note.txt");

        let mut ed = TextEditor::new("v1", None, false);
        ed.save_as(&file).expect("save as");
        assert!(!ed.is_dirty());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "v1");

        // Recovery round-trip.
        let rec_dir = dir.join("recovery");
        save_recovery_snapshot(&rec_dir, "doc-1", "unsaved draft").expect("save recovery");
        assert_eq!(
            load_recovery_snapshot(&rec_dir, "doc-1").expect("load"),
            Some("unsaved draft".to_owned())
        );
        clear_recovery_snapshot(&rec_dir, "doc-1");
        assert!(
            load_recovery_snapshot(&rec_dir, "doc-1")
                .expect("gone")
                .is_none()
        );

        // Simulate external modification with bumped mtime.
        std::thread::sleep(std::time::Duration::from_millis(15));
        std::fs::write(&file, "external").expect("external write");
        assert!(ed.has_external_change());
        assert!(ed.save(false).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
