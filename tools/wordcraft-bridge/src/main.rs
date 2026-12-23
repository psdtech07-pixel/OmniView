//! Minimal headless DOCX -> PDF helper binary for OmniView's DOCX Original view.
//!
//! Uses only `wordcraft-docx` + `wordcraft-layout` + `wordcraft-fonts` +
//! `wordcraft-pdf` (zero UI, zero editing, zero undo/redo, zero MCP/Zotero).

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
        eprintln!("usage: wordcraft-bridge <input.docx> <output.pdf>");
        return ExitCode::from(2);
    };
    let output_path = PathBuf::from(output);

    let t0 = Instant::now();
    let bytes = match fs::read(&input) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("failed to read input docx: {e}");
            return ExitCode::FAILURE;
        }
    };

    let t_parse = Instant::now();
    let doc = match wordcraft_docx::read(&bytes) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("wordcraft-docx failed to parse document: {e}");
            return ExitCode::FAILURE;
        }
    };
    let parse_ms = t_parse.elapsed().as_secs_f64() * 1000.0;

    let t_pdf = Instant::now();
    let (pdf_bytes, lay) = match wordcraft_pdf::export_and_layout(&doc, &wordcraft_pdf::PdfOptions::default()) {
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
