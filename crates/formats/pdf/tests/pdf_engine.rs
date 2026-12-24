//! Integration tests against real PDFium (`vendor/pdfium/lib/libpdfium.so`).

use omniview_document_registry::FormatFactory;
use omniview_document_security::SecurityLimits;
use omniview_format_pdf::{
    ANNOTATION_COLOR_PRESETS, PdfAnnotationKind, PdfError, PdfFormatFactory, PdfLinkTarget,
    PdfRectPt, PdfRenderedPage, PdfSession, SelectionMode, is_pdf_magic, locate_pdfium_library,
    parse_page_spec, pdf_point_to_screen_norm, screen_norm_to_pdf_point,
};

/// Builds a minimal valid 2-page PDF with text, metadata, an outline bookmark, and an HTTPS link.
fn build_sample_pdf() -> Vec<u8> {
    let mut pdf = Vec::new();
    let mut offsets: Vec<usize> = vec![0];

    pdf.extend_from_slice(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n");

    let mut push_obj = |num: usize, body: &[u8]| {
        while offsets.len() <= num {
            offsets.push(0);
        }
        offsets[num] = pdf.len();
        pdf.extend_from_slice(format!("{num} 0 obj\n").as_bytes());
        pdf.extend_from_slice(body);
        pdf.extend_from_slice(b"\nendobj\n");
    };

    push_obj(1, b"<< /Type /Catalog /Pages 2 0 R /Outlines 8 0 R >>");
    push_obj(2, b"<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 >>");
    push_obj(
        3,
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R /Annots [10 0 R] >>",
    );
    push_obj(4, b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    let stream1 = b"BT /F1 24 Tf 72 720 Td (Hello OmniView PDF) Tj 0 -36 Td /F1 12 Tf (Page one search target.) Tj ET";
    push_obj(
        5,
        format!(
            "<< /Length {} >>\nstream\n{}\nendstream",
            stream1.len(),
            std::str::from_utf8(stream1).expect("ascii")
        )
        .as_bytes(),
    );
    push_obj(
        6,
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 4 0 R >> >> /Contents 7 0 R >>",
    );
    let stream2 = b"BT /F1 18 Tf 72 740 Td (Second Page Bookmark) Tj ET";
    push_obj(
        7,
        format!(
            "<< /Length {} >>\nstream\n{}\nendstream",
            stream2.len(),
            std::str::from_utf8(stream2).expect("ascii")
        )
        .as_bytes(),
    );
    push_obj(
        8,
        b"<< /Type /Outlines /First 9 0 R /Last 9 0 R /Count 1 >>",
    );
    push_obj(
        9,
        b"<< /Title (Chapter Two) /Parent 8 0 R /Dest [6 0 R /Fit] >>",
    );
    push_obj(
        10,
        b"<< /Type /Annot /Subtype /Link /Rect [72 680 260 700] /Border [0 0 0] /A << /Type /Action /S /URI /URI (https://example.org) >> >>",
    );
    push_obj(
        11,
        b"<< /Title (OmniView Fixture) /Author (Test Suite) /Subject (PDF Engine Verification) >>",
    );

    let xref_pos = pdf.len();
    let count = offsets.len();
    pdf.extend_from_slice(format!("xref\n0 {count}\n0000000000 65535 f \n").as_bytes());
    for off in offsets.iter().skip(1) {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {count} /Root 1 0 R /Info 11 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n"
        )
        .as_bytes(),
    );
    pdf
}

#[test]
fn sniffs_pdf_magic_and_extension() {
    let factory = PdfFormatFactory;
    assert!(is_pdf_magic(b"%PDF-1.7\n"));
    assert!(!is_pdf_magic(b"# Markdown"));
    assert!(factory.matches(b"%PDF-1.4", None));
    assert!(factory.matches(b"plain", Some("PDF")));
    assert!(!factory.matches(b"plain", Some("md")));
}

#[test]
fn rotation_coordinate_transforms_round_trip() {
    let (w, h) = (612.0, 792.0);
    for rot in [0u16, 90, 180, 270] {
        for (px, py) in [(72.0_f32, 720.0_f32), (300.0, 400.0), (520.0, 120.0)] {
            let [nx, ny] = pdf_point_to_screen_norm(px, py, w, h, rot);
            let (rx, ry) = screen_norm_to_pdf_point(nx, ny, w, h, rot);
            assert!((rx - px).abs() < 0.05, "rot={rot} rx={rx} px={px}");
            assert!((ry - py).abs() < 0.05, "rot={rot} ry={ry} py={py}");
        }
    }
}

#[test]
fn opens_renders_searches_and_reads_links_with_pdfium() {
    if locate_pdfium_library().is_none() {
        panic!(
            "expected PDFium library (vendor/pdfium/lib/libpdfium.so or vendor/pdfium/bin/pdfium.dll) to be present for PDF integration test"
        );
    }

    let bytes = build_sample_pdf();
    let session = PdfSession::open_bytes(
        bytes,
        "fixture.pdf".to_owned(),
        None,
        SecurityLimits::default(),
    )
    .expect("open valid fixture PDF");

    let info = session.info();
    assert_eq!(info.page_count, 2);
    assert_eq!(info.title.as_deref(), Some("OmniView Fixture"));
    assert_eq!(info.author.as_deref(), Some("Test Suite"));
    assert_eq!(info.outline.len(), 1);
    assert_eq!(info.outline[0].title, "Chapter Two");
    assert_eq!(info.outline[0].page_index, Some(1));

    let rendered = session.render_page(0, 100, 0).expect("render page 1");
    assert!(rendered.width > 0 && rendered.height > 0);
    assert_eq!(
        rendered.bgra.len(),
        (rendered.width * rendered.height * 4) as usize
    );

    let thumb = session.render_thumbnail(1, 140).expect("render thumb 2");
    assert!(thumb.width.max(thumb.height) <= 140);

    let rotated = session.render_page(0, 100, 90).expect("render rotated");
    assert!(rotated.width > rotated.height);

    let p1_text = session.extract_page_text(0).expect("extract text");
    assert!(p1_text.contains("Hello OmniView PDF"));

    let hits = session.search("OmniView").expect("search PDF");
    assert!(!hits.is_empty());
    assert_eq!(hits[0].page_index, 0);
    assert!(!hits[0].rects_pt.is_empty());

    let links = session.page_links(0).expect("page links");
    assert_eq!(links.len(), 1);
    assert_eq!(
        links[0].target,
        PdfLinkTarget::ExternalUrl("https://example.org".to_owned())
    );
}

#[test]
fn rejects_corrupt_pdf_cleanly() {
    if locate_pdfium_library().is_none() {
        return;
    }
    let err = PdfSession::open_bytes(
        b"%PDF-1.4\nnot really a pdf".to_vec(),
        "bad.pdf".to_owned(),
        None,
        SecurityLimits::default(),
    )
    .expect_err("corrupt PDF must fail");
    assert!(matches!(err, PdfError::InvalidDocument(_)));
}

#[test]
fn reopens_second_pdf_after_closing_first() {
    if locate_pdfium_library().is_none() {
        return;
    }
    let bytes = build_sample_pdf();
    {
        let first = PdfSession::open_bytes(
            bytes.clone(),
            "first.pdf".to_owned(),
            None,
            SecurityLimits::default(),
        )
        .expect("open first PDF");
        let p = first.render_page(0, 100, 0).expect("render first");
        assert!(p.width > 0);
    }
    let second = PdfSession::open_bytes(
        bytes,
        "second.pdf".to_owned(),
        None,
        SecurityLimits::default(),
    )
    .expect("open second PDF after closing first");
    let p2 = second.render_page(1, 120, 0).expect("render second");
    assert!(p2.width > 0 && p2.height > 0);
}

/// Counts BGRA pixels that differ between `before` and `after` rendered pages.
fn count_diff_pixels(before: &PdfRenderedPage, after: &PdfRenderedPage) -> usize {
    assert_eq!(before.width, after.width);
    assert_eq!(before.height, after.height);
    before
        .bgra
        .as_chunks::<4>()
        .0
        .iter()
        .zip(after.bgra.as_chunks::<4>().0.iter())
        .filter(|(a, b)| a != b)
        .count()
}

/// Counts pixels inside `rect_pt` (on an unrotated `0°` page) that changed between renders.
fn count_diff_pixels_in_rect(
    before: &PdfRenderedPage,
    after: &PdfRenderedPage,
    page_w_pt: f32,
    page_h_pt: f32,
    rect_pt: PdfRectPt,
    pad_px: i32,
) -> usize {
    let w = before.width as i32;
    let h = before.height as i32;
    let [nx, ny, nw, nh] = rect_pt.to_normalized_rotated(page_w_pt, page_h_pt, 0);
    let x0 = ((nx * w as f32).floor() as i32 - pad_px).clamp(0, w - 1);
    let x1 = (((nx + nw) * w as f32).ceil() as i32 + pad_px).clamp(0, w - 1);
    let y0 = ((ny * h as f32).floor() as i32 - pad_px).clamp(0, h - 1);
    let y1 = (((ny + nh) * h as f32).ceil() as i32 + pad_px).clamp(0, h - 1);
    let mut diff = 0usize;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let idx = ((y * w + x) * 4) as usize;
            if before.bgra[idx..idx + 4] != after.bgra[idx..idx + 4] {
                diff += 1;
            }
        }
    }
    diff
}

#[test]
fn browser_like_text_selection_word_line_and_all_markup_annotations_persist() {
    if locate_pdfium_library().is_none() {
        return;
    }

    let orig_path =
        std::env::temp_dir().join(format!("omniview-pdf-orig-{}.pdf", std::process::id()));
    let saved_path =
        std::env::temp_dir().join(format!("omniview-pdf-saved-{}.pdf", std::process::id()));
    std::fs::write(&orig_path, build_sample_pdf()).expect("write baseline pdf");

    let session = PdfSession::open_path(orig_path.clone(), None, SecurityLimits::default())
        .expect("open baseline PDF");
    let baseline_render = session.render_page(0, 100, 0).expect("baseline render");
    let (pw, ph) = (
        session.info().pages[0].width_pt,
        session.info().pages[0].height_pt,
    );

    // 1. Browser-like character layout, double-click word, triple-click line.
    let layout = session.page_text_layout(0).expect("page text layout");
    let o_idx = layout
        .chars
        .iter()
        .position(|c| c.ch == 'O')
        .expect("find O in OmniView");
    let (ws, we) = layout.word_range_at(o_idx).expect("word range");
    assert_eq!(layout.text_for_range(ws, we), "OmniView");

    let (ls, le) = layout.line_range_at(o_idx).expect("line range");
    let line_text = layout.text_for_range(ls, le);
    assert!(
        line_text.contains("Hello OmniView PDF"),
        "line={line_text:?}"
    );
    let line_rects = layout.line_rects_for_range(ls, le);
    assert_eq!(line_rects.len(), 1);

    // Confirm hit-testing finds a glyph inside its box.
    let mid_x = (layout.chars[o_idx].rect_pt.left + layout.chars[o_idx].rect_pt.right) * 0.5;
    let mid_y = (layout.chars[o_idx].rect_pt.bottom + layout.chars[o_idx].rect_pt.top) * 0.5;
    assert!(layout.nearest_char_index(mid_x, mid_y, 20.0).is_some());

    // Confirm empty Area rectangle returns None (never creates bogus rectangle markup).
    let empty_region = PdfRectPt {
        left: 420.0,
        bottom: 200.0,
        right: 520.0,
        top: 260.0,
    };
    assert!(layout.target_in_rect(0, empty_region).is_none());

    // 2. Shared Text target for line 1, shared Area target for line 2.
    let text_target = layout
        .target_from_char_range(0, ws, we)
        .expect("Text selection target");
    assert_eq!(text_target.mode, SelectionMode::Text);
    assert_eq!(text_target.text, "OmniView");

    let area_region = PdfRectPt {
        left: 60.0,
        bottom: 660.0,
        right: 320.0,
        top: 705.0,
    };
    let area_target = layout
        .target_in_rect(0, area_region)
        .expect("Area selection target");
    assert_eq!(area_target.mode, SelectionMode::Area);
    assert!(
        area_target.text.contains("search target"),
        "area_text={:?}",
        area_target.text
    );

    // 3. Test EVERY markup kind individually against real before/after pixel diffs!
    let yellow = ANNOTATION_COLOR_PRESETS[0].1;
    let green = ANNOTATION_COLOR_PRESETS[1].1;
    let blue = ANNOTATION_COLOR_PRESETS[2].1;
    let orange = ANNOTATION_COLOR_PRESETS[4].1;
    let red = ANNOTATION_COLOR_PRESETS[6].1;

    let markup_cases = [
        (PdfAnnotationKind::Highlight, yellow),
        (PdfAnnotationKind::Underline, blue),
        (PdfAnnotationKind::Strikeout, red),
        (PdfAnnotationKind::Squiggly, orange),
    ];

    for (kind, color) in markup_cases {
        for target in [&text_target, &area_target] {
            let isolated =
                PdfSession::open_path(orig_path.clone(), None, SecurityLimits::default())
                    .expect("open isolated PDF");
            let before = isolated.render_page(0, 100, 0).expect("render before");
            isolated
                .apply_markup(target, kind, color)
                .expect("apply markup");
            let after = isolated.render_page(0, 100, 0).expect("render after");
            let changed =
                count_diff_pixels_in_rect(&before, &after, pw, ph, target.line_rects_pt[0], 16);
            assert!(
                changed > 20,
                "{kind:?} in {:?} mode rendered {changed} pixels (expected > 20)",
                target.mode
            );

            // Save & reopen and confirm rendered pixels persist!
            let tmp_case = std::env::temp_dir().join(format!(
                "omniview-pdf-case-{kind:?}-{:?}-{}.pdf",
                target.mode,
                std::process::id()
            ));
            isolated.save_as(&tmp_case).expect("save isolated");
            let reopened_case =
                PdfSession::open_path(tmp_case.clone(), None, SecurityLimits::default())
                    .expect("reopen isolated");
            let after_reopen = reopened_case
                .render_page(0, 100, 0)
                .expect("render reopened");
            let changed_reopen = count_diff_pixels_in_rect(
                &before,
                &after_reopen,
                pw,
                ph,
                target.line_rects_pt[0],
                16,
            );
            assert!(
                changed_reopen > 20,
                "{kind:?} in {:?} mode lost appearance after reopen ({changed_reopen} px)",
                target.mode
            );
            let _ = std::fs::remove_file(&tmp_case);
        }
    }

    // 4. Combined session: 4 markups + Sticky Note + FreeText (Add Text).
    session
        .apply_markup(&text_target, PdfAnnotationKind::Highlight, yellow)
        .expect("highlight");
    session
        .apply_markup(&area_target, PdfAnnotationKind::Underline, blue)
        .expect("underline");
    session
        .apply_markup(&area_target, PdfAnnotationKind::Strikeout, red)
        .expect("strikeout");
    session
        .apply_markup(&area_target, PdfAnnotationKind::Squiggly, orange)
        .expect("squiggly");

    let note_rect = PdfRectPt {
        left: 420.0,
        bottom: 700.0,
        right: 444.0,
        top: 724.0,
    };
    let after_note = session
        .add_annotation(
            0,
            PdfAnnotationKind::TextNote,
            vec![note_rect],
            "Initial note".to_owned(),
            green,
        )
        .expect("sticky note");

    // Verify FreeText renders coloured text WITHOUT filling the whole bounding box solid.
    let freetext_rect = PdfRectPt {
        left: 72.0,
        bottom: 540.0,
        right: 320.0,
        top: 580.0,
    };
    let after_ft = session
        .add_annotation_with_style(
            0,
            PdfAnnotationKind::FreeText,
            vec![freetext_rect],
            "Added Page Text".to_owned(),
            red,
            Some(18.0),
        )
        .expect("add FreeText");
    assert_eq!(after_ft.len(), 6);

    let after_all_render = session.render_page(0, 100, 0).expect("render all annots");
    let total_changed = count_diff_pixels(&baseline_render, &after_all_render);
    assert!(
        total_changed > 800,
        "expected visible combined annotations, got {total_changed} px"
    );
    let ft_changed = count_diff_pixels_in_rect(
        &baseline_render,
        &after_all_render,
        pw,
        ph,
        freetext_rect,
        4,
    );
    assert!(
        ft_changed > 100 && ft_changed < 12_000,
        "FreeText should render crisp text without solid box fill (got {ft_changed} px)"
    );

    // 5. Verify Highlight renders true YELLOW in native BGRA byte order (R > 240, G > 200, B < 210)
    //    AND preserves dark text pixels inside the highlighted word (Multiply blend).
    let hl_r = text_target.line_rects_pt[0];
    let w = baseline_render.width as i32;
    let h = baseline_render.height as i32;
    let [nx, ny, nw, nh] = hl_r.to_normalized_rotated(pw, ph, 0);
    let mut dark_before = 0usize;
    let mut dark_after = 0usize;
    let mut yellow_bgra_px = 0usize;
    for y in (ny * h as f32).floor() as i32..=((ny + nh) * h as f32).ceil() as i32 {
        for x in (nx * w as f32).floor() as i32..=((nx + nw) * w as f32).ceil() as i32 {
            let idx = ((y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) * 4) as usize;
            let b = &baseline_render.bgra[idx..idx + 4];
            let a = &after_all_render.bgra[idx..idx + 4];
            if b[2] < 80 && b[1] < 80 && b[0] < 80 {
                dark_before += 1;
                if a[2] < 80 && a[1] < 80 && a[0] < 80 {
                    dark_after += 1;
                }
            }
            // In BGRA: a[0]=B, a[1]=G, a[2]=R, a[3]=A. Yellow has R > 240, G > 200, B < 210.
            if a[2] > 240 && a[1] > 200 && a[0] < 210 {
                yellow_bgra_px += 1;
            }
        }
    }
    assert!(
        dark_before > 50 && dark_after > 50,
        "dark text must stay legible"
    );
    assert!(
        yellow_bgra_px > 50,
        "Yellow highlight must output true Yellow in BGRA (R>240, G>200, B<210); got {yellow_bgra_px} px — check set_reverse_byte_order(false)!"
    );

    // 6. Edit Sticky Note text & colour, and edit FreeText text/colour/font-size.
    let note_idx = after_note.last().unwrap().annot_index;
    let updated_note = session
        .update_annotation(
            0,
            note_idx,
            Some("Updated review note".to_owned()),
            Some(blue),
        )
        .expect("update note");
    let edited_note = updated_note
        .iter()
        .find(|a| a.contents == "Updated review note")
        .expect("edited note present");
    assert_eq!(
        edited_note.color_rgba.map(|c| [c[0], c[1], c[2]]),
        Some([blue[0], blue[1], blue[2]])
    );

    let ft_idx = updated_note
        .iter()
        .find(|a| a.kind == "FreeText")
        .expect("find FreeText")
        .annot_index;
    let moved_ft_rect = PdfRectPt {
        left: 140.0,
        bottom: 430.0,
        right: 430.0,
        top: 500.0,
    };
    let updated_ft = session
        .update_annotation_full(
            0,
            ft_idx,
            Some("Edited Page Text".to_owned()),
            Some(blue),
            Some(22.0),
            Some(moved_ft_rect),
        )
        .expect("update FreeText");
    let edited_ft = updated_ft
        .iter()
        .find(|a| a.kind == "FreeText")
        .expect("edited FreeText");
    assert_eq!(edited_ft.contents, "Edited Page Text");
    assert_eq!(edited_ft.font_size_pt, Some(22.0));
    assert!((edited_ft.rect_pt.left - moved_ft_rect.left).abs() < 2.0);
    assert!((edited_ft.rect_pt.right - moved_ft_rect.right).abs() < 2.0);

    // 7. Confirm rotated rendering also shows annotations properly.
    let rot_base = PdfSession::open_path(orig_path.clone(), None, SecurityLimits::default())
        .expect("open baseline for rotation")
        .render_page(0, 100, 90)
        .expect("render baseline rot90");
    let rot_annot = session.render_page(0, 100, 90).expect("render annot rot90");
    assert!(count_diff_pixels(&rot_base, &rot_annot) > 500);

    // 8. Save As to a new file and confirm persistence on reopen (original untouched!).
    session.save_as(&saved_path).expect("save annotated pdf");
    let reopened = PdfSession::open_path(saved_path.clone(), None, SecurityLimits::default())
        .expect("reopen saved pdf");
    assert_eq!(reopened.info().annotations.len(), 6);
    assert!(
        reopened
            .info()
            .annotations
            .iter()
            .any(|a| a.contents == "Updated review note")
    );
    let hl_saved = reopened
        .info()
        .annotations
        .iter()
        .find(|a| a.kind == "Highlight")
        .expect("highlight persisted");
    assert_eq!(
        hl_saved.color_rgba.map(|c| [c[0], c[1], c[2]]),
        Some([yellow[0], yellow[1], yellow[2]])
    );
    let ft_saved = reopened
        .info()
        .annotations
        .iter()
        .find(|a| a.kind == "FreeText")
        .expect("FreeText persisted");
    assert_eq!(ft_saved.contents, "Edited Page Text");
    assert_eq!(ft_saved.font_size_pt, Some(22.0));
    assert!((ft_saved.rect_pt.left - moved_ft_rect.left).abs() < 2.0);
    assert!((ft_saved.rect_pt.top - moved_ft_rect.top).abs() < 2.0);
    let reopened_render = reopened.render_page(0, 100, 0).expect("render reopened");
    assert!(count_diff_pixels(&baseline_render, &reopened_render) > 800);

    // 9. Discard simulation: reopening original baseline shows 0 annotations.
    let baseline = PdfSession::open_path(orig_path.clone(), None, SecurityLimits::default())
        .expect("reopen baseline");
    assert_eq!(baseline.info().annotations.len(), 0);

    // 10. Delete an annotation on the saved doc and confirm count drops.
    let first_idx = reopened.info().annotations[0].annot_index;
    let remaining = reopened
        .delete_annotation(0, first_idx)
        .expect("delete annotation");
    assert_eq!(remaining.len(), 5);

    let _ = std::fs::remove_file(&orig_path);
    let _ = std::fs::remove_file(&saved_path);
}

#[test]
fn parses_page_ranges_strictly() {
    assert_eq!(
        parse_page_spec("1, 3-5, 2", 6).unwrap(),
        vec![0, 2, 3, 4, 1]
    );
    assert_eq!(parse_page_spec("4-2", 5).unwrap(), vec![3, 2, 1]);
    assert!(parse_page_spec("", 5).is_err());
    assert!(parse_page_spec("0", 5).is_err());
    assert!(parse_page_spec("1-9", 5).is_err());
    assert!(parse_page_spec("abc", 5).is_err());
}

#[test]
fn ink_square_annotations_and_page_ops_work_with_pdfium() {
    if locate_pdfium_library().is_none() {
        return;
    }

    let pid = std::process::id();
    let src_path = std::env::temp_dir().join(format!("omniview-d3-src-{pid}.pdf"));
    let exported_path = std::env::temp_dir().join(format!("omniview-d3-exp-{pid}.pdf"));
    let merged_path = std::env::temp_dir().join(format!("omniview-d3-mrg-{pid}.pdf"));
    std::fs::write(&src_path, build_sample_pdf()).expect("write source");

    let session = PdfSession::open_path(src_path.clone(), None, SecurityLimits::default())
        .expect("open source");
    let before = session.render_page(0, 100, 0).expect("render before");

    // 1. Add Square (Rectangle) and Ink freehand stroke annotations.
    let blue = ANNOTATION_COLOR_PRESETS[2].1;
    let red = ANNOTATION_COLOR_PRESETS[6].1;
    session
        .add_annotation(
            0,
            PdfAnnotationKind::Square,
            vec![PdfRectPt {
                left: 80.0,
                bottom: 500.0,
                right: 260.0,
                top: 600.0,
            }],
            String::new(),
            blue,
        )
        .expect("add square");
    let after_ink = session
        .add_ink_annotation(
            0,
            vec![
                (100.0, 350.0),
                (160.0, 420.0),
                (240.0, 360.0),
                (310.0, 430.0),
            ],
            red,
            3.0,
        )
        .expect("add ink");
    assert_eq!(after_ink.len(), 2);

    let after = session.render_page(0, 100, 0).expect("render after shapes");
    assert!(
        count_diff_pixels(&before, &after) > 500,
        "Square + Ink must render visibly"
    );

    // 2. Non-destructive Extract + Reorder + Permanent Rotate (+90° on page 2 moved first).
    session
        .export_pages(vec![1, 0], vec![90, 0], &exported_path)
        .expect("export reordered + rotated");
    let exported = PdfSession::open_path(exported_path.clone(), None, SecurityLimits::default())
        .expect("reopen exported");
    assert_eq!(exported.info().page_count, 2);
    let p0_text = exported.extract_page_text(0).expect("p0 text");
    assert!(
        p0_text.contains("Second Page Bookmark"),
        "reordered first page should be original page 2 (got {p0_text:?})"
    );
    let p0_rot = exported.render_page(0, 100, 0).expect("render rotated p0");
    assert!(
        p0_rot.width > p0_rot.height,
        "permanent +90° rotation must make portrait page landscape"
    );

    // 3. Merge source (2 pages) + exported (2 pages) = 4 pages.
    session
        .merge_with_paths(vec![exported_path.clone()], &merged_path)
        .expect("merge PDFs");
    let merged = PdfSession::open_path(merged_path.clone(), None, SecurityLimits::default())
        .expect("reopen merged");
    assert_eq!(merged.info().page_count, 4);

    // Original file untouched!
    let untouched = PdfSession::open_path(src_path.clone(), None, SecurityLimits::default())
        .expect("reopen untouched original");
    assert_eq!(untouched.info().page_count, 2);
    assert_eq!(untouched.info().annotations.len(), 0);

    let _ = std::fs::remove_file(&src_path);
    let _ = std::fs::remove_file(&exported_path);
    let _ = std::fs::remove_file(&merged_path);
}

#[test]
fn sticky_note_color_persists_and_undo_redo_snapshots_restore_exact_state() {
    if locate_pdfium_library().is_none() {
        eprintln!("skipping real PDFium test: libpdfium not available");
        return;
    }

    let tmp_dir = std::env::temp_dir();
    let src_path = tmp_dir.join(format!("omniview-undo-src-{}.pdf", std::process::id()));
    let saved_path = tmp_dir.join(format!("omniview-undo-saved-{}.pdf", std::process::id()));
    std::fs::write(&src_path, build_sample_pdf()).expect("write src pdf");

    let session =
        PdfSession::open_path(src_path.clone(), None, SecurityLimits::default()).expect("open");
    let baseline_bytes = session.save_bytes().expect("snapshot baseline bytes");
    let baseline_render = session.render_page(0, 100, 0).expect("baseline render");

    // 1. Add a Red sticky note (must persist Red `/C`, NOT hardcoded PDFium yellow!).
    let red = [0xFF, 0x77, 0x77, 0xFF];
    let note_rect = PdfRectPt {
        left: 120.0,
        bottom: 620.0,
        right: 144.0,
        top: 644.0,
    };
    let after_add = session
        .add_annotation(
            0,
            PdfAnnotationKind::TextNote,
            vec![note_rect],
            "Check this clause".to_owned(),
            red,
        )
        .expect("add red sticky note");
    assert_eq!(after_add.len(), 1);
    assert_eq!(after_add[0].kind, "Text");
    assert_eq!(
        after_add[0].color_rgba.map(|c| [c[0], c[1], c[2]]),
        Some([red[0], red[1], red[2]]),
        "sticky note colour must reflect persisted /C entry, not hardcoded PDFium yellow"
    );

    // Save As + reopen and verify Red sticky note `/C` survives round-trip.
    session.save_as(&saved_path).expect("save sticky note pdf");
    let reopened = PdfSession::open_path(saved_path.clone(), None, SecurityLimits::default())
        .expect("reopen saved sticky note pdf");
    assert_eq!(reopened.info().annotations.len(), 1);
    assert_eq!(reopened.info().annotations[0].contents, "Check this clause");
    let saved_col = reopened.info().annotations[0]
        .color_rgba
        .expect("persisted /C color");
    assert!(
        saved_col[0].abs_diff(red[0]) <= 2
            && saved_col[1].abs_diff(red[1]) <= 2
            && saved_col[2].abs_diff(red[2]) <= 2,
        "reopened sticky note colour {saved_col:?} must match Red {red:?}"
    );

    // 2. Snapshot-based Undo/Redo via `save_bytes` / `replace_bytes`.
    let after_add_bytes = session.save_bytes().expect("snapshot after add");
    let undone = session
        .replace_bytes(baseline_bytes)
        .expect("undo via replace_bytes");
    assert_eq!(undone.len(), 0);
    let undone_render = session.render_page(0, 100, 0).expect("render after undo");
    assert_eq!(count_diff_pixels(&baseline_render, &undone_render), 0);

    let redone = session
        .replace_bytes(after_add_bytes)
        .expect("redo via replace_bytes");
    assert_eq!(redone.len(), 1);
    assert_eq!(redone[0].contents, "Check this clause");
    let redone_col = redone[0].color_rgba.expect("redone /C color");
    assert!(
        redone_col[0].abs_diff(red[0]) <= 2
            && redone_col[1].abs_diff(red[1]) <= 2
            && redone_col[2].abs_diff(red[2]) <= 2,
        "redone sticky note colour {redone_col:?} must match Red {red:?}"
    );

    let _ = std::fs::remove_file(&src_path);
    let _ = std::fs::remove_file(&saved_path);
}
