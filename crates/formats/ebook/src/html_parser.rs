//! Safe, offline-first HTML/XHTML to structured [`BookBlock`] parser.
//!
//! Never executes scripts and never fetches remote stylesheets, images, or frames.

use crate::{BookBlock, InlineRun};
use omniview_document_security::{UriPolicy, classify_uri};

/// Result of parsing a single HTML or XHTML document/chapter.
#[derive(Debug, Default)]
pub(crate) struct ParsedHtml {
    pub title: Option<String>,
    pub blocks: Vec<BookBlock>,
    pub blocked_scripts: usize,
    pub blocked_remote_assets: usize,
}

#[derive(Debug, Clone, Default)]
struct RunStyle {
    bold: bool,
    italic: bool,
    code: bool,
    underline: bool,
    strike: bool,
    link: Option<String>,
}

/// Parses HTML/XHTML source into safe structured blocks without external fetches or JS.
pub(crate) fn parse_html(input: &str, max_depth: usize) -> ParsedHtml {
    let mut out = ParsedHtml::default();
    let bytes = input.as_bytes();
    let mut pos = 0usize;

    let mut stack: Vec<String> = Vec::new();
    let mut style = RunStyle::default();
    let mut skip_tag: Option<String> = None;
    let mut in_title = false;
    let mut title_buf = String::new();

    let mut cur_heading: Option<u8> = None;
    let mut cur_runs: Vec<InlineRun> = Vec::new();
    let mut cur_pre = false;
    let mut pre_buf = String::new();
    let mut in_blockquote = false;
    let mut in_li = false;
    let mut list_stack: Vec<(bool, usize)> = Vec::new(); // (ordered, counter)
    let mut cur_li_ordered = false;
    let mut cur_li_idx = 0usize;

    let mut in_table = false;
    let mut table_rows: Vec<Vec<String>> = Vec::new();
    let mut cur_row: Vec<String> = Vec::new();
    let mut in_cell = false;
    let mut cell_buf = String::new();

    let flush_inline = |out: &mut ParsedHtml,
                        cur_heading: &mut Option<u8>,
                        cur_runs: &mut Vec<InlineRun>,
                        in_blockquote: bool,
                        in_li: bool,
                        cur_li_ordered: bool,
                        cur_li_idx: usize| {
        if cur_runs.is_empty() {
            *cur_heading = None;
            return;
        }
        let plain: String = cur_runs.iter().map(|r| r.text.as_str()).collect();
        let trimmed = normalize_ws(&plain);
        if trimmed.is_empty() {
            cur_runs.clear();
            *cur_heading = None;
            return;
        }
        if let Some(level) = cur_heading.take() {
            cur_runs.clear();
            out.blocks.push(BookBlock::Heading {
                level: level.clamp(1, 6),
                text: trimmed,
            });
        } else if in_li {
            cur_runs.clear();
            out.blocks.push(BookBlock::ListItem {
                ordered: cur_li_ordered,
                index: cur_li_idx,
                text: trimmed,
            });
        } else if in_blockquote {
            cur_runs.clear();
            out.blocks.push(BookBlock::Blockquote { text: trimmed });
        } else {
            let runs = compact_runs(std::mem::take(cur_runs));
            if !runs.is_empty() {
                out.blocks.push(BookBlock::Paragraph { runs });
            }
        }
    };

    while pos < bytes.len() {
        if bytes[pos] == b'<' {
            // HTML comment <!-- ... -->
            if input[pos..].starts_with("<!--") {
                if let Some(end) = input[pos + 4..].find("-->") {
                    pos += 4 + end + 3;
                } else {
                    break;
                }
                continue;
            }
            // DOCTYPE / XML declaration / processing instruction
            if input[pos..].starts_with("<!") || input[pos..].starts_with("<?") {
                if let Some(end) = input[pos..].find('>') {
                    pos += end + 1;
                } else {
                    break;
                }
                continue;
            }
            let Some(gt_rel) = input[pos..].find('>') else {
                break;
            };
            let raw_tag = input[pos + 1..pos + gt_rel].trim();
            pos += gt_rel + 1;
            if raw_tag.is_empty() {
                continue;
            }

            let is_closing = raw_tag.starts_with('/');
            let self_closing = raw_tag.ends_with('/');
            let inner = raw_tag.trim_start_matches('/').trim_end_matches('/').trim();
            let (tag_name, attrs_str) = split_tag_name(inner);
            let tag = tag_name.to_ascii_lowercase();

            if let Some(ref skipping) = skip_tag {
                if is_closing && &tag == skipping {
                    skip_tag = None;
                }
                continue;
            }

            if !is_closing {
                if matches!(
                    tag.as_str(),
                    "script" | "style" | "noscript" | "iframe" | "object" | "embed" | "svg"
                ) {
                    if tag == "script" {
                        out.blocked_scripts += 1;
                    }
                    if !self_closing {
                        skip_tag = Some(tag);
                    }
                    continue;
                }

                if tag == "link" {
                    if let Some(href) = find_attr(attrs_str, "href")
                        && is_remote_url(&href)
                    {
                        out.blocked_remote_assets += 1;
                    }
                    continue;
                }

                if tag == "title" {
                    in_title = true;
                    title_buf.clear();
                    continue;
                }

                if stack.len() >= max_depth {
                    continue;
                }

                let void = self_closing
                    || matches!(
                        tag.as_str(),
                        "br" | "hr"
                            | "img"
                            | "meta"
                            | "link"
                            | "input"
                            | "source"
                            | "area"
                            | "base"
                            | "col"
                            | "wbr"
                    );

                match tag.as_str() {
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                        flush_inline(
                            &mut out,
                            &mut cur_heading,
                            &mut cur_runs,
                            in_blockquote,
                            in_li,
                            cur_li_ordered,
                            cur_li_idx,
                        );
                        cur_heading = tag.as_bytes()[1].checked_sub(b'0');
                    }
                    "p" | "div" | "section" | "article" | "header" | "footer" | "main" => {
                        if !in_cell {
                            flush_inline(
                                &mut out,
                                &mut cur_heading,
                                &mut cur_runs,
                                in_blockquote,
                                in_li,
                                cur_li_ordered,
                                cur_li_idx,
                            );
                        }
                    }
                    "br" => {
                        if cur_pre {
                            pre_buf.push('\n');
                        } else if in_cell {
                            cell_buf.push(' ');
                        } else {
                            push_run(&mut cur_runs, " ", &style);
                        }
                    }
                    "hr" => {
                        flush_inline(
                            &mut out,
                            &mut cur_heading,
                            &mut cur_runs,
                            in_blockquote,
                            in_li,
                            cur_li_ordered,
                            cur_li_idx,
                        );
                        out.blocks.push(BookBlock::Rule);
                    }
                    "pre" => {
                        flush_inline(
                            &mut out,
                            &mut cur_heading,
                            &mut cur_runs,
                            in_blockquote,
                            in_li,
                            cur_li_ordered,
                            cur_li_idx,
                        );
                        cur_pre = true;
                        pre_buf.clear();
                    }
                    "blockquote" => {
                        flush_inline(
                            &mut out,
                            &mut cur_heading,
                            &mut cur_runs,
                            in_blockquote,
                            in_li,
                            cur_li_ordered,
                            cur_li_idx,
                        );
                        in_blockquote = true;
                    }
                    "ul" => {
                        flush_inline(
                            &mut out,
                            &mut cur_heading,
                            &mut cur_runs,
                            in_blockquote,
                            in_li,
                            cur_li_ordered,
                            cur_li_idx,
                        );
                        list_stack.push((false, 0));
                    }
                    "ol" => {
                        flush_inline(
                            &mut out,
                            &mut cur_heading,
                            &mut cur_runs,
                            in_blockquote,
                            in_li,
                            cur_li_ordered,
                            cur_li_idx,
                        );
                        list_stack.push((true, 0));
                    }
                    "li" => {
                        flush_inline(
                            &mut out,
                            &mut cur_heading,
                            &mut cur_runs,
                            in_blockquote,
                            in_li,
                            cur_li_ordered,
                            cur_li_idx,
                        );
                        if let Some((ordered, cnt)) = list_stack.last_mut() {
                            *cnt += 1;
                            cur_li_ordered = *ordered;
                            cur_li_idx = *cnt;
                        } else {
                            cur_li_ordered = false;
                            cur_li_idx = 0;
                        }
                        in_li = true;
                    }
                    "table" => {
                        flush_inline(
                            &mut out,
                            &mut cur_heading,
                            &mut cur_runs,
                            in_blockquote,
                            in_li,
                            cur_li_ordered,
                            cur_li_idx,
                        );
                        in_table = true;
                        table_rows.clear();
                    }
                    "tr" if in_table => {
                        cur_row.clear();
                    }
                    "td" | "th" if in_table => {
                        in_cell = true;
                        cell_buf.clear();
                    }
                    "img" => {
                        let src = find_attr(attrs_str, "src").unwrap_or_default();
                        let alt = find_attr(attrs_str, "alt").unwrap_or_default();
                        if !src.is_empty() {
                            flush_inline(
                                &mut out,
                                &mut cur_heading,
                                &mut cur_runs,
                                in_blockquote,
                                in_li,
                                cur_li_ordered,
                                cur_li_idx,
                            );
                            if is_remote_url(&src) {
                                out.blocked_remote_assets += 1;
                                out.blocks.push(BookBlock::Image {
                                    src,
                                    alt,
                                    asset_id: None,
                                    blocked_remote: true,
                                });
                            } else {
                                out.blocks.push(BookBlock::Image {
                                    src,
                                    alt,
                                    asset_id: None,
                                    blocked_remote: false,
                                });
                            }
                        }
                    }
                    "b" | "strong" => style.bold = true,
                    "i" | "em" => style.italic = true,
                    "code" | "kbd" | "samp" => style.code = true,
                    "u" => style.underline = true,
                    "s" | "del" | "strike" => style.strike = true,
                    "a" => {
                        if let Some(href) = find_attr(attrs_str, "href")
                            && classify_uri(&href) != UriPolicy::UnsafeSchemeBlocked
                        {
                            style.link = Some(href);
                        }
                    }
                    _ => {}
                }

                if !void {
                    stack.push(tag);
                }
            } else {
                if tag == "title" {
                    in_title = false;
                    let t = normalize_ws(&title_buf);
                    if !t.is_empty() && out.title.is_none() {
                        out.title = Some(t);
                    }
                    continue;
                }
                match tag.as_str() {
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" | "div" | "section"
                    | "article" => {
                        if !in_cell {
                            flush_inline(
                                &mut out,
                                &mut cur_heading,
                                &mut cur_runs,
                                in_blockquote,
                                in_li,
                                cur_li_ordered,
                                cur_li_idx,
                            );
                        }
                    }
                    "pre" => {
                        cur_pre = false;
                        if !pre_buf.trim().is_empty() {
                            out.blocks.push(BookBlock::CodeBlock {
                                code: pre_buf.trim_end().to_owned(),
                            });
                        }
                        pre_buf.clear();
                    }
                    "blockquote" => {
                        flush_inline(
                            &mut out,
                            &mut cur_heading,
                            &mut cur_runs,
                            in_blockquote,
                            in_li,
                            cur_li_ordered,
                            cur_li_idx,
                        );
                        in_blockquote = false;
                    }
                    "li" => {
                        flush_inline(
                            &mut out,
                            &mut cur_heading,
                            &mut cur_runs,
                            in_blockquote,
                            in_li,
                            cur_li_ordered,
                            cur_li_idx,
                        );
                        in_li = false;
                    }
                    "ul" | "ol" => {
                        flush_inline(
                            &mut out,
                            &mut cur_heading,
                            &mut cur_runs,
                            in_blockquote,
                            in_li,
                            cur_li_ordered,
                            cur_li_idx,
                        );
                        list_stack.pop();
                    }
                    "td" | "th" if in_cell => {
                        in_cell = false;
                        cur_row.push(normalize_ws(&cell_buf));
                    }
                    "tr" if in_table => {
                        if !cur_row.is_empty() {
                            table_rows.push(std::mem::take(&mut cur_row));
                        }
                    }
                    "table" if in_table => {
                        in_table = false;
                        if !table_rows.is_empty() {
                            out.blocks.push(BookBlock::Table {
                                rows: std::mem::take(&mut table_rows),
                            });
                        }
                    }
                    "b" | "strong" => style.bold = false,
                    "i" | "em" => style.italic = false,
                    "code" | "kbd" | "samp" => style.code = false,
                    "u" => style.underline = false,
                    "s" | "del" | "strike" => style.strike = false,
                    "a" => style.link = None,
                    _ => {}
                }
                if let Some(idx) = stack.iter().rposition(|t| t == &tag) {
                    stack.truncate(idx);
                }
            }
        } else {
            let next_lt = input[pos..].find('<').map_or(bytes.len(), |i| pos + i);
            let raw_text = &input[pos..next_lt];
            pos = next_lt;
            if skip_tag.is_some() {
                continue;
            }
            let decoded = decode_entities(raw_text);
            if in_title {
                title_buf.push_str(&decoded);
            } else if cur_pre {
                pre_buf.push_str(&decoded);
            } else if in_cell {
                cell_buf.push_str(&decoded);
            } else if !stack.iter().any(|t| t == "head") {
                push_run(&mut cur_runs, &decoded, &style);
            }
        }
    }

    flush_inline(
        &mut out,
        &mut cur_heading,
        &mut cur_runs,
        in_blockquote,
        in_li,
        cur_li_ordered,
        cur_li_idx,
    );
    out
}

fn is_remote_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("//")
        || lower.starts_with("ftp://")
}

fn split_tag_name(inner: &str) -> (&str, &str) {
    match inner.find(|c: char| c.is_ascii_whitespace()) {
        Some(idx) => (&inner[..idx], inner[idx..].trim()),
        None => (inner, ""),
    }
}

fn find_attr(attrs: &str, name: &str) -> Option<String> {
    let lower_name = name.to_ascii_lowercase();
    let bytes = attrs.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let k_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
            i += 1;
        }
        let key = attrs[k_start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1; // '='
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let val = if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            i += 1;
            let v_start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            let v = &attrs[v_start..i];
            if i < bytes.len() {
                i += 1;
            }
            v
        } else {
            let v_start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            &attrs[v_start..i]
        };
        if key == lower_name {
            return Some(decode_entities(val));
        }
    }
    None
}

fn push_run(runs: &mut Vec<InlineRun>, text: &str, style: &RunStyle) {
    if text.is_empty() {
        return;
    }
    runs.push(InlineRun {
        text: text.to_owned(),
        bold: style.bold,
        italic: style.italic,
        code: style.code,
        underline: style.underline,
        strike: style.strike,
        link: style.link.clone(),
    });
}

fn compact_runs(runs: Vec<InlineRun>) -> Vec<InlineRun> {
    let mut out: Vec<InlineRun> = Vec::with_capacity(runs.len());
    let mut prev_space = true;
    for mut run in runs {
        let mut norm = String::with_capacity(run.text.len());
        for ch in run.text.chars() {
            if ch.is_whitespace() {
                if !prev_space {
                    norm.push(' ');
                    prev_space = true;
                }
            } else {
                norm.push(ch);
                prev_space = false;
            }
        }
        if norm.is_empty() {
            continue;
        }
        run.text = norm;
        if let Some(last) = out.last_mut()
            && last.bold == run.bold
            && last.italic == run.italic
            && last.code == run.code
            && last.underline == run.underline
            && last.strike == run.strike
            && last.link == run.link
        {
            last.text.push_str(&run.text);
        } else {
            out.push(run);
        }
    }
    if let Some(last) = out.last_mut() {
        let trimmed_len = last.text.trim_end().len();
        last.text.truncate(trimmed_len);
    }
    out.retain(|r| !r.text.is_empty());
    out
}

fn normalize_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out.trim_end().to_owned()
}

fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';')
            && semi <= 12
        {
            let ent = &after[..semi];
            let replacement = match ent {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" | "#39" => Some('\''),
                "nbsp" => Some(' '),
                "mdash" => Some('—'),
                "ndash" => Some('–'),
                "hellip" => Some('…'),
                "lsquo" => Some('‘'),
                "rsquo" => Some('’'),
                "ldquo" => Some('“'),
                "rdquo" => Some('”'),
                _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                    u32::from_str_radix(&ent[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
                _ => None,
            };
            if let Some(ch) = replacement {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}
