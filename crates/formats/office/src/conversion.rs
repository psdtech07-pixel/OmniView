//! Headless Office Original-view conversion and cache coordination.
//!
//! Invokes the isolated helper binaries built separately under `tools/`:
//! - `wordcraft-bridge` — renders `DOCX` and `ODT` documents into cached PDFs.
//! - `deckcraft-bridge` — renders `PPTX` presentations into cached PDFs (`ODP` is not yet
//!   supported upstream and stays on OmniView's built-in slide viewer).
//!
//! Output PDFs open inside OmniView's existing PDFium viewer. Keeping these helpers out-of-process
//! provides crash/memory isolation and keeps their `krilla` patches out of OmniView's workspace
//! lockfile.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use omniview_core::{AppError, ErrorCategory};

/// Upper cache budget for rendered WordCraft PDFs (128 MiB).
pub const MAX_CACHE_BYTES: u64 = 128 * 1024 * 1024;
/// Upper file count kept inside the WordCraft cache directory.
pub const MAX_CACHE_FILES: usize = 64;

/// Typed errors emitted by the WordCraft DOCX-to-PDF conversion bridge.
#[derive(Debug, Clone, thiserror::Error)]
pub enum WordcraftError {
    #[error(
        "WordCraft renderer helper (wordcraft-bridge) was not found. Build tools/wordcraft-bridge with --release or set OMNIVIEW_WORDCRAFT_BRIDGE."
    )]
    BridgeNotFound,
    #[error("Failed to access DOCX or cache file: {0}")]
    Io(String),
    #[error("WordCraft failed to render DOCX: {0}")]
    ConversionFailed(String),
}

impl WordcraftError {
    pub fn into_app_error(self) -> AppError {
        let category = match self {
            Self::BridgeNotFound => ErrorCategory::UnsupportedFormat,
            Self::Io(_) => ErrorCategory::Io,
            Self::ConversionFailed(_) => ErrorCategory::MalformedDocument,
        };
        AppError::new(category, "wordcraft_docx", self.to_string())
    }
}

/// Result of converting (or loading from cache) a DOCX file into a PDF.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordcraftPdf {
    pub pdf_path: PathBuf,
    pub cache_hit: bool,
}

/// Locates the `deckcraft-bridge` helper binary for PPTX Original view.
///
/// Search order:
/// 1. `OMNIVIEW_DECKCRAFT_BRIDGE` environment variable.
/// 2. Sibling binary next to the current executable (packaged builds).
/// 3. `tools/deckcraft-bridge/target/release/deckcraft-bridge` relative to workspace/exe root.
pub fn find_deckcraft_binary() -> Option<PathBuf> {
    find_helper_binary("OMNIVIEW_DECKCRAFT_BRIDGE", "deckcraft-bridge")
}

/// Locates the `wordcraft-bridge` helper binary.
///
/// Search order:
/// 1. `OMNIVIEW_WORDCRAFT_BRIDGE` environment variable.
/// 2. Sibling binary next to the current executable (packaged builds).
/// 3. `tools/wordcraft-bridge/target/release/wordcraft-bridge` relative to workspace/exe root.
pub fn find_bridge_binary() -> Option<PathBuf> {
    find_helper_binary("OMNIVIEW_WORDCRAFT_BRIDGE", "wordcraft-bridge")
}

fn find_helper_binary(env_var: &str, base_name: &str) -> Option<PathBuf> {
    let exe_name = if cfg!(windows) {
        format!("{base_name}.exe")
    } else {
        base_name.to_owned()
    };

    if let Some(override_path) = std::env::var_os(env_var) {
        let path = PathBuf::from(override_path);
        if path.is_file() {
            return Some(path);
        }
    }

    let rel_dir = format!("tools/{base_name}/target/release");
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(&exe_name));
        }
        // target/debug/omniview -> repo root
        if let Some(root) = exe.parent().and_then(Path::parent).and_then(Path::parent) {
            candidates.push(root.join(&rel_dir).join(&exe_name));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join(&rel_dir).join(&exe_name));
    }

    candidates.into_iter().find(|p| p.is_file())
}

/// Returns a deterministic prefix for rendered cache files (`docx-`, `odt-`, or `pptx-`).
fn cache_prefix(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("odt") => "odt",
        Some("pptx" | "pptm") => "pptx",
        _ => "docx",
    }
}

/// Computes a deterministic cache key from the source file's canonical path, byte length,
/// and last-modified timestamp so any change on disk automatically invalidates the cache.
pub fn cache_key_for_file(doc_path: &Path) -> Result<String, WordcraftError> {
    let canonical = fs::canonicalize(doc_path).unwrap_or_else(|_| doc_path.to_path_buf());
    let meta = fs::metadata(&canonical).map_err(|e| WordcraftError::Io(e.to_string()))?;
    let len = meta.len();
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);

    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let feed = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x0100_0000_01b3);
        }
    };
    feed(&mut hash, canonical.to_string_lossy().as_bytes());
    feed(&mut hash, &[0]);
    feed(&mut hash, &len.to_le_bytes());
    feed(&mut hash, &mtime_nanos.to_le_bytes());
    let prefix = cache_prefix(&canonical);
    Ok(format!("{prefix}-{hash:016x}.pdf"))
}

/// Returns a cached DeckCraft PDF for a `.pptx` presentation, reusing the same
/// atomic write, validation, and bounded pruning pipeline as WordCraft.
pub fn convert_pptx_cached(
    pptx_path: &Path,
    cache_dir: &Path,
    bridge_path: Option<&Path>,
) -> Result<WordcraftPdf, WordcraftError> {
    let resolved = match bridge_path {
        Some(p) => Some(p.to_path_buf()),
        None => Some(find_deckcraft_binary().ok_or_else(|| {
            WordcraftError::ConversionFailed(
                "DeckCraft renderer helper (deckcraft-bridge) was not found. Build tools/deckcraft-bridge with --release or set OMNIVIEW_DECKCRAFT_BRIDGE."
                    .to_owned(),
            )
        })?),
    };
    convert_docx_cached(pptx_path, cache_dir, resolved.as_deref())
}

/// Returns a cached WordCraft PDF for `docx_path`, converting via `bridge_path` only when
/// no up-to-date cached output exists.
///
/// The returned PDF remains on disk in `cache_dir` for the lifetime of any viewer tab.
pub fn convert_docx_cached(
    docx_path: &Path,
    cache_dir: &Path,
    bridge_path: Option<&Path>,
) -> Result<WordcraftPdf, WordcraftError> {
    fs::create_dir_all(cache_dir).map_err(|e| WordcraftError::Io(e.to_string()))?;
    let key = cache_key_for_file(docx_path)?;
    let target_pdf = cache_dir.join(key);

    if is_valid_cached_pdf(&target_pdf) {
        return Ok(WordcraftPdf {
            pdf_path: target_pdf,
            cache_hit: true,
        });
    }

    let resolved_bridge = match bridge_path {
        Some(p) if p.is_file() => p.to_path_buf(),
        Some(_) => return Err(WordcraftError::BridgeNotFound),
        None => find_bridge_binary().ok_or(WordcraftError::BridgeNotFound)?,
    };

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_pdf = cache_dir.join(format!(".pending-{}-{nonce}.pdf", std::process::id()));

    let mut cmd = Command::new(&resolved_bridge);
    cmd.arg(docx_path).arg(&tmp_pdf);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = cmd
        .output()
        .map_err(|e| WordcraftError::ConversionFailed(format!("failed to start helper: {e}")))?;

    if !output.status.success() {
        let _ = fs::remove_file(&tmp_pdf);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        return Err(WordcraftError::ConversionFailed(if detail.is_empty() {
            format!("helper exited with status {}", output.status)
        } else {
            detail.to_owned()
        }));
    }

    if !is_valid_cached_pdf(&tmp_pdf) {
        let _ = fs::remove_file(&tmp_pdf);
        return Err(WordcraftError::ConversionFailed(
            "helper returned success without producing a valid PDF".to_owned(),
        ));
    }

    if let Err(e) = fs::rename(&tmp_pdf, &target_pdf) {
        let _ = fs::remove_file(&tmp_pdf);
        // On Windows rename cannot replace an existing file created concurrently.
        if !is_valid_cached_pdf(&target_pdf) {
            return Err(WordcraftError::Io(format!("failed to finalize PDF: {e}")));
        }
    }

    prune_cache(cache_dir, Some(&target_pdf));
    Ok(WordcraftPdf {
        pdf_path: target_pdf,
        cache_hit: false,
    })
}

fn is_valid_cached_pdf(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if meta.len() < 8 {
        return false;
    }
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 5];
    std::io::Read::read_exact(&mut file, &mut magic).is_ok() && &magic == b"%PDF-"
}

/// Removes stale `.pending-*` temp files and evicts oldest cached PDFs beyond budget,
/// never deleting `protect`.
pub fn prune_cache(cache_dir: &Path, protect: Option<&Path>) {
    let Ok(entries) = fs::read_dir(cache_dir) else {
        return;
    };
    let now = SystemTime::now();
    let mut cached: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    let mut total_bytes: u64 = 0;

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let modified = meta.modified().unwrap_or(UNIX_EPOCH);

        if name_str.starts_with(".pending-") || name_str.contains(".tmp-") {
            let age = now.duration_since(modified).unwrap_or_default();
            if age.as_secs() > 300 {
                let _ = fs::remove_file(&path);
            }
            continue;
        }

        if name_str.ends_with(".pdf") {
            let size = meta.len();
            total_bytes = total_bytes.saturating_add(size);
            cached.push((path, size, modified));
        }
    }

    if cached.len() <= MAX_CACHE_FILES && total_bytes <= MAX_CACHE_BYTES {
        return;
    }

    cached.sort_by_key(|(_, _, mtime)| *mtime);
    let mut remaining_files = cached.len();
    for (path, size, _) in cached {
        if remaining_files <= MAX_CACHE_FILES && total_bytes <= MAX_CACHE_BYTES {
            break;
        }
        if protect.is_some_and(|p| p == path.as_path()) {
            continue;
        }
        if fs::remove_file(&path).is_ok() {
            remaining_files = remaining_files.saturating_sub(1);
            total_bytes = total_bytes.saturating_sub(size);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("omniview-wc-test-{tag}-{nonce}"));
        fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    #[test]
    fn cache_key_changes_when_source_changes() {
        let dir = temp_test_dir("key");
        let docx = dir.join("sample.docx");
        fs::write(&docx, b"version-1").expect("write v1");
        let k1 = cache_key_for_file(&docx).expect("key 1");

        // Different size guarantees a distinct cache key even within same clock tick.
        fs::write(&docx, b"version-2-longer").expect("write v2");
        let k2 = cache_key_for_file(&docx).expect("key 2");

        assert_ne!(k1, k2);
        assert!(k1.starts_with("docx-") && k1.ends_with(".pdf"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_bridge_returns_typed_error() {
        let dir = temp_test_dir("missing-bridge");
        let docx = dir.join("sample.docx");
        let cache = dir.join("cache");
        fs::write(&docx, b"dummy").expect("write docx");

        let err = convert_docx_cached(&docx, &cache, Some(&dir.join("nonexistent-bridge")))
            .expect_err("must fail when bridge missing");
        assert!(matches!(err, WordcraftError::BridgeNotFound));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reuses_valid_cached_pdf_without_invoking_bridge() {
        let dir = temp_test_dir("cache-hit");
        let docx = dir.join("sample.docx");
        let cache = dir.join("cache");
        fs::create_dir_all(&cache).expect("create cache");
        fs::write(&docx, b"docx-bytes").expect("write docx");

        let key = cache_key_for_file(&docx).expect("key");
        let cached_pdf = cache.join(&key);
        fs::write(&cached_pdf, b"%PDF-1.7\n%%EOF\n").expect("write fake cached pdf");

        // Bridge does not exist — cache hit must succeed without calling it.
        let res = convert_docx_cached(&docx, &cache, Some(&dir.join("missing")))
            .expect("cache hit must succeed");
        assert!(res.cache_hit);
        assert_eq!(res.pdf_path, cached_pdf);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn odt_cache_key_uses_odt_prefix_and_invalidates_on_change() {
        let dir = temp_test_dir("odt-key");
        let odt = dir.join("sample.odt");
        fs::write(&odt, b"odt-v1").expect("write v1");
        let k1 = cache_key_for_file(&odt).expect("key 1");
        fs::write(&odt, b"odt-v2-longer").expect("write v2");
        let k2 = cache_key_for_file(&odt).expect("key 2");

        assert!(k1.starts_with("odt-") && k1.ends_with(".pdf"));
        assert_ne!(k1, k2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pptx_cache_key_uses_pptx_prefix_and_invalidates_on_change() {
        let dir = temp_test_dir("pptx-key");
        let pptx = dir.join("deck.pptx");
        fs::write(&pptx, b"pptx-v1").expect("write v1");
        let k1 = cache_key_for_file(&pptx).expect("key 1");
        fs::write(&pptx, b"pptx-v2-longer").expect("write v2");
        let k2 = cache_key_for_file(&pptx).expect("key 2");

        assert!(k1.starts_with("pptx-") && k1.ends_with(".pdf"));
        assert_ne!(k1, k2);
        let _ = fs::remove_dir_all(&dir);
    }
}
