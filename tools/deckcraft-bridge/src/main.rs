//! Minimal headless PPTX -> PDF helper binary for OmniView's PPTX Original view.
//!
//! Uses only `deckcraft-pptx` + `deckcraft-pdf` (zero UI, zero editing, zero
//! egui/winit/mcp/video). NOTE: DeckCraft and `craft-odf` do NOT currently
//! implement ODP (OpenDocument Presentation) import; ODP remains on OmniView's
//! built-in viewer until upstream support exists.

#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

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
        eprintln!("usage: deckcraft-bridge <input.pptx> <output.pdf>");
        return ExitCode::from(2);
    };
    let input_path = PathBuf::from(input);
    let output_path = PathBuf::from(output);

    let ext = input_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    if ext.as_deref() == Some("odp") {
        eprintln!("DeckCraft does not currently support ODP (OpenDocument Presentation) import");
        return ExitCode::FAILURE;
    }

    let t0 = Instant::now();
    let bytes = match fs::read(&input_path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("failed to read input presentation: {e}");
            return ExitCode::FAILURE;
        }
    };

    if deckcraft_pptx::is_encrypted(&bytes) {
        eprintln!("PPTX presentation is encrypted and requires a password");
        return ExitCode::FAILURE;
    }

    let t_parse = Instant::now();
    let pres = match deckcraft_pptx::import(&bytes) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("deckcraft-pptx failed to parse presentation: {e}");
            return ExitCode::FAILURE;
        }
    };
    let parse_ms = t_parse.elapsed().as_secs_f64() * 1000.0;
    let slide_count = pres.slides.len();

    let t_pdf = Instant::now();
    let pdf_bytes = match deckcraft_pdf::export(&pres, &deckcraft_pdf::PdfOptions::default()) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("deckcraft-pdf failed to export pdf: {e}");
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
        "ok slides={} pdf_bytes={} parse_ms={:.1} render_and_pdf_ms={:.1} total_ms={:.1}",
        slide_count,
        pdf_bytes.len(),
        parse_ms,
        pdf_ms,
        total_ms
    );
    ExitCode::SUCCESS
}
