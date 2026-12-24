//! SQLite-backed recent files and favorites store.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use omniview_core::{AppError, ErrorCategory, Result};
use rusqlite::{Connection, params};

/// A recent or favorite document entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub path: PathBuf,
    pub display_name: String,
    pub last_opened_unix: i64,
    pub is_favorite: bool,
    pub exists: bool,
}

/// Persisted reading position for a document (no document content stored).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadingPosition {
    pub page_index: usize,
    pub zoom_percent: u16,
    pub rotation_deg: u16,
    pub layout_mode: u8,
}

/// Manages local recent-file history and favorites without storing document contents.
pub struct HistoryStore {
    conn: Connection,
}

impl std::fmt::Debug for HistoryStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistoryStore").finish_non_exhaustive()
    }
}

impl HistoryStore {
    /// Opens or creates the SQLite history database at `path`.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| {
                AppError::new(
                    ErrorCategory::Io,
                    "open_history_store",
                    "failed to create data directory for history database",
                )
                .with_source(err)
            })?;
        }

        let conn = Connection::open(path).map_err(|err| {
            AppError::new(
                ErrorCategory::Io,
                "open_history_store",
                "failed to open SQLite history database",
            )
            .with_source(err)
        })?;
        Self::init(conn)
    }

    /// Creates an in-memory SQLite history store (useful for tests or fallback mode).
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory().map_err(|err| {
            AppError::new(
                ErrorCategory::Internal,
                "open_history_store",
                "failed to open in-memory SQLite history database",
            )
            .with_source(err)
        })?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS history (
                path TEXT PRIMARY KEY NOT NULL,
                display_name TEXT NOT NULL,
                last_opened_unix INTEGER NOT NULL,
                open_seq INTEGER NOT NULL DEFAULT 0,
                is_favorite INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_history_last_opened
                ON history (last_opened_unix DESC, open_seq DESC);
            CREATE TABLE IF NOT EXISTS reading_positions (
                path TEXT PRIMARY KEY NOT NULL,
                page_index INTEGER NOT NULL DEFAULT 0,
                zoom_percent INTEGER NOT NULL DEFAULT 100,
                rotation_deg INTEGER NOT NULL DEFAULT 0,
                layout_mode INTEGER NOT NULL DEFAULT 0,
                updated_unix INTEGER NOT NULL DEFAULT 0
            );",
        )
        .map_err(|err| {
            AppError::new(
                ErrorCategory::Io,
                "init_history_store",
                "failed to initialize history schema",
            )
            .with_source(err)
        })?;

        Ok(Self { conn })
    }

    /// Saves the last reading position for `path` without storing any document content.
    pub fn save_reading_position(&self, path: &Path, pos: ReadingPosition) -> Result<()> {
        let key = path_to_key(path);
        let now = unix_now_millis();
        self.conn
            .execute(
                "INSERT INTO reading_positions (path, page_index, zoom_percent, rotation_deg, layout_mode, updated_unix)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(path) DO UPDATE SET
                    page_index = excluded.page_index,
                    zoom_percent = excluded.zoom_percent,
                    rotation_deg = excluded.rotation_deg,
                    layout_mode = excluded.layout_mode,
                    updated_unix = excluded.updated_unix",
                params![
                    key,
                    pos.page_index as i64,
                    i64::from(pos.zoom_percent.clamp(25, 400)),
                    i64::from(pos.rotation_deg % 360),
                    i64::from(pos.layout_mode),
                    now
                ],
            )
            .map_err(|err| {
                AppError::new(
                    ErrorCategory::Io,
                    "save_reading_position",
                    "failed to persist reading position",
                )
                .with_source(err)
            })?;
        Ok(())
    }

    /// Loads the previously persisted reading position for `path`, if any.
    pub fn load_reading_position(&self, path: &Path) -> Result<Option<ReadingPosition>> {
        let key = path_to_key(path);
        let mut stmt = self
            .conn
            .prepare(
                "SELECT page_index, zoom_percent, rotation_deg, layout_mode
                 FROM reading_positions WHERE path = ?1",
            )
            .map_err(|err| {
                AppError::new(
                    ErrorCategory::Io,
                    "load_reading_position",
                    "failed to query reading position",
                )
                .with_source(err)
            })?;
        let mut rows = stmt.query(params![key]).map_err(|err| {
            AppError::new(
                ErrorCategory::Io,
                "load_reading_position",
                "failed to read reading position row",
            )
            .with_source(err)
        })?;
        if let Some(row) = rows.next().map_err(|err| {
            AppError::new(
                ErrorCategory::Io,
                "load_reading_position",
                "failed to advance reading position row",
            )
            .with_source(err)
        })? {
            let page_index: i64 = row.get(0).unwrap_or(0);
            let zoom_percent: i64 = row.get(1).unwrap_or(100);
            let rotation_deg: i64 = row.get(2).unwrap_or(0);
            let layout_mode: i64 = row.get(3).unwrap_or(0);
            return Ok(Some(ReadingPosition {
                page_index: page_index.max(0) as usize,
                zoom_percent: zoom_percent.clamp(25, 400) as u16,
                rotation_deg: (rotation_deg.rem_euclid(360)) as u16,
                layout_mode: layout_mode.clamp(0, 10) as u8,
            }));
        }
        Ok(None)
    }

    /// Records that a document was opened, preserving any existing favorite flag.
    pub fn record_open(&self, path: &Path) -> Result<()> {
        let key = path_to_key(path);
        let display_name = display_name_for(path);
        let now = unix_now_millis();
        let next_seq = self.next_seq()?;

        self.conn
            .execute(
                "INSERT INTO history (path, display_name, last_opened_unix, open_seq, is_favorite)
                 VALUES (?1, ?2, ?3, ?4, 0)
                 ON CONFLICT(path) DO UPDATE SET
                    display_name = excluded.display_name,
                    last_opened_unix = excluded.last_opened_unix,
                    open_seq = excluded.open_seq",
                params![key, display_name, now, next_seq],
            )
            .map_err(|err| {
                AppError::new(
                    ErrorCategory::Io,
                    "record_open",
                    "failed to record recent document",
                )
                .with_source(err)
            })?;

        Ok(())
    }

    /// Toggles the favorite flag for `path`, returning the new state.
    pub fn toggle_favorite(&self, path: &Path) -> Result<bool> {
        let key = path_to_key(path);
        let display_name = display_name_for(path);
        let now = unix_now_millis();
        let next_seq = self.next_seq()?;

        let current: bool = self
            .conn
            .query_row(
                "SELECT is_favorite FROM history WHERE path = ?1",
                params![key],
                |row| Ok(row.get::<_, i64>(0)? != 0),
            )
            .unwrap_or(false);
        let next = !current;

        self.conn
            .execute(
                "INSERT INTO history (path, display_name, last_opened_unix, open_seq, is_favorite)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(path) DO UPDATE SET is_favorite = excluded.is_favorite",
                params![key, display_name, now, next_seq, i64::from(next)],
            )
            .map_err(|err| {
                AppError::new(
                    ErrorCategory::Io,
                    "toggle_favorite",
                    "failed to update favorite status",
                )
                .with_source(err)
            })?;

        Ok(next)
    }

    /// Removes a path from history.
    pub fn remove(&self, path: &Path) -> Result<()> {
        let key = path_to_key(path);
        self.conn
            .execute("DELETE FROM history WHERE path = ?1", params![key])
            .map_err(|err| {
                AppError::new(
                    ErrorCategory::Io,
                    "remove_history",
                    "failed to remove history entry",
                )
                .with_source(err)
            })?;
        Ok(())
    }

    /// Clears all non-pinned recent history entries while preserving pinned favorites.
    pub fn clear_recents(&self) -> Result<()> {
        self.conn
            .execute("DELETE FROM history WHERE is_favorite = 0", [])
            .map_err(|err| {
                AppError::new(
                    ErrorCategory::Io,
                    "clear_recents",
                    "failed to clear recent history",
                )
                .with_source(err)
            })?;
        Ok(())
    }

    /// Returns up to `limit` most recently opened documents.
    pub fn list_recent(&self, limit: usize) -> Result<Vec<HistoryEntry>> {
        self.query_entries(
            "SELECT path, display_name, last_opened_unix, is_favorite
             FROM history
             ORDER BY last_opened_unix DESC, open_seq DESC
             LIMIT ?1",
            limit as i64,
        )
    }

    /// Returns all favorited documents ordered by most recent open.
    pub fn list_favorites(&self) -> Result<Vec<HistoryEntry>> {
        self.query_entries(
            "SELECT path, display_name, last_opened_unix, is_favorite
             FROM history
             WHERE is_favorite = 1
             ORDER BY last_opened_unix DESC, open_seq DESC
             LIMIT ?1",
            200,
        )
    }

    fn next_seq(&self) -> Result<i64> {
        self.conn
            .query_row(
                "SELECT COALESCE(MAX(open_seq), 0) + 1 FROM history",
                [],
                |row| row.get(0),
            )
            .map_err(|err| {
                AppError::new(
                    ErrorCategory::Io,
                    "history_next_seq",
                    "failed to compute next history sequence",
                )
                .with_source(err)
            })
    }

    fn query_entries(&self, sql: &str, limit: i64) -> Result<Vec<HistoryEntry>> {
        let mut stmt = self.conn.prepare(sql).map_err(|err| {
            AppError::new(
                ErrorCategory::Io,
                "query_history",
                "failed to prepare history query",
            )
            .with_source(err)
        })?;

        let rows = stmt
            .query_map(params![limit], |row| {
                let raw_path: String = row.get(0)?;
                let path = PathBuf::from(raw_path);
                let exists = path.exists();
                Ok(HistoryEntry {
                    path,
                    display_name: row.get(1)?,
                    last_opened_unix: row.get(2)?,
                    is_favorite: row.get::<_, i64>(3)? != 0,
                    exists,
                })
            })
            .map_err(|err| {
                AppError::new(
                    ErrorCategory::Io,
                    "query_history",
                    "failed to execute history query",
                )
                .with_source(err)
            })?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|err| {
                AppError::new(
                    ErrorCategory::Io,
                    "query_history",
                    "failed to decode history row",
                )
                .with_source(err)
            })?);
        }
        Ok(out)
    }
}

fn path_to_key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn display_name_for(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| "Untitled".to_owned())
}

fn unix_now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_recents_and_preserves_favorite_flag() {
        let store = HistoryStore::open_in_memory().expect("in-memory store");
        let a = Path::new("/tmp/omniview-missing-a.pdf");
        let b = Path::new("/tmp/omniview-missing-b.md");

        store.record_open(a).expect("record a");
        assert!(store.toggle_favorite(a).expect("fav a"));
        store.record_open(b).expect("record b");
        store.record_open(a).expect("reopen a");

        let recents = store.list_recent(10).expect("recents");
        assert_eq!(recents.len(), 2);
        assert_eq!(recents[0].display_name, "omniview-missing-a.pdf");
        assert!(recents[0].is_favorite);
        assert!(!recents[0].exists);

        let favs = store.list_favorites().expect("favs");
        assert_eq!(favs.len(), 1);
        assert_eq!(favs[0].path, a);

        assert!(!store.toggle_favorite(a).expect("unfav a"));
        assert!(store.list_favorites().expect("favs empty").is_empty());

        store.remove(b).expect("remove b");
        assert_eq!(store.list_recent(10).expect("recents after rm").len(), 1);
    }

    #[test]
    fn persists_and_restores_reading_position() {
        let store = HistoryStore::open_in_memory().expect("in-memory sqlite");
        let path = Path::new("/tmp/omniview-report.pdf");
        assert_eq!(store.load_reading_position(path).expect("load empty"), None);

        let pos = ReadingPosition {
            page_index: 4,
            zoom_percent: 135,
            rotation_deg: 90,
            layout_mode: 2,
        };
        store.save_reading_position(path, pos).expect("save");
        assert_eq!(store.load_reading_position(path).expect("load"), Some(pos));

        let updated = ReadingPosition {
            page_index: 7,
            zoom_percent: 150,
            rotation_deg: 0,
            layout_mode: 1,
        };
        store
            .save_reading_position(path, updated)
            .expect("overwrite");
        assert_eq!(
            store.load_reading_position(path).expect("load updated"),
            Some(updated)
        );
    }
}
