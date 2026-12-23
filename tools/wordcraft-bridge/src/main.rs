//! Minimal headless DOCX / ODT -> PDF helper binary for OmniView's Original view.
//!
//! Uses only `wordcraft-docx` / `craft-odf` + `wordcraft-doc` + `wordcraft-layout` +
//! `wordcraft-fonts` + `wordcraft-pdf` (zero UI, zero editing, zero undo/redo, zero MCP/Zotero).

#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use wordcraft_doc::{Block, Document, SectionProps};

/// Minimum body text height (pt) reserved when ODT header/footer bands grow page margins.
const MIN_TEXT_ROOM_PT: f32 = 36.0;

fn keep_text_room(doc: &mut Document) {
    for block in &mut doc.body {
        if let Block::Para(p) = &mut *Arc::make_mut(block)
            && let Some(sec) = p.section.as_mut()
        {
            keep_section_room(sec);
        }
    }
    keep_section_room(&mut doc.last_section);
}

fn keep_section_room(sec: &mut SectionProps) {
    if !(sec.page_h.is_finite() && sec.margin_top.is_finite() && sec.margin_bottom.is_finite()) {
        return;
    }
    let mut excess = sec.margin_top + sec.margin_bottom - (sec.page_h - MIN_TEXT_ROOM_PT);
    if excess <= 0.0 {
        return;
    }
    let (first, second) = if sec.margin_top >= sec.margin_bottom {
        (&mut sec.margin_top, &mut sec.margin_bottom)
    } else {
        (&mut sec.margin_bottom, &mut sec.margin_top)
    };
    let cut = excess.min(first.max(0.0));
    *first -= cut;
    excess -= cut;
    if excess > 0.0 {
        *second = (*second - excess).max(0.0);
    }
}

fn parse_document(input: &Path, bytes: &[u8]) -> Result<Document, String> {
    let ext = input
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("odt") => {
            if craft_odf::text::is_encrypted(bytes) {
                return Err("ODT document is encrypted and requires a password".to_owned());
            }
            let shared = craft_odf::text::import(bytes)?;
            let mut doc =
                wordcraft_docx::from_shared_model(shared).map_err(|e| e.to_string())?;
            keep_text_room(&mut doc);
            Ok(doc)
        }
        _ => wordcraft_docx::read(bytes).map_err(|e| format!("wordcraft-docx failed to parse document: {e}")),
    }
}

fn write_atomic(output: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| format!("failed to create output dir: {e}"))?;
    let name = output
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("output.pdf");
    let tmp: PathBuf = parent.join(format!(".{name}.tmp-{}", std::process::id()));
    let mut file = fs::File::create(&tmp).map_err(|e| format!("failed to create temp pdf: {e}"))?;
    if let Err(e) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("failed to write temp pdf: {e}"));
    }
    drop(file);
    if let Err(e) = fs::rename(&tmp, output) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("failed to commit output pdf: {e}"));
    }
    Ok(())
}

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let (Some(input), Some(output)) = (args.next(), args.next()) else {
        eprintln!("usage: wordcraft-bridge <input.docx|input.odt> <output.pdf>");
        return ExitCode::from(2);
    };
    let input_path = PathBuf::from(input);
    let output_path = PathBuf::from(output);

    let t0 = Instant::now();
    let bytes = match fs::read(&input_path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("failed to read input document: {e}");
            return ExitCode::FAILURE;
        }
    };

    let t_parse = Instant::now();
    let doc = match parse_document(&input_path, &bytes) {
        Ok(d) => d,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::FAILURE;
        }
    };
    let parse_ms = t_parse.elapsed().as_secs_f64() * 1000.0;

    let t_pdf = Instant::now();
    let (pdf_bytes, lay) =
        match wordcraft_pdf::export_and_layout(&doc, &wordcraft_pdf::PdfOptions::default()) {
            Ok(res) => res,
            Err(e) => {
                eprintln!("wordcraft-pdf failed to export pdf: {e}");
                return ExitCode::FAILURE;
            }
        };
    let pdf_ms = t_pdf.elapsed().as_secs_f64() * 1000.0;

    if let Err(msg) = write_atomic(&output_path, &pdf_bytes) {
        eprintln!("{msg}");
        return ExitCode::FAILURE;
    }

    let total_ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "ok pages={} pdf_bytes={} parse_ms={:.1} layout_and_pdf_ms={:.1} total_ms={:.1}",
        lay.pages.len(),
        pdf_bytes.len(),
        parse_ms,
        pdf_ms,
        total_ms
    );
    ExitCode::SUCCESS
}
