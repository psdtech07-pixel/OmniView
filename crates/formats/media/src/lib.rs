//! UI-independent image viewer and secure CBZ comic archive reader.
//!
//! Guards decoded pixel counts against memory bombs (`SecurityLimits::max_image_pixels`),
//! enforces Zip-Slip & decompression-bomb limits on CBZ archives, converts decoded frames to
//! native **BGRA** byte order for GPUI's `RenderImage`, and caches comic pages in a bounded
//! LRU byte cache.

pub mod cbz;

use std::io::{Cursor, Read};
use std::sync::{Arc, Mutex};

use image::{ImageFormat, ImageReader, RgbaImage, imageops};
use omniview_core::{AppError, ErrorCategory, Result};
use omniview_document_cache::LruByteCache;
use omniview_document_jobs::CancellationToken;
use omniview_document_model::{DocumentCapabilities, DocumentMetadata, FormatId, OpenedDocument};
use omniview_document_registry::FormatFactory;
use omniview_document_security::{SecurityLimits, check_document_size};
use omniview_document_source::DocumentSource;

use crate::cbz::{CbzEntry, ComicError, extract_cbz_entry, index_cbz_images, is_rar_magic};

/// Bounded decoded-page cache for comic archives (`64 MiB`).
pub const DEFAULT_COMIC_CACHE_BYTES: usize = 64 * 1024 * 1024;
/// Maximum thumbnail edge dimension in pixels.
pub const DEFAULT_COMIC_THUMB_PX: u32 = 280;

/// Typed errors produced by image and comic decoding.
#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error("unsupported image format (supported: PNG, JPEG, WebP, GIF, TIFF, BMP)")]
    UnsupportedImage,
    #[error("image dimensions ({width}×{height}) exceed safety limit ({limit} px)")]
    ImageTooLarge { width: u32, height: u32, limit: u64 },
    #[error("failed to decode image: {0}")]
    Decode(String),
    #[error(transparent)]
    Comic(#[from] ComicError),
}

impl MediaError {
    pub fn into_app_error(self, operation: &'static str) -> AppError {
        let cat = match &self {
            Self::ImageTooLarge { .. } | Self::Comic(ComicError::SecurityLimit(_)) => {
                ErrorCategory::SecurityLimit
            }
            Self::UnsupportedImage | Self::Comic(ComicError::UnsupportedRar) => {
                ErrorCategory::UnsupportedFormat
            }
            _ => ErrorCategory::MalformedDocument,
        };
        AppError::new(cat, operation, self.to_string())
    }
}

/// Decoded image frame in native **BGRA** byte order ready for GPUI `RenderImage`.
#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    pub format_label: &'static str,
    pub byte_len: u64,
}

impl DecodedImage {
    pub fn pixel_bytes(&self) -> usize {
        self.bgra.len()
    }
}

/// Checks image header dimensions against `max_image_pixels` and decodes to native BGRA.
pub fn decode_image_bytes(
    bytes: &[u8],
    rotation_deg: u16,
    limits: &SecurityLimits,
) -> std::result::Result<DecodedImage, MediaError> {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| MediaError::Decode(e.to_string()))?;
    let format = reader.format().ok_or(MediaError::UnsupportedImage)?;
    let format_label = image_format_label(format);

    let (w, h) = reader
        .into_dimensions()
        .map_err(|e| MediaError::Decode(e.to_string()))?;
    let pixels = (w as u64).saturating_mul(h as u64);
    if pixels > limits.max_image_pixels {
        return Err(MediaError::ImageTooLarge {
            width: w,
            height: h,
            limit: limits.max_image_pixels,
        });
    }

    let img = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| MediaError::Decode(e.to_string()))?
        .decode()
        .map_err(|e| MediaError::Decode(e.to_string()))?;

    let mut rgba: RgbaImage = img.to_rgba8();
    rgba = match rotation_deg % 360 {
        90 => imageops::rotate90(&rgba),
        180 => imageops::rotate180(&rgba),
        270 => imageops::rotate270(&rgba),
        _ => rgba,
    };

    let (out_w, out_h) = (rgba.width(), rgba.height());
    let mut bgra = rgba.into_raw();
    rgba_to_bgra_in_place(&mut bgra);

    Ok(DecodedImage {
        width: out_w,
        height: out_h,
        bgra,
        format_label,
        byte_len: bytes.len() as u64,
    })
}

/// Decodes a downscaled BGRA thumbnail preserving aspect ratio.
pub fn decode_thumbnail_bytes(
    bytes: &[u8],
    max_dim_px: u32,
    limits: &SecurityLimits,
) -> std::result::Result<DecodedImage, MediaError> {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| MediaError::Decode(e.to_string()))?;
    let format = reader.format().ok_or(MediaError::UnsupportedImage)?;
    let format_label = image_format_label(format);
    let (w, h) = reader
        .into_dimensions()
        .map_err(|e| MediaError::Decode(e.to_string()))?;
    if (w as u64).saturating_mul(h as u64) > limits.max_image_pixels {
        return Err(MediaError::ImageTooLarge {
            width: w,
            height: h,
            limit: limits.max_image_pixels,
        });
    }

    let img = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| MediaError::Decode(e.to_string()))?
        .decode()
        .map_err(|e| MediaError::Decode(e.to_string()))?;

    let thumb = img
        .thumbnail(max_dim_px.max(32), max_dim_px.max(32))
        .to_rgba8();
    let (out_w, out_h) = (thumb.width(), thumb.height());
    let mut bgra = thumb.into_raw();
    rgba_to_bgra_in_place(&mut bgra);

    Ok(DecodedImage {
        width: out_w,
        height: out_h,
        bgra,
        format_label,
        byte_len: bytes.len() as u64,
    })
}

/// Swaps R and B channels in-place for GPUI's native BGRA `RenderImage` buffer.
pub fn rgba_to_bgra_in_place(pixels: &mut [u8]) {
    for px in pixels.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
}

fn image_format_label(fmt: ImageFormat) -> &'static str {
    match fmt {
        ImageFormat::Png => "PNG",
        ImageFormat::Jpeg => "JPEG",
        ImageFormat::WebP => "WebP",
        ImageFormat::Gif => "GIF",
        ImageFormat::Tiff => "TIFF",
        ImageFormat::Bmp => "BMP",
        _ => "IMG",
    }
}

/// Returns `true` if `header` begins with a supported raster image signature
/// (PNG, JPEG, GIF, WebP, BMP, or TIFF).
pub fn is_image_magic(header: &[u8]) -> bool {
    header.starts_with(b"\x89PNG\r\n\x1a\n")
        || header.starts_with(&[0xFF, 0xD8, 0xFF])
        || header.starts_with(b"GIF87a")
        || header.starts_with(b"GIF89a")
        || (header.len() >= 12 && &header[0..4] == b"RIFF" && &header[8..12] == b"WEBP")
        || header.starts_with(b"BM")
        || header.starts_with(b"II*\0")
        || header.starts_with(b"MM\0*")
}

/// Returns `true` if the extension hint matches a natively supported raster image format.
pub fn is_supported_image_extension(ext: Option<&str>) -> bool {
    matches!(
        ext.map(|e| e.to_ascii_lowercase()).as_deref(),
        Some("png" | "jpg" | "jpeg" | "webp" | "gif" | "tif" | "tiff" | "bmp")
    )
}

/// Returns `true` if the extension hint matches a comic archive (`.cbz` / `.cbr`).
pub fn is_comic_extension(ext: Option<&str>) -> bool {
    matches!(
        ext.map(|e| e.to_ascii_lowercase()).as_deref(),
        Some("cbz" | "cbr")
    )
}

/// Loaded standalone image keeping original bytes so 90° rotations stay lossless.
#[derive(Debug, Clone)]
pub struct ImageDocument {
    pub raw_bytes: Arc<[u8]>,
    pub width: u32,
    pub height: u32,
    pub format_label: &'static str,
    pub byte_len: u64,
    pub initial: Arc<DecodedImage>,
    pub metadata: DocumentMetadata,
}

impl ImageDocument {
    pub fn from_source(source: &dyn DocumentSource, limits: &SecurityLimits) -> Result<Self> {
        let raw_bytes = read_bounded_bytes(source, limits)?;
        let decoded = decode_image_bytes(&raw_bytes, 0, limits)
            .map_err(|e| e.into_app_error("open_image"))?;
        let metadata = DocumentMetadata {
            title: Some(source.display_name().to_owned()),
            byte_len: Some(decoded.byte_len),
            page_count: Some(1),
            ..Default::default()
        };
        Ok(Self {
            raw_bytes: Arc::from(raw_bytes),
            width: decoded.width,
            height: decoded.height,
            format_label: decoded.format_label,
            byte_len: decoded.byte_len,
            initial: Arc::new(decoded),
            metadata,
        })
    }

    /// Re-decodes at the requested rotation (`0`, `90`, `180`, `270`).
    pub fn decode_rotated(
        &self,
        rotation_deg: u16,
        limits: &SecurityLimits,
    ) -> Result<Arc<DecodedImage>> {
        if rotation_deg.is_multiple_of(360) {
            return Ok(Arc::clone(&self.initial));
        }
        decode_image_bytes(&self.raw_bytes, rotation_deg, limits)
            .map(Arc::new)
            .map_err(|e| e.into_app_error("rotate_image"))
    }
}

impl OpenedDocument for ImageDocument {
    fn format_id(&self) -> FormatId {
        "image"
    }

    fn metadata(&self) -> &DocumentMetadata {
        &self.metadata
    }

    fn capabilities(&self) -> DocumentCapabilities {
        DocumentCapabilities::default()
    }
}

/// Lazy, security-hardened CBZ comic archive session with bounded LRU page caching.
#[derive(Debug)]
pub struct ComicArchive {
    raw_bytes: Arc<[u8]>,
    entries: Vec<CbzEntry>,
    limits: SecurityLimits,
    page_cache: Mutex<LruByteCache<(usize, u16), Arc<DecodedImage>>>,
    metadata: DocumentMetadata,
}

impl ComicArchive {
    pub fn from_source(source: &dyn DocumentSource, limits: &SecurityLimits) -> Result<Self> {
        let raw_bytes = read_bounded_bytes(source, limits)?;
        let entries = index_cbz_images(&raw_bytes, limits)
            .map_err(|e| MediaError::Comic(e).into_app_error("open_comic"))?;
        if entries.is_empty() {
            return Err(AppError::new(
                ErrorCategory::MalformedDocument,
                "open_comic",
                "CBZ archive contains no supported image pages",
            ));
        }
        let metadata = DocumentMetadata {
            title: Some(source.display_name().to_owned()),
            byte_len: Some(raw_bytes.len() as u64),
            page_count: Some(entries.len()),
            ..Default::default()
        };
        Ok(Self {
            raw_bytes: Arc::from(raw_bytes),
            entries,
            limits: *limits,
            page_cache: Mutex::new(LruByteCache::new(DEFAULT_COMIC_CACHE_BYTES)),
            metadata,
        })
    }

    pub fn page_count(&self) -> usize {
        self.entries.len()
    }

    pub fn page_name(&self, index: usize) -> Option<&str> {
        self.entries.get(index).map(|e| e.name.as_str())
    }

    pub fn byte_len(&self) -> u64 {
        self.raw_bytes.len() as u64
    }

    pub fn decode_page(&self, page_index: usize, rotation_deg: u16) -> Result<Arc<DecodedImage>> {
        let rot = rotation_deg % 360;
        let key = (page_index, rot);
        if let Ok(mut cache) = self.page_cache.lock()
            && let Some(hit) = cache.get(&key)
        {
            return Ok(Arc::clone(hit));
        }
        let entry = self
            .entries
            .get(page_index)
            .ok_or(MediaError::Comic(ComicError::PageOutOfRange(page_index)))
            .map_err(|e| e.into_app_error("comic_page"))?;
        let page_bytes = extract_cbz_entry(&self.raw_bytes, entry, &self.limits)
            .map_err(|e| MediaError::Comic(e).into_app_error("comic_extract"))?;
        let decoded = Arc::new(
            decode_image_bytes(&page_bytes, rot, &self.limits)
                .map_err(|e| e.into_app_error("comic_decode"))?,
        );
        if let Ok(mut cache) = self.page_cache.lock() {
            cache.insert(key, Arc::clone(&decoded), decoded.pixel_bytes());
        }
        Ok(decoded)
    }

    pub fn decode_thumbnail(
        &self,
        page_index: usize,
        max_dim_px: u32,
    ) -> Result<Arc<DecodedImage>> {
        let entry = self
            .entries
            .get(page_index)
            .ok_or(MediaError::Comic(ComicError::PageOutOfRange(page_index)))
            .map_err(|e| e.into_app_error("comic_thumb"))?;
        let page_bytes = extract_cbz_entry(&self.raw_bytes, entry, &self.limits)
            .map_err(|e| MediaError::Comic(e).into_app_error("comic_thumb_extract"))?;
        decode_thumbnail_bytes(&page_bytes, max_dim_px, &self.limits)
            .map(Arc::new)
            .map_err(|e| e.into_app_error("comic_thumb_decode"))
    }
}

impl OpenedDocument for ComicArchive {
    fn format_id(&self) -> FormatId {
        "comic"
    }

    fn metadata(&self) -> &DocumentMetadata {
        &self.metadata
    }

    fn capabilities(&self) -> DocumentCapabilities {
        DocumentCapabilities {
            paginated: true,
            ..Default::default()
        }
    }
}

fn read_bounded_bytes(source: &dyn DocumentSource, limits: &SecurityLimits) -> Result<Vec<u8>> {
    if let Some(len) = source.byte_len() {
        check_document_size(limits, len)?;
    }
    let mut reader = source.open_read()?;
    let mut buf = Vec::new();
    let cap = limits.max_document_bytes.saturating_add(1);
    reader
        .by_ref()
        .take(cap)
        .read_to_end(&mut buf)
        .map_err(|e| {
            AppError::new(
                ErrorCategory::Io,
                "read_media",
                format!("failed to read media file: {e}"),
            )
        })?;
    check_document_size(limits, buf.len() as u64)?;
    Ok(buf)
}

/// Registry factory matching raster images (PNG, JPEG, WebP, GIF, TIFF, BMP).
#[derive(Debug, Default)]
pub struct ImageFormatFactory;

impl FormatFactory for ImageFormatFactory {
    fn id(&self) -> FormatId {
        "image"
    }

    fn display_name(&self) -> &'static str {
        "Image"
    }

    fn priority(&self) -> i32 {
        60
    }

    fn matches_magic(&self, header: &[u8]) -> bool {
        is_image_magic(header)
    }

    fn matches(&self, header: &[u8], extension_hint: Option<&str>) -> bool {
        is_image_magic(header) || is_supported_image_extension(extension_hint)
    }

    fn open(
        &self,
        source: Arc<dyn DocumentSource>,
        _password: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Box<dyn OpenedDocument>> {
        if cancel.is_cancelled() {
            return Err(AppError::new(
                ErrorCategory::Cancelled,
                "open_image",
                "cancelled before decoding",
            ));
        }
        Ok(Box::new(ImageDocument::from_source(
            source.as_ref(),
            &SecurityLimits::default(),
        )?))
    }
}

/// Registry factory matching comic archives (CBZ natively; CBR reports honest unsupported error).
#[derive(Debug, Default)]
pub struct ComicFormatFactory;

impl FormatFactory for ComicFormatFactory {
    fn id(&self) -> FormatId {
        "comic"
    }

    fn display_name(&self) -> &'static str {
        "Comic Archive"
    }

    fn priority(&self) -> i32 {
        50
    }

    fn matches_magic(&self, header: &[u8]) -> bool {
        is_rar_magic(header)
    }

    fn matches(&self, header: &[u8], extension_hint: Option<&str>) -> bool {
        is_comic_extension(extension_hint) || is_rar_magic(header)
    }

    fn open(
        &self,
        source: Arc<dyn DocumentSource>,
        _password: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Box<dyn OpenedDocument>> {
        if cancel.is_cancelled() {
            return Err(AppError::new(
                ErrorCategory::Cancelled,
                "open_comic",
                "cancelled before reading archive",
            ));
        }
        Ok(Box::new(ComicArchive::from_source(
            source.as_ref(),
            &SecurityLimits::default(),
        )?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cbz::{build_test_cbz, natural_cmp};
    use image::Rgb;
    use omniview_document_source::MemorySource;

    fn make_png_bytes(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
        let mut img = image::RgbImage::new(w, h);
        for px in img.pixels_mut() {
            *px = Rgb(rgb);
        }
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .expect("encode png");
        out
    }

    #[test]
    fn decodes_and_rotates_png_in_bgra_order() {
        let png = make_png_bytes(16, 8, [0xE6, 0x20, 0x40]);
        let decoded = decode_image_bytes(&png, 0, &SecurityLimits::default()).expect("decode");
        assert_eq!(decoded.width, 16);
        assert_eq!(decoded.height, 8);
        assert_eq!(decoded.format_label, "PNG");
        // BGRA order: B=0x40, G=0x20, R=0xE6, A=0xFF.
        assert_eq!(&decoded.bgra[0..4], &[0x40, 0x20, 0xE6, 0xFF]);

        let rot90 = decode_image_bytes(&png, 90, &SecurityLimits::default()).expect("rot90");
        assert_eq!(rot90.width, 8);
        assert_eq!(rot90.height, 16);
    }

    #[test]
    fn rejects_image_exceeding_pixel_bomb_limit() {
        let png = make_png_bytes(20, 20, [10, 20, 30]);
        let limits = SecurityLimits {
            max_image_pixels: 100,
            ..Default::default()
        };
        let err = decode_image_bytes(&png, 0, &limits).expect_err("pixel bomb rejected");
        assert!(matches!(err, MediaError::ImageTooLarge { .. }));
    }

    #[test]
    fn natural_sort_orders_numeric_pages_properly() {
        let mut names = vec!["p10.png", "p2.png", "p1.png", "p03.png"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, vec!["p1.png", "p2.png", "p03.png", "p10.png"]);
    }

    #[test]
    fn opens_cbz_with_deflate_and_store_and_blocks_zip_slip_and_rar() {
        let p1 = make_png_bytes(12, 16, [255, 0, 0]);
        let p2 = make_png_bytes(16, 12, [0, 0, 255]);
        let p10 = make_png_bytes(64, 48, [0, 255, 0]);
        let cbz = build_test_cbz(&[
            ("__MACOSX/._p1.png", b"junk", false),
            ("ch1/page_10.png", &p10, true),
            ("ch1/page_2.png", &p2, false),
            ("ch1/page_1.png", &p1, true),
        ]);
        let src = MemorySource::new("sample.cbz", cbz);
        let archive =
            ComicArchive::from_source(&src, &SecurityLimits::default()).expect("open cbz");
        assert_eq!(archive.page_count(), 3);
        assert_eq!(archive.page_name(0), Some("ch1/page_1.png"));
        assert_eq!(archive.page_name(1), Some("ch1/page_2.png"));
        assert_eq!(archive.page_name(2), Some("ch1/page_10.png"));

        let pg0 = archive.decode_page(0, 0).expect("page 0");
        assert_eq!(&pg0.bgra[0..4], &[0, 0, 255, 255]); // Red in BGRA
        let pg1 = archive.decode_page(1, 0).expect("page 1");
        assert_eq!(&pg1.bgra[0..4], &[255, 0, 0, 255]); // Blue in BGRA
        let thumb = archive.decode_thumbnail(2, 32).expect("thumb");
        assert!(thumb.width <= 32 && thumb.height <= 32);

        // Zip Slip traversal must be rejected.
        let evil = build_test_cbz(&[("../evil.png", &p1, false)]);
        let evil_src = MemorySource::new("evil.cbz", evil);
        let err = ComicArchive::from_source(&evil_src, &SecurityLimits::default())
            .expect_err("zip slip blocked");
        assert_eq!(err.category(), ErrorCategory::SecurityLimit);

        // RAR magic must fail cleanly as unsupported format.
        let rar_src = MemorySource::new("issue.cbr", b"Rar!\x1a\x07\x01\x00fake".to_vec());
        let rar_err = ComicArchive::from_source(&rar_src, &SecurityLimits::default())
            .expect_err("cbr unsupported");
        assert_eq!(rar_err.category(), ErrorCategory::UnsupportedFormat);
    }
}
