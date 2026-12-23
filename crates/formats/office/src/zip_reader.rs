//! Minimal, pure-safe-Rust ZIP entry reader enforcing `omniview-document-security` limits
//! for OOXML (`DOCX`, `PPTX`) and OpenDocument (`ODT`, `ODP`) containers.

use std::collections::HashMap;
use std::io::Read;

use flate2::read::DeflateDecoder;
use omniview_document_security::{
    SecurityLimits, validate_archive_entry_path, validate_decompression_limits,
};

const EOCD_SIG: u32 = 0x0605_4b50;
const CD_SIG: u32 = 0x0201_4b50;
const LFH_SIG: u32 = 0x0403_4b50;

#[derive(Debug, Clone)]
pub(crate) struct ZipEntry {
    pub method: u16,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub local_header_offset: u64,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ZipError {
    #[error("invalid archive: {0}")]
    Invalid(String),
    #[error("security limit exceeded: {0}")]
    SecurityLimit(String),
    #[error("unsupported compression method {0}")]
    UnsupportedMethod(u16),
    #[error("decompression error: {0}")]
    Decompress(String),
}

pub(crate) fn index_zip(
    bytes: &[u8],
    limits: &SecurityLimits,
) -> Result<HashMap<String, ZipEntry>, ZipError> {
    let eocd_pos = find_eocd(bytes)
        .ok_or_else(|| ZipError::Invalid("end-of-central-directory missing".into()))?;
    let entry_count = read_u16_le(bytes, eocd_pos + 10) as usize;
    let cd_size = read_u32_le(bytes, eocd_pos + 12) as usize;
    let cd_offset = read_u32_le(bytes, eocd_pos + 16) as usize;
    if entry_count > limits.max_archive_entries {
        return Err(ZipError::SecurityLimit("too many archive entries".into()));
    }
    let cd_end = cd_offset
        .checked_add(cd_size)
        .filter(|&e| e <= bytes.len())
        .ok_or_else(|| ZipError::Invalid("central directory out of bounds".into()))?;

    let mut pos = cd_offset;
    let mut total_unpacked = 0u64;
    let mut map = HashMap::with_capacity(entry_count.min(256));

    for _ in 0..entry_count {
        if pos + 46 > cd_end || read_u32_le(bytes, pos) != CD_SIG {
            return Err(ZipError::Invalid("bad central directory header".into()));
        }
        let method = read_u16_le(bytes, pos + 10);
        let compressed_size = read_u32_le(bytes, pos + 20) as u64;
        let uncompressed_size = read_u32_le(bytes, pos + 24) as u64;
        let name_len = read_u16_le(bytes, pos + 28) as usize;
        let extra_len = read_u16_le(bytes, pos + 30) as usize;
        let comment_len = read_u16_le(bytes, pos + 32) as usize;
        let local_header_offset = read_u32_le(bytes, pos + 42) as u64;

        let name_start = pos + 46;
        let next = name_start
            .checked_add(name_len)
            .and_then(|v| v.checked_add(extra_len))
            .and_then(|v| v.checked_add(comment_len))
            .filter(|&e| e <= cd_end)
            .ok_or_else(|| ZipError::Invalid("entry overflows central directory".into()))?;

        let name = std::str::from_utf8(&bytes[name_start..name_start + name_len])
            .map_err(|_| ZipError::Invalid("non-UTF-8 entry name".into()))?
            .to_owned();

        validate_archive_entry_path(&name)
            .map_err(|e| ZipError::SecurityLimit(e.message().to_owned()))?;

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
            .map_err(|e| ZipError::SecurityLimit(e.message().to_owned()))?;
            map.insert(
                name,
                ZipEntry {
                    method,
                    compressed_size,
                    uncompressed_size,
                    local_header_offset,
                },
            );
        }
        pos = next;
    }
    Ok(map)
}

pub(crate) fn read_entry_bytes(
    bytes: &[u8],
    entry: &ZipEntry,
    limits: &SecurityLimits,
) -> Result<Vec<u8>, ZipError> {
    let offset = entry.local_header_offset as usize;
    if offset + 30 > bytes.len() || read_u32_le(bytes, offset) != LFH_SIG {
        return Err(ZipError::Invalid("bad local header".into()));
    }
    let name_len = read_u16_le(bytes, offset + 26) as usize;
    let extra_len = read_u16_le(bytes, offset + 28) as usize;
    let start = offset
        .checked_add(30)
        .and_then(|v| v.checked_add(name_len))
        .and_then(|v| v.checked_add(extra_len))
        .ok_or_else(|| ZipError::Invalid("local header overflow".into()))?;
    let end = start
        .checked_add(entry.compressed_size as usize)
        .filter(|&e| e <= bytes.len())
        .ok_or_else(|| ZipError::Invalid("entry payload out of bounds".into()))?;
    let payload = &bytes[start..end];

    match entry.method {
        0 => {
            if payload.len() as u64 > limits.max_archive_entry_bytes {
                return Err(ZipError::SecurityLimit("entry exceeds size limit".into()));
            }
            Ok(payload.to_vec())
        }
        8 => {
            let mut decoder = DeflateDecoder::new(payload);
            let mut out = Vec::with_capacity(entry.uncompressed_size.min(4 * 1024 * 1024) as usize);
            let cap = limits.max_archive_entry_bytes.saturating_add(1);
            decoder
                .by_ref()
                .take(cap)
                .read_to_end(&mut out)
                .map_err(|e| ZipError::Decompress(e.to_string()))?;
            if out.len() as u64 > limits.max_archive_entry_bytes {
                return Err(ZipError::SecurityLimit("inflated entry too large".into()));
            }
            validate_decompression_limits(
                limits,
                1,
                entry.compressed_size,
                out.len() as u64,
                out.len() as u64,
                1,
            )
            .map_err(|e| ZipError::SecurityLimit(e.message().to_owned()))?;
            Ok(out)
        }
        other => Err(ZipError::UnsupportedMethod(other)),
    }
}

pub(crate) fn read_entry_utf8(
    bytes: &[u8],
    entry: &ZipEntry,
    limits: &SecurityLimits,
) -> Result<String, ZipError> {
    let raw = read_entry_bytes(bytes, entry, limits)?;
    String::from_utf8(raw).map_err(|_| ZipError::Invalid("entry is not valid UTF-8".into()))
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

#[cfg(test)]
pub(crate) fn build_test_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    use flate2::{Compression, write::DeflateEncoder};
    use std::io::Write;

    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, raw) in entries {
        let offset = out.len() as u32;
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(raw).expect("deflate");
        let data = enc.finish().expect("finish");
        let nb = name.as_bytes();

        out.extend_from_slice(&LFH_SIG.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        out.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(nb);
        out.extend_from_slice(&data);

        central.extend_from_slice(&CD_SIG.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&8u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        central.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(nb);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);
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
