//! Versioned, atomic session snapshot persistence.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use omniview_core::{AppError, ErrorCategory, Result};
use serde::{Deserialize, Serialize};

/// Current session JSON schema version.
pub const SESSION_SCHEMA_VERSION: u32 = 1;

/// Persisted state for a single open workspace tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionTab {
    pub title: String,
    pub path: PathBuf,
    #[serde(default)]
    pub group: Option<String>,
}

/// Persisted desktop workspace state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub schema_version: u32,
    pub tabs: Vec<SessionTab>,
    pub active_tab_index: Option<usize>,
    pub sidebar_open: bool,
    pub dark_theme: bool,
}

impl Default for SessionSnapshot {
    fn default() -> Self {
        Self {
            schema_version: SESSION_SCHEMA_VERSION,
            tabs: Vec::new(),
            active_tab_index: None,
            sidebar_open: true,
            dark_theme: true,
        }
    }
}

/// Atomically writes a session snapshot via temp file + sync + rename.
pub fn save_session_atomic(path: &Path, snapshot: &SessionSnapshot) -> Result<()> {
    let parent = path.parent().ok_or_else(|| {
        AppError::new(
            ErrorCategory::Io,
            "save_session",
            "session file path has no parent directory",
        )
    })?;

    fs::create_dir_all(parent).map_err(|err| {
        AppError::new(
            ErrorCategory::Io,
            "save_session",
            "failed to create session directory",
        )
        .with_source(err)
    })?;

    let payload = serde_json::to_vec_pretty(snapshot).map_err(|err| {
        AppError::new(
            ErrorCategory::Internal,
            "save_session",
            "failed to serialize session snapshot",
        )
        .with_source(err)
    })?;

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let temp_name = format!(
        ".{}.tmp-{pid}-{stamp}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("session.json")
    );
    let temp_path = parent.join(temp_name);

    let write_result = (|| -> std::io::Result<()> {
        let mut file = File::create(&temp_path)?;
        file.write_all(&payload)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = fs::remove_file(&temp_path);
        return Err(AppError::new(
            ErrorCategory::Io,
            "save_session",
            "failed to write temporary session file",
        )
        .with_source(err));
    }

    if let Err(err) = fs::rename(&temp_path, path) {
        let _ = fs::remove_file(&temp_path);
        return Err(AppError::new(
            ErrorCategory::Io,
            "save_session",
            "failed to commit session file atomically",
        )
        .with_source(err));
    }

    Ok(())
}

/// Loads a session snapshot if the file exists.
///
/// Returns `Ok(None)` when no session file exists yet.
pub fn load_session(path: &Path) -> Result<Option<SessionSnapshot>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(AppError::new(
                ErrorCategory::Io,
                "load_session",
                "failed to read session file",
            )
            .with_source(err));
        }
    };

    let snapshot: SessionSnapshot = serde_json::from_slice(&bytes).map_err(|err| {
        AppError::new(
            ErrorCategory::MalformedDocument,
            "load_session",
            "session file is corrupted or unreadable",
        )
        .with_next_step("A fresh workspace will be opened; the old session file can be removed.")
        .with_source(err)
    })?;

    if snapshot.schema_version != SESSION_SCHEMA_VERSION {
        return Err(AppError::new(
            ErrorCategory::UnsupportedFormat,
            "load_session",
            format!(
                "unsupported session schema version {}",
                snapshot.schema_version
            ),
        )
        .with_next_step("A fresh workspace will be opened."));
    }

    Ok(Some(snapshot))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_temp_dir(label: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        std::env::temp_dir().join(format!("omniview-session-{label}-{stamp}"))
    }

    #[test]
    fn saves_and_loads_session_atomically() {
        let dir = unique_temp_dir("roundtrip");
        let path = dir.join("session.json");
        let snapshot = SessionSnapshot {
            schema_version: SESSION_SCHEMA_VERSION,
            tabs: vec![
                SessionTab {
                    title: "notes.md".into(),
                    path: PathBuf::from("/tmp/notes.md"),
                    group: Some("Reading".into()),
                },
                SessionTab {
                    title: "spec.pdf".into(),
                    path: PathBuf::from("/tmp/spec.pdf"),
                    group: None,
                },
            ],
            active_tab_index: Some(1),
            sidebar_open: false,
            dark_theme: true,
        };

        save_session_atomic(&path, &snapshot).expect("save session");
        let loaded = load_session(&path).expect("load session").expect("present");
        assert_eq!(loaded, snapshot);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_session_returns_none() {
        let dir = unique_temp_dir("missing");
        let path = dir.join("does-not-exist.json");
        assert!(load_session(&path).expect("load").is_none());
    }

    #[test]
    fn corrupt_session_returns_typed_error() {
        let dir = unique_temp_dir("corrupt");
        fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("session.json");
        fs::write(&path, b"{not valid json").expect("write");

        let err = load_session(&path).expect_err("must reject corrupt json");
        assert_eq!(err.category(), ErrorCategory::MalformedDocument);

        let _ = fs::remove_dir_all(&dir);
    }
}
