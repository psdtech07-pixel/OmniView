//! UI-independent spreadsheet reader for CSV, TSV, XLSX, and ODS with CSV export.
//!
//! Pure safe Rust (`unsafe_code = "deny"`). Enforces `omniview-document-security` limits
//! (Zip Slip, decompression bombs, XML depth, DOCTYPE/DTD blocking, and cell/repeat caps).
//! **Formula policy:** displays cached values alongside raw formula expressions without
//! falsely claiming to recalculate formulas.

mod zip_reader;

use std::collections::HashMap;
use std::io::Read;
use std::sync::Arc;

use omniview_core::{AppError, ErrorCategory, Result};
use omniview_document_jobs::CancellationToken;
use omniview_document_model::{
    DocumentCapabilities, DocumentMetadata, FormatId, OpenedDocument, SearchMatch,
};
use omniview_document_registry::FormatFactory;
use omniview_document_security::{SecurityLimits, check_document_size};
use omniview_document_source::DocumentSource;
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::zip_reader::{ZipError, index_zip, read_entry_utf8};

const MAX_SHEET_ROWS: usize = 50_000;
const MAX_SHEET_COLS: usize = 512;
const MAX_ODS_REPEAT: usize = 128;

/// Spreadsheet source format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpreadsheetKind {
    Csv,
    Tsv,
    Xlsx,
    Ods,
}

impl SpreadsheetKind {
    pub fn from_extension(ext: Option<&str>) -> Option<Self> {
        match ext.map(|e| e.to_ascii_lowercase()).as_deref() {
            Some("csv") => Some(Self::Csv),
            Some("tsv") => Some(Self::Tsv),
            Some("xlsx" | "xlsm") => Some(Self::Xlsx),
            Some("ods") => Some(Self::Ods),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Tsv => "TSV",
            Self::Xlsx => "XLSX",
            Self::Ods => "ODS",
        }
    }
}

/// Single spreadsheet cell distinguishing cached display value from formula expression.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CellData {
    pub value: String,
    pub formula: Option<String>,
}

/// Parsed worksheet ready for virtualized grid presentation.
#[derive(Debug, Clone, Default)]
pub struct SheetData {
    pub name: String,
    pub rows: Vec<Vec<CellData>>,
    pub col_count: usize,
    pub frozen_rows: usize,
    pub frozen_cols: usize,
}

impl SheetData {
    pub fn cell(&self, row: usize, col: usize) -> Option<&CellData> {
        self.rows.get(row)?.get(col)
    }

    /// Exports this worksheet as RFC-4180 CSV text.
    pub fn to_csv(&self) -> String {
        let mut out = String::new();
        for row in &self.rows {
            for (c_idx, cell) in row.iter().enumerate() {
                if c_idx > 0 {
                    out.push(',');
                }
                let v = &cell.value;
                if v.contains([',', '"', '\n', '\r']) {
                    out.push('"');
                    out.push_str(&v.replace('"', "\"\""));
                    out.push('"');
                } else {
                    out.push_str(v);
                }
            }
            out.push('\n');
        }
        out
    }

    /// Searches cells case-insensitively returning `(row, col)` coordinates (capped at 500 hits).
    pub fn search(&self, query: &str) -> Vec<(usize, usize)> {
        let needle = query.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
        let mut hits = Vec::new();
        for (r_idx, row) in self.rows.iter().enumerate() {
            for (c_idx, cell) in row.iter().enumerate() {
                if cell.value.to_ascii_lowercase().contains(&needle)
                    || cell
                        .formula
                        .as_deref()
                        .is_some_and(|f| f.to_ascii_lowercase().contains(&needle))
                {
                    hits.push((r_idx, c_idx));
                    if hits.len() >= 500 {
                        return hits;
                    }
                }
            }
        }
        hits
    }
}

/// Converts a 0-based column index into Excel-style letters (`0 -> A`, `25 -> Z`, `26 -> AA`).
pub fn col_label(mut index: usize) -> String {
    let mut chars = Vec::new();
    loop {
        chars.push((b'A' + (index % 26) as u8) as char);
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    chars.into_iter().rev().collect()
}

/// Parses an Excel cell reference like `"BC42"` into 0-based `(row, col)`.
pub fn parse_cell_ref(r: &str) -> Option<(usize, usize)> {
    let mut col = 0usize;
    let mut digits_start = 0usize;
    for (i, ch) in r.char_indices() {
        if ch.is_ascii_alphabetic() {
            col = col.checked_mul(26)?.checked_add(
                (ch.to_ascii_uppercase() as u8)
                    .checked_sub(b'A')?
                    .checked_add(1)? as usize,
            )?;
            digits_start = i + 1;
        } else {
            break;
        }
    }
    if digits_start == 0 || digits_start >= r.len() {
        return None;
    }
    let row_1: usize = r[digits_start..].parse().ok()?;
    Some((row_1.checked_sub(1)?, col.checked_sub(1)?))
}

/// Loaded multi-sheet workbook / table.
#[derive(Debug, Clone)]
pub struct SpreadsheetDocument {
    pub kind: SpreadsheetKind,
    pub sheets: Vec<SheetData>,
    pub metadata: DocumentMetadata,
}

impl SpreadsheetDocument {
    pub fn from_source(source: &dyn DocumentSource, limits: &SecurityLimits) -> Result<Self> {
        if let Some(len) = source.byte_len() {
            check_document_size(limits, len)?;
        }
        let mut reader = source.open_read()?;
        let mut buf = Vec::new();
        reader
            .by_ref()
            .take(limits.max_document_bytes.saturating_add(1))
            .read_to_end(&mut buf)
            .map_err(|e| {
                AppError::new(
                    ErrorCategory::Io,
                    "read_spreadsheet",
                    format!("failed to read spreadsheet: {e}"),
                )
            })?;
        check_document_size(limits, buf.len() as u64)?;
        let kind = sniff_spreadsheet_kind(&buf)
            .or_else(|| SpreadsheetKind::from_extension(source.extension_hint()))
            .ok_or_else(|| {
                AppError::new(
                    ErrorCategory::UnsupportedFormat,
                    "open_spreadsheet",
                    "unsupported spreadsheet extension",
                )
            })?;

        let sheets = match kind {
            SpreadsheetKind::Csv => {
                let text = String::from_utf8_lossy(&buf);
                let name = source.display_name().to_owned();
                vec![parse_delimited(&text, ',', name)]
            }
            SpreadsheetKind::Tsv => {
                let text = String::from_utf8_lossy(&buf);
                let name = source.display_name().to_owned();
                vec![parse_delimited(&text, '\t', name)]
            }
            SpreadsheetKind::Xlsx => parse_xlsx(&buf, limits)?,
            SpreadsheetKind::Ods => parse_ods(&buf, limits)?,
        };

        let metadata = DocumentMetadata {
            title: Some(source.display_name().to_owned()),
            byte_len: Some(buf.len() as u64),
            page_count: Some(sheets.len()),
            ..Default::default()
        };
        Ok(Self {
            kind,
            sheets,
            metadata,
        })
    }
}

impl OpenedDocument for SpreadsheetDocument {
    fn format_id(&self) -> FormatId {
        "spreadsheet"
    }

    fn metadata(&self) -> &DocumentMetadata {
        &self.metadata
    }

    fn capabilities(&self) -> DocumentCapabilities {
        DocumentCapabilities {
            tabular: true,
            searchable: true,
            selectable_text: true,
            ..Default::default()
        }
    }

    fn search(&self, query: &str) -> Result<Vec<SearchMatch>> {
        let mut out = Vec::new();
        for (s_idx, sheet) in self.sheets.iter().enumerate() {
            for (r, c) in sheet.search(query) {
                let excerpt = sheet
                    .cell(r, c)
                    .map(|cd| format!("{} {}{}: {}", sheet.name, col_label(c), r + 1, cd.value))
                    .unwrap_or_default();
                out.push(SearchMatch {
                    page_index: Some(s_idx),
                    excerpt,
                    byte_offset: None,
                });
                if out.len() >= 200 {
                    return Ok(out);
                }
            }
        }
        Ok(out)
    }
}

/// RFC-4180 CSV/TSV parser supporting quoted fields, escaped `""`, and CRLF/LF newlines.
pub fn parse_delimited(text: &str, delim: char, name: String) -> SheetData {
    let input = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let mut rows: Vec<Vec<CellData>> = Vec::new();
    let mut current_row: Vec<CellData> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = input.chars().peekable();
    let mut max_cols = 0usize;

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(ch);
            }
        } else if ch == '"' && field.is_empty() {
            in_quotes = true;
        } else if ch == delim {
            if current_row.len() < MAX_SHEET_COLS {
                current_row.push(CellData {
                    value: std::mem::take(&mut field),
                    formula: None,
                });
            } else {
                field.clear();
            }
        } else if ch == '\n' || ch == '\r' {
            if ch == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            if current_row.len() < MAX_SHEET_COLS {
                current_row.push(CellData {
                    value: std::mem::take(&mut field),
                    formula: None,
                });
            } else {
                field.clear();
            }
            max_cols = max_cols.max(current_row.len());
            rows.push(std::mem::take(&mut current_row));
            if rows.len() >= MAX_SHEET_ROWS {
                break;
            }
        } else {
            field.push(ch);
        }
    }

    if (!field.is_empty() || !current_row.is_empty()) && rows.len() < MAX_SHEET_ROWS {
        if current_row.len() < MAX_SHEET_COLS {
            current_row.push(CellData {
                value: field,
                formula: None,
            });
        }
        max_cols = max_cols.max(current_row.len());
        rows.push(current_row);
    }

    SheetData {
        name,
        rows,
        col_count: max_cols,
        frozen_rows: 0,
        frozen_cols: 0,
    }
}

fn map_zip_err(err: ZipError) -> AppError {
    let cat = match &err {
        ZipError::SecurityLimit(_) => ErrorCategory::SecurityLimit,
        _ => ErrorCategory::MalformedDocument,
    };
    AppError::new(cat, "read_spreadsheet_archive", err.to_string())
}

fn xml_guard_check(depth: usize, limits: &SecurityLimits) -> Result<()> {
    if depth > limits.max_xml_depth {
        return Err(AppError::new(
            ErrorCategory::SecurityLimit,
            "parse_spreadsheet_xml",
            "XML nesting exceeds configured security limit",
        ));
    }
    Ok(())
}

fn reject_dtd() -> AppError {
    AppError::new(
        ErrorCategory::SecurityLimit,
        "parse_spreadsheet_xml",
        "XML DOCTYPE/DTD declarations are blocked against XXE",
    )
}

fn parse_xlsx(bytes: &[u8], limits: &SecurityLimits) -> Result<Vec<SheetData>> {
    let entries = index_zip(bytes, limits).map_err(map_zip_err)?;
    let shared_strings = if let Some(ss) = entries.get("xl/sharedStrings.xml") {
        let xml = read_entry_utf8(bytes, ss, limits).map_err(map_zip_err)?;
        parse_xlsx_shared_strings(&xml, limits)?
    } else {
        Vec::new()
    };

    let rels = if let Some(re) = entries.get("xl/_rels/workbook.xml.rels") {
        let xml = read_entry_utf8(bytes, re, limits).map_err(map_zip_err)?;
        parse_xlsx_rels(&xml, limits)?
    } else {
        HashMap::new()
    };

    let wb_entry = entries.get("xl/workbook.xml").ok_or_else(|| {
        AppError::new(
            ErrorCategory::MalformedDocument,
            "parse_xlsx",
            "missing xl/workbook.xml",
        )
    })?;
    let wb_xml = read_entry_utf8(bytes, wb_entry, limits).map_err(map_zip_err)?;
    let sheet_specs = parse_xlsx_workbook(&wb_xml, &rels, limits)?;

    let mut sheets = Vec::with_capacity(sheet_specs.len());
    for (name, path) in sheet_specs {
        let Some(entry) = entries.get(&path) else {
            continue;
        };
        let sheet_xml = read_entry_utf8(bytes, entry, limits).map_err(map_zip_err)?;
        sheets.push(parse_xlsx_sheet(&sheet_xml, name, &shared_strings, limits)?);
    }

    if sheets.is_empty() {
        return Err(AppError::new(
            ErrorCategory::MalformedDocument,
            "parse_xlsx",
            "workbook contains no readable worksheets",
        ));
    }
    Ok(sheets)
}

fn parse_xlsx_shared_strings(xml: &str, limits: &SecurityLimits) -> Result<Vec<String>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut out = Vec::new();
    let mut in_si = false;
    let mut in_t = false;
    let mut current = String::new();
    let mut depth = 0usize;

    loop {
        match reader.read_event() {
            Ok(Event::DocType(_)) => return Err(reject_dtd()),
            Ok(Event::Start(e)) => {
                depth += 1;
                xml_guard_check(depth, limits)?;
                let qn = e.name();
                let name = local_name(qn.as_ref());
                if name == "si" {
                    in_si = true;
                    current.clear();
                } else if in_si && name == "t" {
                    in_t = true;
                }
            }
            Ok(Event::End(e)) => {
                depth = depth.saturating_sub(1);
                let qn = e.name();
                let name = local_name(qn.as_ref());
                if name == "t" {
                    in_t = false;
                } else if name == "si" {
                    in_si = false;
                    out.push(std::mem::take(&mut current));
                }
            }
            Ok(Event::Text(t)) if in_t => {
                current.push_str(&t);
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(AppError::new(
                    ErrorCategory::MalformedDocument,
                    "parse_xlsx_shared_strings",
                    e.to_string(),
                ));
            }
            _ => {}
        }
    }
    Ok(out)
}

fn parse_xlsx_rels(xml: &str, limits: &SecurityLimits) -> Result<HashMap<String, String>> {
    let mut reader = Reader::from_str(xml);
    let mut map = HashMap::new();
    let mut depth = 0usize;
    loop {
        match reader.read_event() {
            Ok(Event::DocType(_)) => return Err(reject_dtd()),
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                let is_rel = local_name(e.name().as_ref()) == "Relationship";
                depth += 1;
                xml_guard_check(depth, limits)?;
                if is_rel {
                    let mut id = None;
                    let mut target = None;
                    for attr in e.attributes().flatten() {
                        match attr.key.as_ref() {
                            "Id" => id = Some(attr.value.into_owned()),
                            "Target" => target = Some(attr.value.into_owned()),
                            _ => {}
                        }
                    }
                    if let (Some(k), Some(mut t)) = (id, target) {
                        t = t.trim_start_matches('/').to_owned();
                        if !t.starts_with("xl/") {
                            t = format!("xl/{t}");
                        }
                        map.insert(k, t);
                    }
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(AppError::new(
                    ErrorCategory::MalformedDocument,
                    "parse_xlsx_rels",
                    e.to_string(),
                ));
            }
            _ => {}
        }
    }
    Ok(map)
}

fn parse_xlsx_workbook(
    xml: &str,
    rels: &HashMap<String, String>,
    limits: &SecurityLimits,
) -> Result<Vec<(String, String)>> {
    let mut reader = Reader::from_str(xml);
    let mut out = Vec::new();
    let mut idx = 1usize;
    let mut depth = 0usize;
    loop {
        match reader.read_event() {
            Ok(Event::DocType(_)) => return Err(reject_dtd()),
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) => {
                depth += 1;
                xml_guard_check(depth, limits)?;
                if local_name(e.name().as_ref()) == "sheet" {
                    let mut name = format!("Sheet{idx}");
                    let mut rid = None;
                    for attr in e.attributes().flatten() {
                        let key = attr.key.as_ref();
                        if key == "name" {
                            name = attr.value.into_owned();
                        } else if local_name(key) == "id" {
                            rid = Some(attr.value.into_owned());
                        }
                    }
                    let path = rid
                        .and_then(|id| rels.get(&id).cloned())
                        .unwrap_or_else(|| format!("xl/worksheets/sheet{idx}.xml"));
                    out.push((name, path));
                    idx += 1;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(AppError::new(
                    ErrorCategory::MalformedDocument,
                    "parse_xlsx_workbook",
                    e.to_string(),
                ));
            }
            _ => {}
        }
    }
    Ok(out)
}

fn parse_pane_attrs(e: &quick_xml::events::BytesStart<'_>) -> Option<(usize, usize)> {
    let mut frozen = false;
    let mut xs = 0usize;
    let mut ys = 0usize;
    for attr in e.attributes().flatten() {
        match attr.key.as_ref() {
            "state" => frozen = attr.value.eq_ignore_ascii_case("frozen"),
            "xSplit" => {
                xs = attr
                    .value
                    .parse::<f32>()
                    .ok()
                    .map(|v| v.round().max(0.0) as usize)
                    .unwrap_or(0);
            }
            "ySplit" => {
                ys = attr
                    .value
                    .parse::<f32>()
                    .ok()
                    .map(|v| v.round().max(0.0) as usize)
                    .unwrap_or(0);
            }
            _ => {}
        }
    }
    frozen.then_some((xs, ys))
}

fn parse_xlsx_sheet(
    xml: &str,
    name: String,
    shared_strings: &[String],
    limits: &SecurityLimits,
) -> Result<SheetData> {
    let mut reader = Reader::from_str(xml);
    let mut rows: Vec<Vec<CellData>> = Vec::new();
    let mut max_cols = 0usize;
    let mut frozen_rows = 0usize;
    let mut frozen_cols = 0usize;

    let mut current_row: Vec<CellData> = Vec::new();
    let mut current_col = 0usize;
    let mut cell_type = String::new();
    let mut in_v = false;
    let mut in_f = false;
    let mut in_is_t = false;
    let mut v_buf = String::new();
    let mut f_buf = String::new();
    let mut is_buf = String::new();
    let mut depth = 0usize;

    loop {
        match reader.read_event() {
            Ok(Event::DocType(_)) => return Err(reject_dtd()),
            Ok(Event::Start(e)) => {
                depth += 1;
                xml_guard_check(depth, limits)?;
                let qn = e.name();
                let tag = local_name(qn.as_ref());
                match tag {
                    "pane" => {
                        if let Some((xs, ys)) = parse_pane_attrs(&e) {
                            frozen_cols = xs;
                            frozen_rows = ys;
                        }
                    }
                    "row" => {
                        current_row.clear();
                        current_col = 0;
                    }
                    "c" => {
                        cell_type.clear();
                        v_buf.clear();
                        f_buf.clear();
                        is_buf.clear();
                        for attr in e.attributes().flatten() {
                            match attr.key.as_ref() {
                                "t" => cell_type = attr.value.into_owned(),
                                "r" => {
                                    if let Some((_ri, ci)) = parse_cell_ref(&attr.value) {
                                        current_col = ci.min(MAX_SHEET_COLS - 1);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    "v" => in_v = true,
                    "f" => in_f = true,
                    "t" => in_is_t = true,
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                if local_name(e.name().as_ref()) == "pane"
                    && let Some((xs, ys)) = parse_pane_attrs(&e)
                {
                    frozen_cols = xs;
                    frozen_rows = ys;
                }
            }
            Ok(Event::End(e)) => {
                depth = depth.saturating_sub(1);
                let qn = e.name();
                let tag = local_name(qn.as_ref());
                match tag {
                    "v" => in_v = false,
                    "f" => in_f = false,
                    "t" => in_is_t = false,
                    "c" => {
                        let val = match cell_type.as_str() {
                            "s" => v_buf
                                .trim()
                                .parse::<usize>()
                                .ok()
                                .and_then(|idx| shared_strings.get(idx).cloned())
                                .unwrap_or_default(),
                            "inlineStr" => is_buf.clone(),
                            "b" => {
                                if v_buf.trim() == "1" {
                                    "TRUE".to_owned()
                                } else {
                                    "FALSE".to_owned()
                                }
                            }
                            _ => v_buf.clone(),
                        };
                        let formula = if f_buf.trim().is_empty() {
                            None
                        } else {
                            Some(format!("={}", f_buf.trim()))
                        };
                        while current_row.len() < current_col {
                            current_row.push(CellData::default());
                        }
                        if current_row.len() < MAX_SHEET_COLS {
                            current_row.push(CellData {
                                value: val,
                                formula,
                            });
                        }
                        current_col += 1;
                    }
                    "row" if rows.len() < MAX_SHEET_ROWS => {
                        max_cols = max_cols.max(current_row.len());
                        rows.push(std::mem::take(&mut current_row));
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(t)) => {
                if in_v {
                    v_buf.push_str(&t);
                } else if in_f {
                    f_buf.push_str(&t);
                } else if in_is_t {
                    is_buf.push_str(&t);
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(AppError::new(
                    ErrorCategory::MalformedDocument,
                    "parse_xlsx_sheet",
                    e.to_string(),
                ));
            }
            _ => {}
        }
    }

    Ok(SheetData {
        name,
        rows,
        col_count: max_cols,
        frozen_rows,
        frozen_cols,
    })
}

fn parse_ods(bytes: &[u8], limits: &SecurityLimits) -> Result<Vec<SheetData>> {
    let entries = index_zip(bytes, limits).map_err(map_zip_err)?;
    let content_entry = entries.get("content.xml").ok_or_else(|| {
        AppError::new(
            ErrorCategory::MalformedDocument,
            "parse_ods",
            "missing content.xml inside ODS archive",
        )
    })?;
    let xml = read_entry_utf8(bytes, content_entry, limits).map_err(map_zip_err)?;

    let mut reader = Reader::from_str(&xml);
    let mut sheets = Vec::new();
    let mut current_sheet: Option<SheetData> = None;
    let mut current_row: Vec<CellData> = Vec::new();
    let mut in_text_p = false;
    let mut cell_text = String::new();
    let mut cell_formula: Option<String> = None;
    let mut cell_repeat = 1usize;
    let mut row_repeat = 1usize;
    let mut depth = 0usize;

    loop {
        match reader.read_event() {
            Ok(Event::DocType(_)) => return Err(reject_dtd()),
            Ok(Event::Start(e)) => {
                depth += 1;
                xml_guard_check(depth, limits)?;
                let qn = e.name();
                let tag = local_name(qn.as_ref());
                match tag {
                    "table" => {
                        let mut name = format!("Sheet{}", sheets.len() + 1);
                        for attr in e.attributes().flatten() {
                            if local_name(attr.key.as_ref()) == "name" {
                                name = attr.value.into_owned();
                            }
                        }
                        current_sheet = Some(SheetData {
                            name,
                            rows: Vec::new(),
                            col_count: 0,
                            frozen_rows: 0,
                            frozen_cols: 0,
                        });
                    }
                    "table-row" => {
                        current_row.clear();
                        row_repeat = 1;
                        for attr in e.attributes().flatten() {
                            if local_name(attr.key.as_ref()) == "number-rows-repeated"
                                && let Ok(n) = attr.value.parse::<usize>()
                            {
                                row_repeat = n.min(MAX_ODS_REPEAT);
                            }
                        }
                    }
                    "table-cell" | "covered-table-cell" => {
                        cell_text.clear();
                        cell_formula = None;
                        cell_repeat = 1;
                        for attr in e.attributes().flatten() {
                            let k = local_name(attr.key.as_ref());
                            if k == "number-columns-repeated"
                                && let Ok(n) = attr.value.parse::<usize>()
                            {
                                cell_repeat = n.min(MAX_ODS_REPEAT);
                            } else if k == "formula" {
                                let clean = attr
                                    .value
                                    .strip_prefix("of:")
                                    .unwrap_or(&attr.value)
                                    .to_owned();
                                cell_formula = Some(clean);
                            }
                        }
                    }
                    "p" if current_sheet.is_some() => in_text_p = true,
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                depth = depth.saturating_sub(1);
                let qn = e.name();
                let tag = local_name(qn.as_ref());
                match tag {
                    "p" => in_text_p = false,
                    "table-cell" | "covered-table-cell" => {
                        let cell = CellData {
                            value: cell_text.clone(),
                            formula: cell_formula.clone(),
                        };
                        let is_empty_repeat = cell.value.is_empty() && cell.formula.is_none();
                        let reps = if is_empty_repeat {
                            cell_repeat.min(16)
                        } else {
                            cell_repeat
                        };
                        for _ in 0..reps {
                            if current_row.len() >= MAX_SHEET_COLS {
                                break;
                            }
                            current_row.push(cell.clone());
                        }
                    }
                    "table-row" => {
                        if let Some(ref mut sheet) = current_sheet {
                            // Trim trailing empty cells generated by ODS sheet padding.
                            while current_row
                                .last()
                                .is_some_and(|c| c.value.is_empty() && c.formula.is_none())
                            {
                                current_row.pop();
                            }
                            if !current_row.is_empty() {
                                for _ in 0..row_repeat {
                                    if sheet.rows.len() >= MAX_SHEET_ROWS {
                                        break;
                                    }
                                    sheet.col_count = sheet.col_count.max(current_row.len());
                                    sheet.rows.push(current_row.clone());
                                }
                            }
                        }
                    }
                    "table" => {
                        if let Some(sheet) = current_sheet.take() {
                            sheets.push(sheet);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(t)) if in_text_p => {
                cell_text.push_str(&t);
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(AppError::new(
                    ErrorCategory::MalformedDocument,
                    "parse_ods",
                    e.to_string(),
                ));
            }
            _ => {}
        }
    }

    if sheets.is_empty() {
        return Err(AppError::new(
            ErrorCategory::MalformedDocument,
            "parse_ods",
            "ODS archive contains no readable sheets",
        ));
    }
    Ok(sheets)
}

fn local_name(full: &str) -> &str {
    full.rsplit(':').next().unwrap_or(full)
}

/// Registry factory matching CSV, TSV, XLSX, XLSM (read-only), and ODS spreadsheets.
#[derive(Debug, Default)]
pub struct SpreadsheetFormatFactory;

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// Detects ODS or XLSX from ZIP header markers.
pub fn sniff_spreadsheet_kind(header: &[u8]) -> Option<SpreadsheetKind> {
    if !header.starts_with(b"PK\x03\x04") {
        return None;
    }
    if header.len() >= 76
        && header[30..].starts_with(b"mimetypeapplication/vnd.oasis.opendocument.spreadsheet")
    {
        return Some(SpreadsheetKind::Ods);
    }
    let prefix = &header[..header.len().min(4096)];
    if contains_bytes(prefix, b"xl/workbook.xml") || contains_bytes(prefix, b"xl/") {
        return Some(SpreadsheetKind::Xlsx);
    }
    None
}

impl FormatFactory for SpreadsheetFormatFactory {
    fn id(&self) -> FormatId {
        "spreadsheet"
    }

    fn display_name(&self) -> &'static str {
        "Spreadsheet"
    }

    fn priority(&self) -> i32 {
        35
    }

    fn matches_magic(&self, header: &[u8]) -> bool {
        sniff_spreadsheet_kind(header).is_some()
    }

    fn matches(&self, header: &[u8], extension_hint: Option<&str>) -> bool {
        sniff_spreadsheet_kind(header).is_some()
            || SpreadsheetKind::from_extension(extension_hint).is_some()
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
                "open_spreadsheet",
                "cancelled before parsing",
            ));
        }
        Ok(Box::new(SpreadsheetDocument::from_source(
            source.as_ref(),
            &SecurityLimits::default(),
        )?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zip_reader::build_test_zip;
    use omniview_document_source::MemorySource;

    #[test]
    fn parses_rfc4180_csv_and_exports_round_trip() {
        let csv =
            "Item,Note,Amount\r\n\"Apples, Red\",\"He said \"\"hi\"\"\",42\r\nBananas,Fresh,15\r\n";
        let sheet = parse_delimited(csv, ',', "items.csv".into());
        assert_eq!(sheet.rows.len(), 3);
        assert_eq!(sheet.col_count, 3);
        assert_eq!(sheet.cell(1, 0).unwrap().value, "Apples, Red");
        assert_eq!(sheet.cell(1, 1).unwrap().value, "He said \"hi\"");
        let exported = sheet.to_csv();
        assert!(exported.contains("\"Apples, Red\""));
        assert!(exported.contains("\"He said \"\"hi\"\"\""));
        assert_eq!(col_label(0), "A");
        assert_eq!(col_label(25), "Z");
        assert_eq!(col_label(26), "AA");
        assert_eq!(parse_cell_ref("BC42"), Some((41, 54)));
    }

    #[test]
    fn parses_xlsx_with_shared_strings_formulas_and_freeze_panes() {
        let wb = br#"<workbook xmlns:r="http://rels"><sheets><sheet name="Sales" r:id="rId1"/></sheets></workbook>"#;
        let rels = br#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#;
        let ss = br#"<sst><si><t>Product</t></si><si><t>Total</t></si></sst>"#;
        let sheet = br#"<worksheet><sheetViews><sheetView><pane ySplit="1" xSplit="0" state="frozen"/></sheetView></sheetViews><sheetData><row><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row><row><c r="A2" t="inlineStr"><is><t>Widget</t></is></c><c r="B2"><f>SUM(10,5)</f><v>15</v></c></row></sheetData></worksheet>"#;
        let bytes = build_test_zip(&[
            ("xl/workbook.xml", wb),
            ("xl/_rels/workbook.xml.rels", rels),
            ("xl/sharedStrings.xml", ss),
            ("xl/worksheets/sheet1.xml", sheet),
        ]);
        let src = MemorySource::new("sales.xlsx", bytes);
        let doc = SpreadsheetDocument::from_source(&src, &SecurityLimits::default()).expect("xlsx");
        assert_eq!(doc.sheets.len(), 1);
        let s = &doc.sheets[0];
        assert_eq!(s.name, "Sales");
        assert_eq!(s.frozen_rows, 1);
        assert_eq!(s.cell(0, 0).unwrap().value, "Product");
        assert_eq!(s.cell(1, 0).unwrap().value, "Widget");
        assert_eq!(s.cell(1, 1).unwrap().value, "15");
        assert_eq!(s.cell(1, 1).unwrap().formula.as_deref(), Some("=SUM(10,5)"));
    }

    #[test]
    fn parses_ods_with_repeated_cells_and_formulas_and_blocks_dtd() {
        let content = br#"<office:document-content><office:body><office:spreadsheet><table:table table:name="Budget"><table:table-row><table:table-cell><text:p>Q1</text:p></table:table-cell><table:table-cell table:number-columns-repeated="2" table:formula="of:=1+1"><text:p>2</text:p></table:table-cell></table:table-row></table:table></office:spreadsheet></office:body></office:document-content>"#;
        let bytes = build_test_zip(&[("content.xml", content)]);
        let src = MemorySource::new("budget.ods", bytes);
        let doc = SpreadsheetDocument::from_source(&src, &SecurityLimits::default()).expect("ods");
        let s = &doc.sheets[0];
        assert_eq!(s.name, "Budget");
        assert_eq!(s.cell(0, 0).unwrap().value, "Q1");
        assert_eq!(s.cell(0, 2).unwrap().value, "2");
        assert_eq!(s.cell(0, 2).unwrap().formula.as_deref(), Some("=1+1"));

        // DTD/XXE must be blocked.
        let evil = br#"<!DOCTYPE x [<!ENTITY a "a">]><office:document-content/>"#;
        let evil_zip = build_test_zip(&[("content.xml", evil)]);
        let evil_src = MemorySource::new("evil.ods", evil_zip);
        let err = SpreadsheetDocument::from_source(&evil_src, &SecurityLimits::default())
            .expect_err("dtd blocked");
        assert_eq!(err.category(), ErrorCategory::SecurityLimit);
    }
}
