//! Platform-independent document source abstraction for OmniView.
//!
//! Format modules operate on [`DocumentSource`] rather than assuming POSIX paths,
//! preserving compatibility with future Android SAF content URIs and macOS sandboxing.

use std::fmt;
use std::fs::File;
use std::io::{Cursor, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use omniview_core::{AppError, ErrorCategory, Result};

/// A seekable byte stream returned by a [`DocumentSource`].
pub trait ReadSeek: Read + Seek + Send {}

impl<T: Read + Seek + Send> ReadSeek for T {}

/// Abstraction over a readable document (local file, memory buffer, or future SAF URI).
pub trait DocumentSource: Send + Sync + fmt::Debug {
    /// Stable opaque identifier suitable for cache keys and session matching.
    fn source_id(&self) -> &str;

    /// User-facing filename or label.
    fn display_name(&self) -> &str;

    /// Optional lowercase file extension hint (never trusted alone for format detection).
    fn extension_hint(&self) -> Option<&str>;

    /// Known total byte length, if available without reading the whole stream.
    fn byte_len(&self) -> Option<u64>;

    /// Returns `true` if the underlying source is read-only.
    fn is_read_only(&self) -> bool {
        true
    }

    /// Opens a fresh independent reader over the document contents.
    fn open_read(&self) -> Result<Box<dyn ReadSeek>>;

    /// Optional desktop filesystem path fast path (e.g., for relative local asset resolution).
    ///
    /// Format modules must remain functional or return a clear error when `None`.
    fn local_path(&self) -> Option<&Path> {
        None
    }
}

/// Desktop filesystem-backed [`DocumentSource`].
#[derive(Debug, Clone)]
pub struct LocalFileSource {
    path: PathBuf,
    id: String,
    display_name: String,
    extension_hint: Option<String>,
    read_only: bool,
}

impl LocalFileSource {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let id = format!("file:{}", path.to_string_lossy());
        let display_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| "Untitled".to_owned());
        let extension_hint = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase());

        Self {
            path,
            id,
            display_name,
            extension_hint,
            read_only: true,
        }
    }
}

impl DocumentSource for LocalFileSource {
    fn source_id(&self) -> &str {
        &self.id
    }

    fn display_name(&self) -> &str {
        &self.display_name
    }

    fn extension_hint(&self) -> Option<&str> {
        self.extension_hint.as_deref()
    }

    fn byte_len(&self) -> Option<u64> {
        std::fs::metadata(&self.path).ok().map(|m| m.len())
    }

    fn is_read_only(&self) -> bool {
        self.read_only
    }

    fn open_read(&self) -> Result<Box<dyn ReadSeek>> {
        let file = File::open(&self.path).map_err(|err| {
            let category = if err.kind() == std::io::ErrorKind::PermissionDenied {
                ErrorCategory::Permission
            } else {
                ErrorCategory::Io
            };
            AppError::new(
                category,
                "open_source",
                "failed to open document for reading",
            )
            .with_next_step("Verify the file still exists and is readable.")
            .with_source(err)
        })?;
        Ok(Box::new(file))
    }

    fn local_path(&self) -> Option<&Path> {
        Some(&self.path)
    }
}

/// Memory-backed [`DocumentSource`] useful for tests, fixtures, and future stream sources.
#[derive(Debug, Clone)]
pub struct MemorySource {
    id: String,
    display_name: String,
    extension_hint: Option<String>,
    bytes: Arc<[u8]>,
}

impl MemorySource {
    pub fn new(display_name: impl Into<String>, bytes: impl Into<Arc<[u8]>>) -> Self {
        let display_name = display_name.into();
        let extension_hint = Path::new(&display_name)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase());
        let id = format!("mem:{display_name}");

        Self {
            id,
            display_name,
            extension_hint,
            bytes: bytes.into(),
        }
    }
}

impl DocumentSource for MemorySource {
    fn source_id(&self) -> &str {
        &self.id
    }

    fn display_name(&self) -> &str {
        &self.display_name
    }

    fn extension_hint(&self) -> Option<&str> {
        self.extension_hint.as_deref()
    }

    fn byte_len(&self) -> Option<u64> {
        Some(self.bytes.len() as u64)
    }

    fn open_read(&self) -> Result<Box<dyn ReadSeek>> {
        Ok(Box::new(Cursor::new(Arc::clone(&self.bytes))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, SeekFrom};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn memory_source_reads_and_seeks() {
        let src = MemorySource::new("sample.MD", b"# Hello".to_vec());
        assert_eq!(src.display_name(), "sample.MD");
        assert_eq!(src.extension_hint(), Some("md"));
        assert_eq!(src.byte_len(), Some(7));
        assert!(src.local_path().is_none());

        let mut reader = src.open_read().expect("open memory");
        reader.seek(SeekFrom::Start(2)).expect("seek");
        let mut rest = String::new();
        reader.read_to_string(&mut rest).expect("read");
        assert_eq!(rest, "Hello");
    }

    #[test]
    fn local_file_source_reads_and_reports_missing_file_error() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("omniview-src-{stamp}.txt"));
        std::fs::write(&path, b"omniview").expect("write");

        let src = LocalFileSource::new(&path);
        assert_eq!(src.extension_hint(), Some("txt"));
        assert_eq!(src.byte_len(), Some(8));
        assert_eq!(src.local_path(), Some(path.as_path()));

        let mut out = String::new();
        src.open_read()
            .expect("open")
            .read_to_string(&mut out)
            .expect("read");
        assert_eq!(out, "omniview");

        std::fs::remove_file(&path).expect("cleanup");
        let err = match src.open_read() {
            Err(err) => err,
            Ok(_) => panic!("missing must fail"),
        };
        assert_eq!(err.category(), ErrorCategory::Io);
    }
}
