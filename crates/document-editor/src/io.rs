//! Atomic file save, modification-time tracking, and crash-recovery snapshots.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use omniview_core::{AppError, ErrorCategory, Result};

/// Writes `bytes` atomically to `path` via a sibling temp file, `sync_all`, and rename.
pub fn save_file_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or_else(|| {
        AppError::new(
            ErrorCategory::Io,
            "save_file_atomic",
            "target path has no parent directory",
        )
    })?;
    fs::create_dir_all(parent).map_err(|err| {
        AppError::new(
            ErrorCategory::Io,
            "save_file_atomic",
            "failed to create destination directory",
        )
        .with_source(err)
    })?;

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("document");
    let temp = parent.join(format!(".{name}.omniview-tmp-{pid}-{stamp}"));

    let write_res = (|| -> std::io::Result<()> {
        let mut f = File::create(&temp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&temp);
        return Err(AppError::new(
            ErrorCategory::Io,
            "save_file_atomic",
            "failed to write temporary file",
        )
        .with_source(err));
    }

    if let Err(err) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(AppError::new(
            ErrorCategory::Io,
            "save_file_atomic",
            "failed to atomically replace target file",
        )
        .with_source(err));
    }

    Ok(())
}

/// Reads the file's last-modified timestamp when accessible.
pub fn file_modified_time(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

fn recovery_path(recovery_dir: &Path, doc_key: &str) -> PathBuf {
    let safe_key: String = doc_key
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    recovery_dir.join(format!("{safe_key}.recovery"))
}

/// Stores an atomic crash-recovery draft snapshot for `doc_key`.
pub fn save_recovery_snapshot(recovery_dir: &Path, doc_key: &str, text: &str) -> Result<()> {
    let target = recovery_path(recovery_dir, doc_key);
    save_file_atomic(&target, text.as_bytes())
}

/// Loads a recovery snapshot if present.
pub fn load_recovery_snapshot(recovery_dir: &Path, doc_key: &str) -> Result<Option<String>> {
    let target = recovery_path(recovery_dir, doc_key);
    match fs::read_to_string(&target) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(AppError::new(
            ErrorCategory::Io,
            "load_recovery",
            "failed to read recovery snapshot",
        )
        .with_source(err)),
    }
}

/// Removes any recovery snapshot for `doc_key`.
pub fn clear_recovery_snapshot(recovery_dir: &Path, doc_key: &str) {
    let _ = fs::remove_file(recovery_path(recovery_dir, doc_key));
}
