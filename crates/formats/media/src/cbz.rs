//! Minimal, pure-safe-Rust CBZ (ZIP) archive reader enforcing `omniview-document-security` limits.
//!
//! Supports `STORE` (method 0) and `DEFLATE` (method 8) via `flate2` (`rust_backend`).
//! Always reads the central directory (end-of-central-directory record), validates every entry
//! path against Zip Slip traversal, enforces entry count / size / compression-ratio limits, and
//! decodes individual pages lazily without extracting the whole archive into memory.

use std::io::Read;

use flate2::read::DeflateDecoder;
use omniview_document_security::{
    SecurityLimits, validate_archive_entry_path, validate_decompression_limits,
};

const EOCD_SIG: u32 = 0x0605_4b50;
const CD_SIG: u32 = 0x0201_4b50;
const LFH_SIG: u32 = 0x0403_4b50;

/// Metadata for a single validated image page inside a CBZ archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CbzEntry {
    pub name: String,
    pub compression_method: u16,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub local_header_offset: u64,
}

/// Errors produced when inspecting or reading a CBZ/CBR comic archive.
#[derive(Debug, thiserror::Error)]
pub enum ComicError {
    #[error("CBR (RAR) archives are not natively supported offline; convert to CBZ to view")]
    UnsupportedRar,
    #[error("invalid or corrupt CBZ archive: {0}")]
    InvalidArchive(String),
    #[error("security limit rejected CBZ archive: {0}")]
    SecurityLimit(String),
    #[error("unsupported ZIP compression method {0}")]
    UnsupportedMethod(u16),
    #[error("archive page index {0} out of range")]
    PageOutOfRange(usize),
    #[error("failed to decompress CBZ page: {0}")]
    Decompress(String),
}

/// Checks whether raw bytes begin with a known RAR archive signature.
pub fn is_rar_magic(bytes: &[u8]) -> bool {
    bytes.starts_with(b"Rar!\x1a\x07")
}

/// Parses and validates the central directory of a CBZ byte buffer, returning image entries
/// sorted in natural alphanumeric reading order (`page_2.jpg` before `page_10.jpg`).
pub fn index_cbz_images(
    bytes: &[u8],
    limits: &SecurityLimits,
) -> Result<Vec<CbzEntry>, ComicError> {
    if is_rar_magic(bytes) {
        return Err(ComicError::UnsupportedRar);
    }
    let eocd_pos = find_eocd(bytes)
        .ok_or_else(|| ComicError::InvalidArchive("end-of-central-directory not found".into()))?;
    if eocd_pos + 22 > bytes.len() {
        return Err(ComicError::InvalidArchive("truncated EOCD record".into()));
    }

    let entry_count = read_u16_le(bytes, eocd_pos + 10) as usize;
    let cd_size = read_u32_le(bytes, eocd_pos + 12) as usize;
    let cd_offset = read_u32_le(bytes, eocd_pos + 16) as usize;

    if entry_count > limits.max_archive_entries {
        return Err(ComicError::SecurityLimit(
            "archive exceeds maximum entry count".into(),
        ));
    }
    let cd_end = cd_offset
        .checked_add(cd_size)
        .filter(|&end| end <= bytes.len())
        .ok_or_else(|| ComicError::InvalidArchive("central directory out of bounds".into()))?;

    let mut pos = cd_offset;
    let mut total_unpacked = 0u64;
    let mut images = Vec::new();

    for _ in 0..entry_count {
        if pos + 46 > cd_end {
            return Err(ComicError::InvalidArchive(
                "truncated central directory header".into(),
            ));
        }
        if read_u32_le(bytes, pos) != CD_SIG {
            return Err(ComicError::InvalidArchive(
                "bad central directory signature".into(),
            ));
        }
        let method = read_u16_le(bytes, pos + 10);
        let compressed_size = read_u32_le(bytes, pos + 20) as u64;
        let uncompressed_size = read_u32_le(bytes, pos + 24) as u64;
        let name_len = read_u16_le(bytes, pos + 28) as usize;
        let extra_len = read_u16_le(bytes, pos + 30) as usize;
        let comment_len = read_u16_le(bytes, pos + 32) as usize;
        let local_header_offset = read_u32_le(bytes, pos + 42) as u64;

        let name_start = pos + 46;
        let next_pos = name_start
            .checked_add(name_len)
            .and_then(|v| v.checked_add(extra_len))
            .and_then(|v| v.checked_add(comment_len))
            .filter(|&end| end <= cd_end)
            .ok_or_else(|| {
                ComicError::InvalidArchive("central directory entry overflows bounds".into())
            })?;

        let name_bytes = &bytes[name_start..name_start + name_len];
        let name = std::str::from_utf8(name_bytes)
            .map_err(|_| ComicError::InvalidArchive("non-UTF-8 entry name".into()))?
            .to_owned();

        // Always enforce Zip Slip path validation even for non-image entries.
        validate_archive_entry_path(&name)
            .map_err(|e| ComicError::SecurityLimit(e.message().to_owned()))?;

        if !name.ends_with('/') {
            total_unpacked = total_unpacked.saturating_add(uncompressed_size);
            validate_decompression_limits(
                limits,
                entry_count,
                compressed_size,
                uncompressed_size,
                total_unpacked,
                1,
            )
            .map_err(|e| ComicError::SecurityLimit(e.message().to_owned()))?;

            if is_supported_comic_image_name(&name) {
                images.push(CbzEntry {
                    name,
                    compression_method: method,
                    compressed_size,
                    uncompressed_size,
                    local_header_offset,
                });
            }
        }

        pos = next_pos;
    }

    images.sort_by(|a, b| natural_cmp(&a.name, &b.name));
    Ok(images)
}

/// Lazily reads and decompresses a single CBZ page entry with strict size caps.
pub fn extract_cbz_entry(
    bytes: &[u8],
    entry: &CbzEntry,
    limits: &SecurityLimits,
) -> Result<Vec<u8>, ComicError> {
    let offset = entry.local_header_offset as usize;
    if offset + 30 > bytes.len() {
        return Err(ComicError::InvalidArchive("truncated local header".into()));
    }
    if read_u32_le(bytes, offset) != LFH_SIG {
        return Err(ComicError::InvalidArchive(
            "bad local file header signature".into(),
        ));
    }
    let name_len = read_u16_le(bytes, offset + 26) as usize;
    let extra_len = read_u16_le(bytes, offset + 28) as usize;
    let data_start = offset
        .checked_add(30)
        .and_then(|v| v.checked_add(name_len))
        .and_then(|v| v.checked_add(extra_len))
        .ok_or_else(|| ComicError::InvalidArchive("local header offset overflow".into()))?;
    let data_end = data_start
        .checked_add(entry.compressed_size as usize)
        .filter(|&end| end <= bytes.len())
        .ok_or_else(|| ComicError::InvalidArchive("compressed entry out of bounds".into()))?;

    let payload = &bytes[data_start..data_end];
    let max_out = limits
        .max_archive_entry_bytes
        .min(entry.uncompressed_size.max(1));

    match entry.compression_method {
        0 => {
            if payload.len() as u64 > limits.max_archive_entry_bytes {
                return Err(ComicError::SecurityLimit(
                    "stored entry exceeds size limit".into(),
                ));
            }
            Ok(payload.to_vec())
        }
        8 => {
            let mut decoder = DeflateDecoder::new(payload);
            let mut out = Vec::with_capacity(max_out.min(4 * 1024 * 1024) as usize);
            let cap = limits.max_archive_entry_bytes.saturating_add(1);
            decoder
                .by_ref()
                .take(cap)
                .read_to_end(&mut out)
                .map_err(|e| ComicError::Decompress(e.to_string()))?;
            if out.len() as u64 > limits.max_archive_entry_bytes {
                return Err(ComicError::SecurityLimit(
                    "decompressed entry exceeded size limit".into(),
                ));
            }
            // Re-check actual compression ratio against real inflated byte count.
            validate_decompression_limits(
                limits,
                1,
                entry.compressed_size,
                out.len() as u64,
                out.len() as u64,
                1,
            )
            .map_err(|e| ComicError::SecurityLimit(e.message().to_owned()))?;
            Ok(out)
        }
        other => Err(ComicError::UnsupportedMethod(other)),
    }
}

fn find_eocd(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 22 {
        return None;
    }
    let min_start = bytes.len().saturating_sub(22 + 65_535);
    let mut pos = bytes.len() - 22;
    loop {
        if read_u32_le(bytes, pos) == EOCD_SIG {
            return Some(pos);
        }
        if pos == min_start {
            break;
        }
        pos -= 1;
    }
    None
}

fn read_u16_le(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn read_u32_le(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

/// Skips macOS `__MACOSX/` metadata junk and accepts raster comic page extensions.
pub fn is_supported_comic_image_name(name: &str) -> bool {
    if name.starts_with("__MACOSX/") {
        return false;
    }
    let Some(base) = name.rsplit(['/', '\\']).next() else {
        return false;
    };
    if base.starts_with('.') {
        return false;
    }
    let lower = base.to_ascii_lowercase();
    lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".webp")
        || lower.ends_with(".gif")
        || lower.ends_with(".bmp")
        || lower.ends_with(".tif")
        || lower.ends_with(".tiff")
}

/// Natural alphanumeric comparator so `page_2.png` sorts before `page_10.png`.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ia = a.chars().peekable();
    let mut ib = b.chars().peekable();

    loop {
        match (ia.peek().copied(), ib.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(ca), Some(cb)) if ca.is_ascii_digit() && cb.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = ia.peek().copied() {
                    if c.is_ascii_digit() {
                        na.push(c);
                        ia.next();
                    } else {
                        break;
                    }
                }
                let mut nb = String::new();
                while let Some(c) = ib.peek().copied() {
                    if c.is_ascii_digit() {
                        nb.push(c);
                        ib.next();
                    } else {
                        break;
                    }
                }
                let ta = na.trim_start_matches('0');
                let tb = nb.trim_start_matches('0');
                let ord = ta
                    .len()
                    .cmp(&tb.len())
                    .then_with(|| ta.cmp(tb))
                    .then_with(|| na.len().cmp(&nb.len()));
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
            (Some(ca), Some(cb)) => {
                let ord = ca.to_ascii_lowercase().cmp(&cb.to_ascii_lowercase());
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
                ia.next();
                ib.next();
            }
        }
    }
}

/// Test helper exposed only for crate tests to construct minimal valid ZIP/CBZ archives.
#[cfg(test)]
pub(crate) fn build_test_cbz(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
    use flate2::{Compression, write::DeflateEncoder};
    use std::io::Write;

    let mut out = Vec::new();
    let mut central = Vec::new();

    for &(name, raw, deflate) in entries {
        let local_offset = out.len() as u32;
        let (method, data): (u16, Vec<u8>) = if deflate {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            enc.write_all(raw).expect("deflate");
            (8, enc.finish().expect("finish"))
        } else {
            (0, raw.to_vec())
        };
        let name_b = name.as_bytes();
        // Local file header
        out.extend_from_slice(&LFH_SIG.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&0u32.to_le_bytes()); // crc32 (unchecked)
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_b);
        out.extend_from_slice(&data);

        // Central directory header
        central.extend_from_slice(&CD_SIG.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central.extend_from_slice(&0u16.to_le_bytes()); // flags
        central.extend_from_slice(&method.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // mod time
        central.extend_from_slice(&0u16.to_le_bytes()); // mod date
        central.extend_from_slice(&0u32.to_le_bytes()); // crc32
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // extra
        central.extend_from_slice(&0u16.to_le_bytes()); // comment
        central.extend_from_slice(&0u16.to_le_bytes()); // disk
        central.extend_from_slice(&0u16.to_le_bytes()); // int attrs
        central.extend_from_slice(&0u32.to_le_bytes()); // ext attrs
        central.extend_from_slice(&local_offset.to_le_bytes());
        central.extend_from_slice(name_b);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);

    // End of central directory
    out.extend_from_slice(&EOCD_SIG.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}
