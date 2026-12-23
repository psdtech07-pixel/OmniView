//! Process-wide single-threaded PDFium worker with bounded LRU render caching.
//!
//! `pdfium-render` initializes `libpdfium` exactly once per process (`BINDINGS` is a global
//! `OnceLock`). Keeping a single dedicated worker thread that owns `&'static Pdfium` ensures:
//! - Opening/closing multiple PDFs never triggers `PdfiumLibraryBindingsAlreadyInitialized`
//!   or re-initializes PDFium after `FPDF_DestroyLibrary`.
//! - All PDFium calls remain strictly serialized on one thread (zero UI-thread blocking).
//! - Memory is bounded by a single shared 128 MiB `LruByteCache`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, mpsc};
use std::thread;

use omniview_document_cache::LruByteCache;
use omniview_document_model::{DocumentMetadata, OutlineItem};
use omniview_document_security::{UriPolicy, classify_uri};
use pdfium_render::prelude::*;
use zeroize::Zeroizing;

use crate::{
    DEFAULT_RENDER_CACHE_BYTES, MAX_RENDER_DIM_PX, PdfAnnotationInfo, PdfAnnotationKind,
    PdfAttachmentInfo, PdfDocumentInfo, PdfError, PdfLinkInfo, PdfLinkTarget, PdfPageInfo,
    PdfPageTextLayout, PdfPermissions, PdfRectPt, PdfRenderedPage, PdfSearchHit, PdfTextCharBox,
    locate_pdfium_library,
};

pub(crate) enum OpenInput {
    Path(PathBuf),
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum CacheKey {
    Page {
        doc_id: u64,
        index: usize,
        scale_percent: u16,
        rotation_deg: u16,
    },
    Thumb {
        doc_id: u64,
        index: usize,
        max_dim_px: u32,
    },
}

impl CacheKey {
    fn doc_id(self) -> u64 {
        match self {
            Self::Page { doc_id, .. } | Self::Thumb { doc_id, .. } => doc_id,
        }
    }

    fn matches_page(self, target_doc: u64, target_page: usize) -> bool {
        match self {
            Self::Page { doc_id, index, .. } | Self::Thumb { doc_id, index, .. } => {
                doc_id == target_doc && index == target_page
            }
        }
    }
}

pub(crate) enum EngineCommand {
    Open {
        doc_id: u64,
        input: OpenInput,
        display_name: String,
        byte_len: u64,
        password: Option<Zeroizing<String>>,
        reply: mpsc::Sender<Result<PdfDocumentInfo, PdfError>>,
    },
    RenderPage {
        doc_id: u64,
        page_index: usize,
        scale_percent: u16,
        rotation_deg: u16,
        reply: mpsc::Sender<Result<Arc<PdfRenderedPage>, PdfError>>,
    },
    RenderThumbnail {
        doc_id: u64,
        page_index: usize,
        max_dim_px: u32,
        reply: mpsc::Sender<Result<Arc<PdfRenderedPage>, PdfError>>,
    },
    ExtractPageText {
        doc_id: u64,
        page_index: usize,
        reply: mpsc::Sender<Result<String, PdfError>>,
    },
    ExtractTextInRect {
        doc_id: u64,
        page_index: usize,
        rect_pt: PdfRectPt,
        reply: mpsc::Sender<Result<String, PdfError>>,
    },
    PageTextLayout {
        doc_id: u64,
        page_index: usize,
        reply: mpsc::Sender<Result<PdfPageTextLayout, PdfError>>,
    },
    AddAnnotation {
        doc_id: u64,
        page_index: usize,
        kind: PdfAnnotationKind,
        rects_pt: Vec<PdfRectPt>,
        contents: String,
        color_rgba: [u8; 4],
        font_size_pt: Option<f32>,
        reply: mpsc::Sender<Result<Vec<PdfAnnotationInfo>, PdfError>>,
    },
    UpdateAnnotation {
        doc_id: u64,
        page_index: usize,
        annot_index: usize,
        contents: Option<String>,
        color_rgba: Option<[u8; 4]>,
        font_size_pt: Option<f32>,
        rect_pt: Option<PdfRectPt>,
        reply: mpsc::Sender<Result<Vec<PdfAnnotationInfo>, PdfError>>,
    },
    DeleteAnnotation {
        doc_id: u64,
        page_index: usize,
        annot_index: usize,
        reply: mpsc::Sender<Result<Vec<PdfAnnotationInfo>, PdfError>>,
    },
    AddInkAnnotation {
        doc_id: u64,
        page_index: usize,
        points_pt: Vec<(f32, f32)>,
        color_rgba: [u8; 4],
        stroke_width_pt: f32,
        reply: mpsc::Sender<Result<Vec<PdfAnnotationInfo>, PdfError>>,
    },
    ExportPages {
        doc_id: u64,
        page_indices: Vec<usize>,
        extra_rotations_deg: Vec<u16>,
        reply: mpsc::Sender<Result<Vec<u8>, PdfError>>,
    },
    MergeWithPaths {
        doc_id: u64,
        other_paths: Vec<PathBuf>,
        reply: mpsc::Sender<Result<Vec<u8>, PdfError>>,
    },
    SaveBytes {
        doc_id: u64,
        reply: mpsc::Sender<Result<Vec<u8>, PdfError>>,
    },
    ReplaceBytes {
        doc_id: u64,
        bytes: Vec<u8>,
        reply: mpsc::Sender<Result<Vec<PdfAnnotationInfo>, PdfError>>,
    },
    PageLinks {
        doc_id: u64,
        page_index: usize,
        reply: mpsc::Sender<Result<Vec<PdfLinkInfo>, PdfError>>,
    },
    Search {
        doc_id: u64,
        query: String,
        reply: mpsc::Sender<Result<Vec<PdfSearchHit>, PdfError>>,
    },
    ExtractAttachment {
        doc_id: u64,
        index: usize,
        reply: mpsc::Sender<Result<(String, Vec<u8>), PdfError>>,
    },
    Close {
        doc_id: u64,
    },
}

static NEXT_DOC_ID: AtomicU64 = AtomicU64::new(1);
static ENGINE_TX: OnceLock<mpsc::Sender<EngineCommand>> = OnceLock::new();

pub(crate) fn next_doc_id() -> u64 {
    NEXT_DOC_ID.fetch_add(1, Ordering::Relaxed)
}

/// Returns the sender to the single process-wide PDFium worker thread.
pub(crate) fn engine_sender() -> Result<&'static mpsc::Sender<EngineCommand>, PdfError> {
    if let Some(tx) = ENGINE_TX.get() {
        return Ok(tx);
    }

    let (tx, rx) = mpsc::channel::<EngineCommand>();
    thread::Builder::new()
        .name("omniview-pdf-engine".to_owned())
        .spawn(move || run_engine_loop(rx))
        .map_err(|e| PdfError::InvalidDocument(format!("failed to spawn PDF engine: {e}")))?;

    // If two threads race on startup, reuse the winner (loser channel drops cleanly).
    let _ = ENGINE_TX.set(tx);
    ENGINE_TX.get().ok_or(PdfError::WorkerClosed)
}

fn bind_pdfium_once() -> Result<Pdfium, PdfError> {
    let bindings = match locate_pdfium_library() {
        Some(path) => Pdfium::bind_to_library(path)
            .or_else(|_| Pdfium::bind_to_system_library())
            .map_err(|e| match e {
                PdfiumError::LoadLibraryError(_) => PdfError::LibraryNotFound,
                other => PdfError::InvalidDocument(format!("PDFium bind error: {other}")),
            })?,
        None => Pdfium::bind_to_system_library().map_err(|_| PdfError::LibraryNotFound)?,
    };
    Ok(Pdfium::new(bindings))
}

fn map_open_error(err: PdfiumError, supplied_password: bool) -> PdfError {
    match err {
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
            if supplied_password {
                PdfError::WrongPassword
            } else {
                PdfError::PasswordRequired
            }
        }
        other => PdfError::InvalidDocument(other.to_string()),
    }
}

fn run_engine_loop(rx: mpsc::Receiver<EngineCommand>) {
    // Lazily bind PDFium on the first `Open` request so startup stays fast and retryable
    // if the library is installed later without restarting OmniView.
    let mut pdfium_opt: Option<&'static Pdfium> = None;
    let mut docs: HashMap<u64, PdfDocument<'static>> = HashMap::new();
    let mut cache: LruByteCache<CacheKey, Arc<PdfRenderedPage>> =
        LruByteCache::new(DEFAULT_RENDER_CACHE_BYTES);

    while let Ok(cmd) = rx.recv() {
        match cmd {
            EngineCommand::Open {
                doc_id,
                input,
                display_name,
                byte_len,
                password,
                reply,
            } => {
                let pdfium: &'static Pdfium = match pdfium_opt {
                    Some(p) => p,
                    None => match bind_pdfium_once() {
                        Ok(p) => {
                            let leaked: &'static Pdfium = Box::leak(Box::new(p));
                            pdfium_opt = Some(leaked);
                            leaked
                        }
                        Err(err) => {
                            drop(password);
                            let _ = reply.send(Err(err));
                            continue;
                        }
                    },
                };

                let supplied_pw = password.as_deref().map(String::as_str);
                let has_pw = supplied_pw.is_some();
                let doc_result = match input {
                    OpenInput::Path(path) => pdfium.load_pdf_from_file(&path, supplied_pw),
                    OpenInput::Bytes(bytes) => pdfium.load_pdf_from_byte_vec(bytes, supplied_pw),
                };
                drop(password);

                match doc_result {
                    Ok(doc) => {
                        let info = collect_document_info(&doc, display_name, byte_len);
                        docs.insert(doc_id, doc);
                        let _ = reply.send(Ok(info));
                    }
                    Err(err) => {
                        let _ = reply.send(Err(map_open_error(err, has_pw)));
                    }
                }
            }
            EngineCommand::RenderPage {
                doc_id,
                page_index,
                scale_percent,
                rotation_deg,
                reply,
            } => {
                let key = CacheKey::Page {
                    doc_id,
                    index: page_index,
                    scale_percent,
                    rotation_deg,
                };
                if let Some(hit) = cache.get(&key) {
                    let _ = reply.send(Ok(Arc::clone(hit)));
                    continue;
                }
                let Some(doc) = docs.get(&doc_id) else {
                    let _ = reply.send(Err(PdfError::WorkerClosed));
                    continue;
                };
                let result = render_page(doc, page_index, scale_percent, rotation_deg);
                if let Ok(ref page) = result {
                    let bytes = page.bgra.len();
                    cache.insert(key, Arc::clone(page), bytes);
                }
                let _ = reply.send(result);
            }
            EngineCommand::RenderThumbnail {
                doc_id,
                page_index,
                max_dim_px,
                reply,
            } => {
                let key = CacheKey::Thumb {
                    doc_id,
                    index: page_index,
                    max_dim_px,
                };
                if let Some(hit) = cache.get(&key) {
                    let _ = reply.send(Ok(Arc::clone(hit)));
                    continue;
                }
                let Some(doc) = docs.get(&doc_id) else {
                    let _ = reply.send(Err(PdfError::WorkerClosed));
                    continue;
                };
                let result = render_thumbnail(doc, page_index, max_dim_px);
                if let Ok(ref page) = result {
                    let bytes = page.bgra.len();
                    cache.insert(key, Arc::clone(page), bytes);
                }
                let _ = reply.send(result);
            }
            EngineCommand::ExtractPageText {
                doc_id,
                page_index,
                reply,
            } => {
                let res = docs
                    .get(&doc_id)
                    .ok_or(PdfError::WorkerClosed)
                    .and_then(|doc| extract_page_text(doc, page_index));
                let _ = reply.send(res);
            }
            EngineCommand::ExtractTextInRect {
                doc_id,
                page_index,
                rect_pt,
                reply,
            } => {
                let res = docs
                    .get(&doc_id)
                    .ok_or(PdfError::WorkerClosed)
                    .and_then(|doc| extract_text_in_rect(doc, page_index, rect_pt));
                let _ = reply.send(res);
            }
            EngineCommand::PageTextLayout {
                doc_id,
                page_index,
                reply,
            } => {
                let res = docs
                    .get(&doc_id)
                    .ok_or(PdfError::WorkerClosed)
                    .and_then(|doc| extract_page_text_layout(doc, page_index));
                let _ = reply.send(res);
            }
            EngineCommand::AddAnnotation {
                doc_id,
                page_index,
                kind,
                rects_pt,
                contents,
                color_rgba,
                font_size_pt,
                reply,
            } => {
                let res = match docs.get_mut(&doc_id) {
                    Some(doc) => {
                        let out = if kind == PdfAnnotationKind::FreeText
                            && let Some(pdfium) = pdfium_opt
                        {
                            add_freetext_annotation(
                                pdfium,
                                doc,
                                page_index,
                                &rects_pt,
                                &contents,
                                color_rgba,
                                font_size_pt.unwrap_or(14.0),
                            )
                        } else {
                            add_annotation(doc, page_index, kind, &rects_pt, &contents, color_rgba)
                        };
                        if out.is_ok() {
                            cache.evict_matching(|k| k.matches_page(doc_id, page_index));
                        }
                        out
                    }
                    None => Err(PdfError::WorkerClosed),
                };
                let _ = reply.send(res);
            }
            EngineCommand::UpdateAnnotation {
                doc_id,
                page_index,
                annot_index,
                contents,
                color_rgba,
                font_size_pt,
                rect_pt,
                reply,
            } => {
                let res = match docs.get_mut(&doc_id) {
                    Some(doc) => {
                        let out = update_annotation(
                            pdfium_opt,
                            doc,
                            page_index,
                            annot_index,
                            contents.as_deref(),
                            color_rgba,
                            font_size_pt,
                            rect_pt,
                        );
                        if out.is_ok() {
                            cache.evict_matching(|k| k.matches_page(doc_id, page_index));
                        }
                        out
                    }
                    None => Err(PdfError::WorkerClosed),
                };
                let _ = reply.send(res);
            }
            EngineCommand::DeleteAnnotation {
                doc_id,
                page_index,
                annot_index,
                reply,
            } => {
                let res = match docs.get_mut(&doc_id) {
                    Some(doc) => {
                        let out = delete_annotation(doc, page_index, annot_index);
                        if out.is_ok() {
                            cache.evict_matching(|k| k.matches_page(doc_id, page_index));
                        }
                        out
                    }
                    None => Err(PdfError::WorkerClosed),
                };
                let _ = reply.send(res);
            }
            EngineCommand::AddInkAnnotation {
                doc_id,
                page_index,
                points_pt,
                color_rgba,
                stroke_width_pt,
                reply,
            } => {
                let res = match docs.get_mut(&doc_id) {
                    Some(doc) => {
                        let out = add_ink_annotation(
                            doc,
                            page_index,
                            &points_pt,
                            color_rgba,
                            stroke_width_pt,
                        );
                        if out.is_ok() {
                            cache.evict_matching(|k| k.matches_page(doc_id, page_index));
                        }
                        out
                    }
                    None => Err(PdfError::WorkerClosed),
                };
                let _ = reply.send(res);
            }
            EngineCommand::ExportPages {
                doc_id,
                page_indices,
                extra_rotations_deg,
                reply,
            } => {
                let res = match (pdfium_opt, docs.get(&doc_id)) {
                    (Some(pdfium), Some(doc)) => {
                        export_pages_bytes(pdfium, doc, &page_indices, &extra_rotations_deg)
                    }
                    _ => Err(PdfError::WorkerClosed),
                };
                let _ = reply.send(res);
            }
            EngineCommand::MergeWithPaths {
                doc_id,
                other_paths,
                reply,
            } => {
                let res = match (pdfium_opt, docs.get(&doc_id)) {
                    (Some(pdfium), Some(doc)) => merge_with_paths_bytes(pdfium, doc, &other_paths),
                    _ => Err(PdfError::WorkerClosed),
                };
                let _ = reply.send(res);
            }
            EngineCommand::SaveBytes { doc_id, reply } => {
                let res = docs
                    .get(&doc_id)
                    .ok_or(PdfError::WorkerClosed)
                    .and_then(|doc| {
                        doc.save_to_bytes()
                            .map_err(|e| PdfError::InvalidDocument(format!("save failed: {e}")))
                    });
                let _ = reply.send(res);
            }
            EngineCommand::ReplaceBytes {
                doc_id,
                bytes,
                reply,
            } => {
                let res = match pdfium_opt {
                    Some(pdfium) => match pdfium.load_pdf_from_byte_vec(bytes, None) {
                        Ok(new_doc) => {
                            let annots = collect_all_annotations(&new_doc);
                            docs.insert(doc_id, new_doc);
                            cache.evict_matching(|k| k.doc_id() == doc_id);
                            Ok(annots)
                        }
                        Err(e) => Err(PdfError::InvalidDocument(format!(
                            "failed to restore snapshot: {e}"
                        ))),
                    },
                    None => Err(PdfError::WorkerClosed),
                };
                let _ = reply.send(res);
            }
            EngineCommand::PageLinks {
                doc_id,
                page_index,
                reply,
            } => {
                let res = docs
                    .get(&doc_id)
                    .ok_or(PdfError::WorkerClosed)
                    .and_then(|doc| extract_page_links(doc, page_index));
                let _ = reply.send(res);
            }
            EngineCommand::Search {
                doc_id,
                query,
                reply,
            } => {
                let res = docs
                    .get(&doc_id)
                    .ok_or(PdfError::WorkerClosed)
                    .and_then(|doc| search_document(doc, &query));
                let _ = reply.send(res);
            }
            EngineCommand::ExtractAttachment {
                doc_id,
                index,
                reply,
            } => {
                let res = docs
                    .get(&doc_id)
                    .ok_or(PdfError::WorkerClosed)
                    .and_then(|doc| extract_attachment(doc, index));
                let _ = reply.send(res);
            }
            EngineCommand::Close { doc_id } => {
                docs.remove(&doc_id);
                cache.evict_matching(|k| k.doc_id() == doc_id);
            }
        }
    }
}

fn collect_document_info(
    doc: &PdfDocument<'_>,
    display_name: String,
    byte_len: u64,
) -> PdfDocumentInfo {
    let meta = doc.metadata();
    let get_tag = |tag: PdfDocumentMetadataTagType| -> Option<String> {
        meta.get(tag)
            .map(|t| t.value().trim().to_owned())
            .filter(|s| !s.is_empty())
    };
    let title = get_tag(PdfDocumentMetadataTagType::Title);
    let author = get_tag(PdfDocumentMetadataTagType::Author);
    let subject = get_tag(PdfDocumentMetadataTagType::Subject);
    let creator = get_tag(PdfDocumentMetadataTagType::Creator);

    let pages_collection = doc.pages();
    let page_count = pages_collection.len() as usize;
    let mut pages = Vec::with_capacity(page_count);
    for idx in 0..page_count {
        let Ok(page) = pages_collection.get(idx as PdfPageIndex) else {
            continue;
        };
        pages.push(PdfPageInfo {
            index: idx,
            width_pt: page.width().value,
            height_pt: page.height().value,
            label: page.label().map(ToOwned::to_owned),
        });
    }
    let annotations = collect_all_annotations(doc);

    let perms = doc.permissions();
    let permissions = PdfPermissions {
        can_print: perms.can_print_high_quality().unwrap_or(false)
            || perms.can_print_only_low_quality().unwrap_or(false),
        can_copy: perms.can_extract_text_and_graphics().unwrap_or(false),
        can_modify: perms.can_modify_document_content().unwrap_or(false),
        can_annotate: perms.can_add_or_modify_text_annotations().unwrap_or(false),
    };

    let outline = collect_outline(doc.bookmarks().root(), 0);

    let attachments = doc
        .attachments()
        .iter()
        .enumerate()
        .map(|(index, att)| PdfAttachmentInfo {
            index,
            name: att.name(),
            byte_len: att.len() as u64,
        })
        .collect();

    let metadata = DocumentMetadata {
        title: title.clone(),
        author: author.clone(),
        subject: subject.clone(),
        page_count: Some(page_count),
        byte_len: Some(byte_len),
        is_encrypted: doc.permissions().security_handler_revision().is_ok(),
    };
    let _ = display_name;

    PdfDocumentInfo {
        metadata,
        title,
        author,
        subject,
        creator,
        page_count,
        pages,
        permissions,
        outline,
        attachments,
        annotations,
    }
}

fn collect_outline(first: Option<PdfBookmark<'_>>, depth: usize) -> Vec<OutlineItem> {
    if depth > 16 {
        return Vec::new();
    }
    let mut items = Vec::new();
    let mut current = first;
    while let Some(bookmark) = current {
        let title = bookmark.title().unwrap_or_default().trim().to_owned();
        let page_index = bookmark
            .destination()
            .and_then(|d| d.page_index().ok())
            .map(|i| i as usize);
        let children = collect_outline(bookmark.first_child(), depth + 1);
        if !title.is_empty() {
            items.push(OutlineItem {
                title,
                page_index,
                anchor: None,
                children,
            });
        }
        current = bookmark.next_sibling();
    }
    items
}

fn rotation_from_deg(deg: u16) -> PdfPageRenderRotation {
    match deg % 360 {
        90 => PdfPageRenderRotation::Degrees90,
        180 => PdfPageRenderRotation::Degrees180,
        270 => PdfPageRenderRotation::Degrees270,
        _ => PdfPageRenderRotation::None,
    }
}

fn render_page(
    doc: &PdfDocument<'_>,
    page_index: usize,
    scale_percent: u16,
    rotation_deg: u16,
) -> Result<Arc<PdfRenderedPage>, PdfError> {
    let page = doc
        .pages()
        .get(page_index as PdfPageIndex)
        .map_err(|_| PdfError::PageOutOfRange(page_index))?;

    let scale = (f32::from(scale_percent) / 100.0) * (96.0 / 72.0);
    let raw_w = (page.width().value * scale).round().max(1.0) as u32;
    let raw_h = (page.height().value * scale).round().max(1.0) as u32;
    let clamp_scale = (MAX_RENDER_DIM_PX as f32 / raw_w.max(raw_h) as f32).min(1.0);
    let target_w = ((raw_w as f32 * clamp_scale).round().max(1.0)) as i32;
    let target_h = ((raw_h as f32 * clamp_scale).round().max(1.0)) as i32;

    let config = PdfRenderConfig::new()
        .set_target_width(target_w)
        .set_target_height(target_h)
        .rotate(rotation_from_deg(rotation_deg), true)
        .set_clear_color(PdfColor::WHITE)
        .set_format(PdfBitmapFormat::BGRA)
        // `pdfium-render =0.9.8` enables `FPDF_REVERSE_BYTE_ORDER` by default (swapping R/B
        // to RGBA), whereas GPUI's `RenderImage` / `wgpu` atlas expects native BGRA!
        .set_reverse_byte_order(false)
        .render_form_data(true);

    let bitmap = page
        .render_with_config(&config)
        .map_err(|e| PdfError::RenderFailed(e.to_string()))?;

    Ok(Arc::new(PdfRenderedPage {
        page_index,
        width: bitmap.width() as u32,
        height: bitmap.height() as u32,
        rotation_deg: rotation_deg % 360,
        bgra: bitmap.as_raw_bytes(),
    }))
}

fn render_thumbnail(
    doc: &PdfDocument<'_>,
    page_index: usize,
    max_dim_px: u32,
) -> Result<Arc<PdfRenderedPage>, PdfError> {
    let page = doc
        .pages()
        .get(page_index as PdfPageIndex)
        .map_err(|_| PdfError::PageOutOfRange(page_index))?;

    let w_pt = page.width().value.max(1.0);
    let h_pt = page.height().value.max(1.0);
    let scale = max_dim_px as f32 / w_pt.max(h_pt);
    let target_w = (w_pt * scale).round().max(1.0) as i32;
    let target_h = (h_pt * scale).round().max(1.0) as i32;

    let config = PdfRenderConfig::new()
        .set_target_width(target_w)
        .set_target_height(target_h)
        .set_clear_color(PdfColor::WHITE)
        .set_format(PdfBitmapFormat::BGRA)
        // Match GPUI `RenderImage` / `wgpu` native BGRA layout (disable R/B swap).
        .set_reverse_byte_order(false)
        .render_form_data(true);

    let bitmap = page
        .render_with_config(&config)
        .map_err(|e| PdfError::RenderFailed(e.to_string()))?;

    Ok(Arc::new(PdfRenderedPage {
        page_index,
        width: bitmap.width() as u32,
        height: bitmap.height() as u32,
        rotation_deg: 0,
        bgra: bitmap.as_raw_bytes(),
    }))
}

fn extract_page_text(doc: &PdfDocument<'_>, page_index: usize) -> Result<String, PdfError> {
    let page = doc
        .pages()
        .get(page_index as PdfPageIndex)
        .map_err(|_| PdfError::PageOutOfRange(page_index))?;
    let text = page
        .text()
        .map_err(|e| PdfError::RenderFailed(e.to_string()))?;
    // Avoid `text.all()`: `pdfium-render =0.9.8` passes rotated `page.page_size()` to
    // `FPDFText_GetBoundedText`, which uses unrotated MediaBox coords and drops text on
    // 90°/270° rotated pages. Iterating `text.chars()` works accurately at every rotation.
    Ok(text
        .chars()
        .iter()
        .filter_map(|c| c.unicode_char())
        .collect())
}

fn collect_all_annotations(doc: &PdfDocument<'_>) -> Vec<PdfAnnotationInfo> {
    let mut out = Vec::new();
    let mut has_freetext = false;
    let mut has_text_note = false;
    let count = doc.pages().len() as usize;
    for idx in 0..count {
        let Ok(page) = doc.pages().get(idx as PdfPageIndex) else {
            continue;
        };
        for (annot_index, annot) in page.annotations().iter().enumerate() {
            let annot_type = annot.annotation_type();
            if annot_type == PdfPageAnnotationType::Link {
                continue;
            }
            if annot_type == PdfPageAnnotationType::FreeText {
                has_freetext = true;
            }
            if annot_type == PdfPageAnnotationType::Text {
                has_text_note = true;
            }
            let kind = format!("{annot_type:?}");
            let contents = annot.contents().unwrap_or_default();
            let rect_pt = annot.bounds().map(from_pdf_rect).unwrap_or(PdfRectPt {
                left: 0.0,
                bottom: 0.0,
                right: 0.0,
                top: 0.0,
            });
            let color_rgba = read_annot_color_safe(&annot);
            out.push(PdfAnnotationInfo {
                page_index: idx,
                annot_index,
                kind,
                contents,
                color_rgba,
                font_size_pt: None,
                rect_pt,
            });
        }
    }
    // Performance: only serialize the PDF when a FreeText or Text sticky note exists,
    // so `/DA` font sizes and persisted `/C` sticky-note colours are read accurately.
    if (has_freetext || has_text_note)
        && let Ok(bytes) = doc.save_to_bytes()
    {
        let text = String::from_utf8_lossy(&bytes);
        if has_freetext {
            let freetext_sizes = collect_freetext_font_sizes_from_text(&text);
            for info in &mut out {
                if info.kind == "FreeText" {
                    info.font_size_pt = match_freetext_font_size(&freetext_sizes, info.rect_pt);
                }
            }
        }
        if has_text_note {
            let note_colors = collect_text_note_colors_from_text(&text);
            for info in &mut out {
                if info.kind == "Text"
                    && let Some(c) = match_text_note_color(&note_colors, info.rect_pt)
                {
                    info.color_rgba = Some(c);
                }
            }
        }
    }
    out
}

fn extract_text_in_rect(
    doc: &PdfDocument<'_>,
    page_index: usize,
    rect_pt: PdfRectPt,
) -> Result<String, PdfError> {
    let page = doc
        .pages()
        .get(page_index as PdfPageIndex)
        .map_err(|_| PdfError::PageOutOfRange(page_index))?;
    let text = page
        .text()
        .map_err(|e| PdfError::RenderFailed(e.to_string()))?;
    Ok(text.inside_rect(to_pdf_rect(rect_pt)))
}

fn extract_page_text_layout(
    doc: &PdfDocument<'_>,
    page_index: usize,
) -> Result<PdfPageTextLayout, PdfError> {
    let page = doc
        .pages()
        .get(page_index as PdfPageIndex)
        .map_err(|_| PdfError::PageOutOfRange(page_index))?;
    let text = page
        .text()
        .map_err(|e| PdfError::RenderFailed(e.to_string()))?;
    let mut chars = Vec::new();
    for ch_obj in text.chars().iter() {
        let Some(ch) = ch_obj.unicode_char() else {
            continue;
        };
        let rect = ch_obj
            .tight_bounds()
            .or_else(|_| ch_obj.loose_bounds())
            .map(from_pdf_rect)
            .unwrap_or(PdfRectPt {
                left: 0.0,
                bottom: 0.0,
                right: 0.0,
                top: 0.0,
            });
        chars.push(PdfTextCharBox { ch, rect_pt: rect });
    }
    Ok(PdfPageTextLayout { chars })
}

fn union_rect(rects: &[PdfRectPt]) -> Option<PdfRectPt> {
    let first = *rects.first()?;
    let mut u = first;
    for r in &rects[1..] {
        u.left = u.left.min(r.left);
        u.bottom = u.bottom.min(r.bottom);
        u.right = u.right.max(r.right);
        u.top = u.top.max(r.top);
    }
    Some(u)
}

/// Builds `PdfQuadPoints` in **ISO 32000-1 / PDF 1.7 Table 170** vertex order:
/// `(TL, TR, BL, BR)`.
///
/// NOTE: `pdfium-render =0.9.8`'s `PdfQuadPoints::from_rect()` erroneously emits CCW
/// `(BL, BR, TR, TL)` order, which causes PDFium `chromium/8218` to accept the annotation
/// yet render **0 pixels** for `Highlight`, `Underline`, `Strikeout`, and `Squiggly`.
fn pdf_spec_quad_from_rect(r: PdfRectPt) -> PdfQuadPoints {
    let l = r.left.min(r.right);
    let ri = r.left.max(r.right);
    let b = r.bottom.min(r.top);
    let t = r.bottom.max(r.top);
    PdfQuadPoints::new_from_values(l, t, ri, t, l, b, ri, b)
}

macro_rules! style_markup {
    ($annot:expr, $rects_pt:expr, $bounds:expr, $color:expr, $contents:expr) => {{
        for r in $rects_pt {
            let _ = $annot
                .attachment_points_mut()
                .create_attachment_point_at_end(pdf_spec_quad_from_rect(*r));
        }
        let _ = $annot.set_bounds($bounds);
        let _ = $annot.set_stroke_color($color);
        let _ = $annot.set_is_printed(true);
        if !$contents.is_empty() {
            let _ = $annot.set_contents($contents);
        }
    }};
}

fn add_annotation(
    doc: &mut PdfDocument<'_>,
    page_index: usize,
    kind: PdfAnnotationKind,
    rects_pt: &[PdfRectPt],
    contents: &str,
    color_rgba: [u8; 4],
) -> Result<Vec<PdfAnnotationInfo>, PdfError> {
    let Some(bounds_pt) = union_rect(rects_pt) else {
        return Err(PdfError::InvalidDocument(
            "annotation requires at least one rectangle".to_owned(),
        ));
    };
    let bounds = to_pdf_rect(bounds_pt);
    // In PDFium, markup annotations (Highlight, Underline, Strikeout, Squiggly) and Text notes
    // render their visible colour from `FPDFANNOT_COLORTYPE_Color` (`set_stroke_color`).
    // Use translucent alpha for Highlight so underlying text stays crisp across PDF viewers.
    let alpha = if kind == PdfAnnotationKind::Highlight && color_rgba[3] == 255 {
        130
    } else {
        color_rgba[3]
    };
    let color = PdfColor::new(color_rgba[0], color_rgba[1], color_rgba[2], alpha);
    {
        let mut page = doc
            .pages_mut()
            .get(page_index as PdfPageIndex)
            .map_err(|_| PdfError::PageOutOfRange(page_index))?;
        let annots = page.annotations_mut();
        match kind {
            PdfAnnotationKind::Highlight => {
                let mut a = annots
                    .create_highlight_annotation()
                    .map_err(|e| PdfError::InvalidDocument(e.to_string()))?;
                style_markup!(a, rects_pt, bounds, color, contents);
            }
            PdfAnnotationKind::Underline => {
                let mut a = annots
                    .create_underline_annotation()
                    .map_err(|e| PdfError::InvalidDocument(e.to_string()))?;
                style_markup!(a, rects_pt, bounds, color, contents);
            }
            PdfAnnotationKind::Strikeout => {
                let mut a = annots
                    .create_strikeout_annotation()
                    .map_err(|e| PdfError::InvalidDocument(e.to_string()))?;
                style_markup!(a, rects_pt, bounds, color, contents);
            }
            PdfAnnotationKind::Squiggly => {
                let mut a = annots
                    .create_squiggly_annotation()
                    .map_err(|e| PdfError::InvalidDocument(e.to_string()))?;
                style_markup!(a, rects_pt, bounds, color, contents);
            }
            PdfAnnotationKind::TextNote => {
                let mut a = annots
                    .create_text_annotation(contents)
                    .map_err(|e| PdfError::InvalidDocument(e.to_string()))?;
                let _ = a.set_bounds(bounds);
                let _ = a.set_stroke_color(color);
                let _ = a.set_is_printed(true);
            }
            PdfAnnotationKind::FreeText => {
                let mut a = annots
                    .create_free_text_annotation(contents)
                    .map_err(|e| PdfError::InvalidDocument(e.to_string()))?;
                let _ = a.set_bounds(bounds);
                let _ = a.set_is_printed(true);
            }
            PdfAnnotationKind::Square => {
                let mut a = annots
                    .create_square_annotation()
                    .map_err(|e| PdfError::InvalidDocument(e.to_string()))?;
                let _ = a.set_bounds(bounds);
                let _ = a.set_stroke_color(color);
                let _ = a.set_is_printed(true);
                if !contents.is_empty() {
                    let _ = a.set_contents(contents);
                }
            }
            PdfAnnotationKind::Ink => {
                let mut a = annots
                    .create_ink_annotation()
                    .map_err(|e| PdfError::InvalidDocument(e.to_string()))?;
                let _ = a.set_bounds(bounds);
                let _ = a.set_stroke_color(color);
                let _ = a.set_is_printed(true);
                if !contents.is_empty() {
                    let _ = a.set_contents(contents);
                }
            }
        }
    }
    Ok(collect_all_annotations(doc))
}

fn add_ink_annotation(
    doc: &mut PdfDocument<'_>,
    page_index: usize,
    points_pt: &[(f32, f32)],
    color_rgba: [u8; 4],
    stroke_width_pt: f32,
) -> Result<Vec<PdfAnnotationInfo>, PdfError> {
    if points_pt.len() < 2 {
        return Err(PdfError::InvalidDocument(
            "Ink stroke requires at least two points".to_owned(),
        ));
    }
    let min_x = points_pt.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
    let max_x = points_pt
        .iter()
        .map(|p| p.0)
        .fold(f32::NEG_INFINITY, f32::max);
    let min_y = points_pt.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
    let max_y = points_pt
        .iter()
        .map(|p| p.1)
        .fold(f32::NEG_INFINITY, f32::max);
    let pad = stroke_width_pt.max(2.0);
    let bounds = to_pdf_rect(PdfRectPt {
        left: min_x - pad,
        bottom: min_y - pad,
        right: max_x + pad,
        top: max_y + pad,
    });
    let color = PdfColor::new(color_rgba[0], color_rgba[1], color_rgba[2], color_rgba[3]);

    {
        let mut path_obj = PdfPagePathObject::new(
            doc,
            PdfPoints::new(points_pt[0].0),
            PdfPoints::new(points_pt[0].1),
            Some(color),
            Some(PdfPoints::new(stroke_width_pt)),
            None,
        )
        .map_err(|e| PdfError::InvalidDocument(format!("failed to create ink path: {e}")))?;
        for &(x, y) in &points_pt[1..] {
            let _ = path_obj.line_to(PdfPoints::new(x), PdfPoints::new(y));
        }

        let mut page = doc
            .pages_mut()
            .get(page_index as PdfPageIndex)
            .map_err(|_| PdfError::PageOutOfRange(page_index))?;
        let mut a = page
            .annotations_mut()
            .create_ink_annotation()
            .map_err(|e| PdfError::InvalidDocument(e.to_string()))?;
        let _ = a.set_bounds(bounds);
        let _ = a.set_stroke_color(color);
        let _ = a.set_is_printed(true);
        let _ = a.objects_mut().add_path_object(path_obj);
    }
    Ok(collect_all_annotations(doc))
}

fn export_pages_bytes(
    pdfium: &'static Pdfium,
    source: &PdfDocument<'_>,
    page_indices: &[usize],
    extra_rotations_deg: &[u16],
) -> Result<Vec<u8>, PdfError> {
    if page_indices.is_empty() {
        return Err(PdfError::InvalidDocument(
            "Select at least one page to export".to_owned(),
        ));
    }
    let total = source.pages().len() as usize;
    let mut out_doc = pdfium
        .create_new_pdf()
        .map_err(|e| PdfError::InvalidDocument(format!("failed to create output PDF: {e}")))?;

    for (dst_idx, &src_idx) in page_indices.iter().enumerate() {
        if src_idx >= total {
            return Err(PdfError::PageOutOfRange(src_idx));
        }
        // Use 1-based `FPDF_ImportPages` (preserves text streams reliably across reorder & rotation).
        let one_based = (src_idx + 1).to_string();
        out_doc
            .pages_mut()
            .copy_pages_from_document(source, &one_based, dst_idx as PdfPageIndex)
            .map_err(|e| PdfError::InvalidDocument(format!("copy page {src_idx} failed: {e}")))?;
    }

    for (dst_idx, &extra_rot_raw) in extra_rotations_deg.iter().enumerate() {
        let extra_rot = extra_rot_raw % 360;
        if extra_rot == 0 {
            continue;
        }
        if let Ok(mut page) = out_doc.pages_mut().get(dst_idx as PdfPageIndex) {
            let cur_deg = match page.rotation().unwrap_or(PdfPageRenderRotation::None) {
                PdfPageRenderRotation::Degrees90 => 90u16,
                PdfPageRenderRotation::Degrees180 => 180,
                PdfPageRenderRotation::Degrees270 => 270,
                PdfPageRenderRotation::None => 0,
            };
            page.set_rotation(rotation_from_deg((cur_deg + extra_rot) % 360));
        }
    }

    out_doc
        .save_to_bytes()
        .map_err(|e| PdfError::InvalidDocument(format!("export PDF save failed: {e}")))
}

fn merge_with_paths_bytes(
    pdfium: &'static Pdfium,
    source: &PdfDocument<'_>,
    other_paths: &[PathBuf],
) -> Result<Vec<u8>, PdfError> {
    let mut out_doc = pdfium
        .create_new_pdf()
        .map_err(|e| PdfError::InvalidDocument(format!("failed to create merged PDF: {e}")))?;
    let src_len = source.pages().len() as usize;
    if src_len > 0 {
        out_doc
            .pages_mut()
            .copy_page_range_from_document(source, 0..=((src_len - 1) as PdfPageIndex), 0)
            .map_err(|e| PdfError::InvalidDocument(format!("copy source PDF failed: {e}")))?;
    }
    let mut dst_pos = src_len as PdfPageIndex;
    for path in other_paths {
        let extra = pdfium
            .load_pdf_from_file(path, None)
            .map_err(|e| PdfError::InvalidDocument(format!("failed to load merge file: {e}")))?;
        let n = extra.pages().len() as usize;
        if n > 0 {
            out_doc
                .pages_mut()
                .copy_page_range_from_document(&extra, 0..=((n - 1) as PdfPageIndex), dst_pos)
                .map_err(|e| PdfError::InvalidDocument(format!("merge copy failed: {e}")))?;
            dst_pos += n as PdfPageIndex;
        }
    }
    out_doc
        .save_to_bytes()
        .map_err(|e| PdfError::InvalidDocument(format!("merged PDF save failed: {e}")))
}

/// Creates a real PDF `/Subtype /FreeText` annotation with transparent background, zero border,
/// custom RGB text colour, and custom font size (`8..=72 pt`) using pure safe Rust.
///
/// `pdfium-render =0.9.8` does not expose a public setter for `/DA` (`Default Appearance`) or
/// font size, and calling `set_stroke_color` on a `FreeText` annotation fills its entire box.
/// Writing `/DA` and `/BS << /W 0 >>` via a safe incremental PDF update keeps `unsafe_code = "deny"`
/// while ensuring identical crisp rendering live and after Save As + reopen.
fn add_freetext_annotation(
    pdfium: &'static Pdfium,
    doc: &mut PdfDocument<'static>,
    page_index: usize,
    rects_pt: &[PdfRectPt],
    contents: &str,
    color_rgba: [u8; 4],
    font_size_pt: f32,
) -> Result<Vec<PdfAnnotationInfo>, PdfError> {
    let Some(bounds_pt) = union_rect(rects_pt) else {
        return Err(PdfError::InvalidDocument(
            "FreeText annotation requires a bounding rectangle".to_owned(),
        ));
    };
    let clamped_size = font_size_pt.clamp(8.0, 72.0);
    {
        let mut page = doc
            .pages_mut()
            .get(page_index as PdfPageIndex)
            .map_err(|_| PdfError::PageOutOfRange(page_index))?;
        let mut a = page
            .annotations_mut()
            .create_free_text_annotation(contents)
            .map_err(|e| PdfError::InvalidDocument(e.to_string()))?;
        let _ = a.set_bounds(to_pdf_rect(bounds_pt));
        let _ = a.set_is_printed(true);
    }

    if let Ok(saved) = doc.save_to_bytes()
        && let Some(patched) = patch_freetext_da(&saved, bounds_pt, color_rgba, clamped_size)
        && let Ok(reloaded) = pdfium.load_pdf_from_byte_vec(patched, None)
    {
        *doc = reloaded;
    }

    Ok(collect_all_annotations(doc))
}

/// Applies a minimal classic-`xref` incremental update setting `/DA` and `/BS << /W 0 >>`
/// (and removing `/C` and `/AP`) on the `/Subtype /FreeText` annotation matching `target_rect`.
fn patch_freetext_da(
    pdf_bytes: &[u8],
    target_rect: PdfRectPt,
    color_rgba: [u8; 4],
    font_size_pt: f32,
) -> Option<Vec<u8>> {
    let text = String::from_utf8_lossy(pdf_bytes);
    let prev_xref = find_last_startxref(&text)?;
    let trailer_pos = text.rfind("trailer")?;
    let trailer_slice = &text[trailer_pos..];
    let size_val = extract_int_after(trailer_slice, "/Size")?;
    let root_ref = extract_obj_ref_after(trailer_slice, "/Root")?;

    // Locate the matching FreeText object dictionary.
    let mut matched: Option<(usize, String)> = None;
    let mut search_from = 0usize;
    while let Some(rel) = text[search_from..].find(" 0 obj") {
        let obj_end_hdr = search_from + rel;
        let line_start = text[..obj_end_hdr]
            .rfind(['\n', '\r'])
            .map(|i| i + 1)
            .unwrap_or(0);
        let Ok(obj_num) = text[line_start..obj_end_hdr].trim().parse::<usize>() else {
            search_from = obj_end_hdr + 6;
            continue;
        };
        let body_start = obj_end_hdr + 6;
        let Some(end_rel) = text[body_start..].find("endobj") else {
            break;
        };
        let body = text[body_start..body_start + end_rel].trim();
        if body.contains("/FreeText")
            && let Some(rect) = parse_pdf_rect_entry(body)
            && rects_approx_equal(rect, target_rect)
        {
            matched = Some((obj_num, body.to_owned()));
        }
        search_from = body_start + end_rel + 6;
    }
    let (obj_num, dict_body) = matched?;
    let trimmed = dict_body.trim();
    let inner = trimmed.strip_prefix("<<")?.strip_suffix(">>")?;

    let mut cleaned = strip_dict_entry(inner, "/DA");
    cleaned = strip_dict_entry(&cleaned, "/BS");
    cleaned = strip_dict_entry(&cleaned, "/C");
    cleaned = strip_dict_entry(&cleaned, "/AP");

    let r = f32::from(color_rgba[0]) / 255.0;
    let g = f32::from(color_rgba[1]) / 255.0;
    let b = f32::from(color_rgba[2]) / 255.0;
    let da = format!("/DA({r:.3} {g:.3} {b:.3} rg /Helv {font_size_pt:.1} Tf)");
    let bs = "/BS<</W 0>>";
    let updated_obj = format!("{obj_num} 0 obj\n<<{cleaned}{da}{bs}>>\nendobj\n");

    let mut out = Vec::with_capacity(pdf_bytes.len() + updated_obj.len() + 192);
    out.extend_from_slice(pdf_bytes);
    if !out.ends_with(b"\n") {
        out.push(b'\n');
    }
    let obj_offset = out.len();
    out.extend_from_slice(updated_obj.as_bytes());
    let new_xref_offset = out.len();
    let footer = format!(
        "xref\n{obj_num} 1\n{obj_offset:010} 00000 n \ntrailer\n<< /Size {size_val} /Root {root_ref} /Prev {prev_xref} >>\nstartxref\n{new_xref_offset}\n%%EOF\n"
    );
    out.extend_from_slice(footer.as_bytes());
    Some(out)
}

fn find_last_startxref(text: &str) -> Option<usize> {
    let pos = text.rfind("startxref")?;
    let rest = text[pos + "startxref".len()..].trim_start();
    let num_str: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    num_str.parse().ok()
}

fn extract_int_after(s: &str, key: &str) -> Option<usize> {
    let pos = s.find(key)?;
    let rest = s[pos + key.len()..].trim_start();
    let num_str: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    num_str.parse().ok()
}

fn extract_obj_ref_after(s: &str, key: &str) -> Option<String> {
    let pos = s.find(key)?;
    let rest = s[pos + key.len()..].trim_start();
    let tokens: Vec<&str> = rest.split_whitespace().take(3).collect();
    if tokens.len() == 3 && tokens[2].starts_with('R') {
        Some(format!("{} {} R", tokens[0], tokens[1]))
    } else {
        None
    }
}

fn parse_pdf_rect_entry(body: &str) -> Option<PdfRectPt> {
    let pos = body.find("/Rect")?;
    let after = &body[pos + 5..];
    let lb = after.find('[')?;
    let rb = after[lb..].find(']')?;
    let vals: Vec<f32> = after[lb + 1..lb + rb]
        .split_whitespace()
        .filter_map(|t| t.parse::<f32>().ok())
        .collect();
    if vals.len() != 4 {
        return None;
    }
    Some(PdfRectPt {
        left: vals[0].min(vals[2]),
        bottom: vals[1].min(vals[3]),
        right: vals[0].max(vals[2]),
        top: vals[1].max(vals[3]),
    })
}

fn rects_approx_equal(a: PdfRectPt, b: PdfRectPt) -> bool {
    (a.left - b.left).abs() < 1.5
        && (a.bottom - b.bottom).abs() < 1.5
        && (a.right - b.right).abs() < 1.5
        && (a.top - b.top).abs() < 1.5
}

fn strip_dict_entry(inner: &str, key: &str) -> String {
    let mut s = inner.to_owned();
    while let Some(pos) = s.find(key) {
        let after_key = pos + key.len();
        if let Some(ch) = s[after_key..].chars().next()
            && ch.is_ascii_alphanumeric()
        {
            // Avoid matching e.g. `/Contents` when stripping `/C`.
            break;
        }
        let rest = &s[after_key..];
        let trimmed = rest.trim_start();
        let ws = rest.len() - trimmed.len();
        let val_len = if trimmed.starts_with('(') {
            let mut depth = 0usize;
            let mut esc = false;
            let mut end = trimmed.len();
            for (i, ch) in trimmed.char_indices() {
                if esc {
                    esc = false;
                    continue;
                }
                match ch {
                    '\\' => esc = true,
                    '(' => depth += 1,
                    ')' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            end = i + 1;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            end
        } else if trimmed.starts_with("<<") {
            let mut depth = 0usize;
            let bytes = trimmed.as_bytes();
            let mut i = 0usize;
            let mut end = trimmed.len();
            while i + 1 < bytes.len() {
                if bytes[i] == b'<' && bytes[i + 1] == b'<' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'>' && bytes[i + 1] == b'>' {
                    depth = depth.saturating_sub(1);
                    i += 2;
                    if depth == 0 {
                        end = i;
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            end
        } else if trimmed.starts_with('[') {
            trimmed.find(']').map(|i| i + 1).unwrap_or(trimmed.len())
        } else {
            // Simple token or indirect ref (`N G R`)
            trimmed.find(['/', '>']).unwrap_or(trimmed.len())
        };
        let end_idx = (after_key + ws + val_len).min(s.len());
        s.replace_range(pos..end_idx, "");
    }
    s
}

fn collect_freetext_font_sizes(doc: &PdfDocument<'_>) -> Vec<(PdfRectPt, f32)> {
    let Ok(bytes) = doc.save_to_bytes() else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    collect_freetext_font_sizes_from_text(&text)
}

fn collect_freetext_font_sizes_from_text(text: &str) -> Vec<(PdfRectPt, f32)> {
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(rel) = text[from..].find("/FreeText") {
        let pos = from + rel;
        let dict_start = text[..pos].rfind("<<").unwrap_or(pos);
        let dict_end = text[pos..]
            .find("endobj")
            .map(|e| pos + e)
            .unwrap_or(text.len());
        let dict = &text[dict_start..dict_end];
        if let (Some(rect), Some(size)) = (parse_pdf_rect_entry(dict), parse_da_font_size(dict)) {
            out.push((rect, size));
        }
        from = pos + "/FreeText".len();
    }
    out
}

fn collect_text_note_colors_from_text(text: &str) -> Vec<(PdfRectPt, [u8; 4])> {
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(rel) = text[from..].find("/Subtype") {
        let pos = from + rel;
        let after = text[pos + "/Subtype".len()..].trim_start();
        if let Some(rest) = after.strip_prefix("/Text")
            && rest
                .chars()
                .next()
                .is_none_or(|c| !c.is_ascii_alphanumeric())
        {
            let dict_start = text[..pos].rfind("<<").unwrap_or(pos);
            let dict_end = text[pos..]
                .find("endobj")
                .map(|e| pos + e)
                .unwrap_or(text.len());
            let dict = &text[dict_start..dict_end];
            if let (Some(rect), Some(col)) =
                (parse_pdf_rect_entry(dict), parse_pdf_color_entry(dict))
            {
                out.push((rect, col));
            }
        }
        from = pos + "/Subtype".len();
    }
    out
}

fn match_text_note_color(colors: &[(PdfRectPt, [u8; 4])], target: PdfRectPt) -> Option<[u8; 4]> {
    colors
        .iter()
        .rev()
        .find(|(r, _)| rects_approx_equal(*r, target))
        .map(|(_, c)| *c)
}

fn parse_pdf_color_entry(dict: &str) -> Option<[u8; 4]> {
    let mut from = 0usize;
    while let Some(rel) = dict[from..].find("/C") {
        let pos = from + rel;
        let after = &dict[pos + 2..];
        if let Some(ch) = after.chars().next()
            && ch.is_ascii_alphabetic()
        {
            // Skip `/Contents`, `/CA`, `/CreationDate`, etc.
            from = pos + 2;
            continue;
        }
        let lb = after.trim_start().strip_prefix('[')?;
        let rb = lb.find(']')?;
        let vals: Vec<f32> = lb[..rb]
            .split_whitespace()
            .filter_map(|t| t.parse::<f32>().ok())
            .collect();
        if vals.len() == 3 {
            return Some([
                (vals[0].clamp(0.0, 1.0) * 255.0).round() as u8,
                (vals[1].clamp(0.0, 1.0) * 255.0).round() as u8,
                (vals[2].clamp(0.0, 1.0) * 255.0).round() as u8,
                255,
            ]);
        }
        from = pos + 2;
    }
    None
}

fn read_freetext_font_size(doc: &PdfDocument<'_>, target: PdfRectPt) -> Option<f32> {
    let sizes = collect_freetext_font_sizes(doc);
    match_freetext_font_size(&sizes, target)
}

fn match_freetext_font_size(sizes: &[(PdfRectPt, f32)], target: PdfRectPt) -> Option<f32> {
    sizes
        .iter()
        .rev()
        .find(|(r, _)| rects_approx_equal(*r, target))
        .map(|(_, s)| *s)
}

fn parse_da_font_size(dict: &str) -> Option<f32> {
    let pos = dict.find("/DA")?;
    let after = dict[pos + 3..].trim_start();
    let s = after.strip_prefix('(')?;
    let end = s.find(')')?;
    let inner = &s[..end];
    let tf_pos = inner.find("Tf")?;
    inner[..tf_pos]
        .split_whitespace()
        .last()
        .and_then(|t| t.parse::<f32>().ok())
        .filter(|&v| v > 0.0 && v <= 200.0)
}

#[allow(clippy::too_many_arguments)]
fn update_annotation(
    pdfium_opt: Option<&'static Pdfium>,
    doc: &mut PdfDocument<'static>,
    page_index: usize,
    annot_index: usize,
    contents: Option<&str>,
    color_rgba: Option<[u8; 4]>,
    font_size_pt: Option<f32>,
    new_rect_pt: Option<PdfRectPt>,
) -> Result<Vec<PdfAnnotationInfo>, PdfError> {
    // Capture metadata and recreate rather than calling `set_stroke_color()` on an annotation
    // that already has an appearance stream (`pdfium-render 0.9.8` casts `FPDF_ANNOTATION`
    // to `FPDF_PAGEOBJECT` in its `AP` fallback path, which segfaults).
    let prev_freetext_size = if font_size_pt.is_none() {
        let freetext_rect = doc
            .pages()
            .get(page_index as PdfPageIndex)
            .ok()
            .and_then(|p| {
                let a = p
                    .annotations()
                    .get(annot_index as PdfPageAnnotationIndex)
                    .ok()?;
                if a.annotation_type() == PdfPageAnnotationType::FreeText {
                    a.bounds().ok().map(from_pdf_rect)
                } else {
                    None
                }
            });
        freetext_rect.and_then(|r| read_freetext_font_size(doc, r))
    } else {
        font_size_pt
    };

    struct RecreatedAnnot {
        kind: PdfAnnotationKind,
        rects: Vec<PdfRectPt>,
        text: String,
        color: [u8; 4],
        font_size_pt: Option<f32>,
    }

    let recreated: Option<RecreatedAnnot> = {
        let mut page = doc
            .pages_mut()
            .get(page_index as PdfPageIndex)
            .map_err(|_| PdfError::PageOutOfRange(page_index))?;
        let annots = page.annotations_mut();
        let target = annots
            .get(annot_index as PdfPageAnnotationIndex)
            .map_err(|e| PdfError::InvalidDocument(e.to_string()))?;

        let existing_contents = contents
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| target.contents().unwrap_or_default());

        let is_freetext = target.annotation_type() == PdfPageAnnotationType::FreeText;
        let needs_recreate = color_rgba.is_some()
            || (is_freetext && (font_size_pt.is_some() || new_rect_pt.is_some()));

        if needs_recreate {
            let kind = match target.annotation_type() {
                PdfPageAnnotationType::Highlight => Some(PdfAnnotationKind::Highlight),
                PdfPageAnnotationType::Underline => Some(PdfAnnotationKind::Underline),
                PdfPageAnnotationType::Strikeout => Some(PdfAnnotationKind::Strikeout),
                PdfPageAnnotationType::Squiggly => Some(PdfAnnotationKind::Squiggly),
                PdfPageAnnotationType::Text => Some(PdfAnnotationKind::TextNote),
                PdfPageAnnotationType::FreeText => Some(PdfAnnotationKind::FreeText),
                PdfPageAnnotationType::Square => Some(PdfAnnotationKind::Square),
                PdfPageAnnotationType::Ink => Some(PdfAnnotationKind::Ink),
                _ => None,
            };
            let Some(kind) = kind else {
                drop(target);
                return Ok(collect_all_annotations(doc));
            };
            let existing_color = read_annot_color_safe(&target).unwrap_or([0x1E, 0x64, 0x78, 0xFF]);
            let new_color = color_rgba.unwrap_or(existing_color);
            let bounds = new_rect_pt
                .or_else(|| target.bounds().ok().map(from_pdf_rect))
                .unwrap_or(PdfRectPt {
                    left: 0.0,
                    bottom: 0.0,
                    right: 24.0,
                    top: 24.0,
                });
            let rects: Vec<PdfRectPt> = match &target {
                PdfPageAnnotation::Highlight(a) => a
                    .attachment_points()
                    .iter()
                    .map(|q| from_pdf_rect(q.to_rect()))
                    .collect(),
                PdfPageAnnotation::Underline(a) => a
                    .attachment_points()
                    .iter()
                    .map(|q| from_pdf_rect(q.to_rect()))
                    .collect(),
                PdfPageAnnotation::Strikeout(a) => a
                    .attachment_points()
                    .iter()
                    .map(|q| from_pdf_rect(q.to_rect()))
                    .collect(),
                PdfPageAnnotation::Squiggly(a) => a
                    .attachment_points()
                    .iter()
                    .map(|q| from_pdf_rect(q.to_rect()))
                    .collect(),
                _ => vec![bounds],
            };
            let final_rects = if is_freetext || rects.is_empty() {
                vec![bounds]
            } else {
                rects
            };
            let _ = annots.delete_annotation(target);
            Some(RecreatedAnnot {
                kind,
                rects: final_rects,
                text: existing_contents,
                color: new_color,
                font_size_pt: prev_freetext_size,
            })
        } else {
            let mut target = target;
            let _ = target.set_contents(&existing_contents);
            None
        }
    };

    if let Some(r) = recreated {
        if r.kind == PdfAnnotationKind::FreeText
            && let Some(pdfium) = pdfium_opt
        {
            return add_freetext_annotation(
                pdfium,
                doc,
                page_index,
                &r.rects,
                &r.text,
                r.color,
                r.font_size_pt.unwrap_or(14.0),
            );
        }
        return add_annotation(doc, page_index, r.kind, &r.rects, &r.text, r.color);
    }
    Ok(collect_all_annotations(doc))
}

fn delete_annotation(
    doc: &mut PdfDocument<'_>,
    page_index: usize,
    annot_index: usize,
) -> Result<Vec<PdfAnnotationInfo>, PdfError> {
    {
        let mut page = doc
            .pages_mut()
            .get(page_index as PdfPageIndex)
            .map_err(|_| PdfError::PageOutOfRange(page_index))?;
        let annots = page.annotations_mut();
        let target = annots
            .get(annot_index as PdfPageAnnotationIndex)
            .map_err(|e| PdfError::InvalidDocument(e.to_string()))?;
        annots
            .delete_annotation(target)
            .map_err(|e| PdfError::InvalidDocument(e.to_string()))?;
    }
    Ok(collect_all_annotations(doc))
}

fn to_pdf_rect(r: PdfRectPt) -> PdfRect {
    PdfRect::new(
        PdfPoints::new(r.bottom.min(r.top)),
        PdfPoints::new(r.left.min(r.right)),
        PdfPoints::new(r.top.max(r.bottom)),
        PdfPoints::new(r.right.max(r.left)),
    )
}

fn extract_page_links(
    doc: &PdfDocument<'_>,
    page_index: usize,
) -> Result<Vec<PdfLinkInfo>, PdfError> {
    let page = doc
        .pages()
        .get(page_index as PdfPageIndex)
        .map_err(|_| PdfError::PageOutOfRange(page_index))?;
    let mut links = Vec::new();
    for link in page.links().iter() {
        let Ok(rect) = link.rect() else {
            continue;
        };
        let target = if let Some(dest) = link.destination() {
            match dest.page_index() {
                Ok(idx) => PdfLinkTarget::InternalPage(idx as usize),
                Err(_) => continue,
            }
        } else if let Some(action) = link.action() {
            if let Some(uri_action) = action.as_uri_action() {
                let Ok(uri) = uri_action.uri() else {
                    continue;
                };
                match classify_uri(&uri) {
                    UriPolicy::RemoteBlocked => PdfLinkTarget::ExternalUrl(uri),
                    _ => PdfLinkTarget::Blocked(uri),
                }
            } else if let Some(local) = action.as_local_destination_action() {
                match local.destination().and_then(|d| d.page_index()) {
                    Ok(idx) => PdfLinkTarget::InternalPage(idx as usize),
                    Err(_) => continue,
                }
            } else {
                continue;
            }
        } else {
            continue;
        };
        links.push(PdfLinkInfo {
            rect_pt: from_pdf_rect(rect),
            target,
        });
    }
    Ok(links)
}

fn search_document(doc: &PdfDocument<'_>, query: &str) -> Result<Vec<PdfSearchHit>, PdfError> {
    let needle = query.trim();
    if needle.is_empty() {
        return Ok(Vec::new());
    }
    let options = PdfSearchOptions::new()
        .match_case(false)
        .match_whole_word(false);
    let mut hits = Vec::new();
    let max_hits = 500usize;

    for idx in 0..doc.pages().len() {
        let Ok(page) = doc.pages().get(idx) else {
            continue;
        };
        let Ok(text) = page.text() else {
            continue;
        };
        let Ok(search) = text.search(needle, &options) else {
            continue;
        };
        for segments in search.iter(PdfSearchDirection::SearchForward) {
            let mut rects = Vec::new();
            let mut excerpt = String::new();
            for seg in segments.iter() {
                rects.push(from_pdf_rect(seg.bounds()));
                if excerpt.len() < 120 {
                    excerpt.push_str(&seg.text());
                }
            }
            if !rects.is_empty() {
                hits.push(PdfSearchHit {
                    page_index: idx as usize,
                    excerpt: excerpt.trim().to_owned(),
                    rects_pt: rects,
                });
                if hits.len() >= max_hits {
                    return Ok(hits);
                }
            }
        }
    }

    Ok(hits)
}

fn extract_attachment(doc: &PdfDocument<'_>, index: usize) -> Result<(String, Vec<u8>), PdfError> {
    let att = doc
        .attachments()
        .get(index as PdfAttachmentIndex)
        .map_err(|e| PdfError::InvalidDocument(e.to_string()))?;
    Ok((
        att.name(),
        att.save_to_bytes()
            .map_err(|e| PdfError::InvalidDocument(e.to_string()))?,
    ))
}

fn read_annot_color_safe(annot: &PdfPageAnnotation<'_>) -> Option<[u8; 4]> {
    // Only query `stroke_color()` on markup/text annotations without AP objects
    // (avoids `pdfium-render 0.9.8`'s unsafe `FPDF_ANNOTATION as FPDF_PAGEOBJECT` fallback cast).
    if !matches!(
        annot.annotation_type(),
        PdfPageAnnotationType::Highlight
            | PdfPageAnnotationType::Underline
            | PdfPageAnnotationType::Strikeout
            | PdfPageAnnotationType::Squiggly
            | PdfPageAnnotationType::Text
            | PdfPageAnnotationType::FreeText
            | PdfPageAnnotationType::Square
            | PdfPageAnnotationType::Ink
    ) {
        return None;
    }
    if annot.objects().is_empty() {
        return annot
            .stroke_color()
            .ok()
            .map(|c| [c.red(), c.green(), c.blue(), c.alpha()]);
    }
    // For FreeText, prefer the Text page object's fill color directly.
    if annot.annotation_type() == PdfPageAnnotationType::FreeText {
        for obj in annot.objects().iter() {
            if obj.object_type() == PdfPageObjectType::Text
                && let Ok(c) = obj.fill_color()
            {
                return Some([c.red(), c.green(), c.blue(), c.alpha()]);
            }
        }
    }
    // Read persisted colour safely from the AP stream's child object instead.
    for obj in annot.objects().iter() {
        if let Ok(c) = obj.fill_color().or_else(|_| obj.stroke_color()) {
            return Some([c.red(), c.green(), c.blue(), c.alpha()]);
        }
    }
    None
}

fn from_pdf_rect(r: PdfRect) -> PdfRectPt {
    PdfRectPt {
        left: r.left().value,
        bottom: r.bottom().value,
        right: r.right().value,
        top: r.top().value,
    }
}
