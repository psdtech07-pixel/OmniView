//! Offline-safe GFM Markdown parser building an owned AST + heading outline.

use std::path::Path;

use omniview_document_model::OutlineItem;
use omniview_document_security::{UriPolicy, classify_uri, resolve_safe_local_relative};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::ast::{ImageRef, InlineSpan, ListItem, MarkdownBlock};

/// Output of parsing a Markdown source document.
#[derive(Debug, Clone)]
pub struct ParsedMarkdown {
    pub blocks: Vec<MarkdownBlock>,
    pub outline: Vec<OutlineItem>,
    pub title: Option<String>,
    pub line_count: usize,
}

#[derive(Debug)]
struct ListFrame {
    ordered: bool,
    start: u64,
    items: Vec<ListItem>,
    source_line: usize,
}

#[derive(Debug)]
struct ItemFrame {
    checked: Option<bool>,
    spans: Vec<InlineSpan>,
    children: Vec<MarkdownBlock>,
    source_line: usize,
}

#[derive(Debug)]
struct TableFrame {
    headers: Vec<Vec<InlineSpan>>,
    rows: Vec<Vec<Vec<InlineSpan>>>,
    current_row: Vec<Vec<InlineSpan>>,
    current_cell: Vec<InlineSpan>,
    in_head: bool,
    source_line: usize,
}

/// Parses GFM Markdown into blocks and an outline while enforcing offline-first security rules.
pub fn parse_markdown(input: &str, base_dir: Option<&Path>) -> ParsedMarkdown {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_FOOTNOTES);
    options.insert(Options::ENABLE_HEADING_ATTRIBUTES);

    let line_starts = compute_line_starts(input);
    let line_count = line_starts.len();

    let mut blocks: Vec<MarkdownBlock> = Vec::new();
    let mut outline: Vec<OutlineItem> = Vec::new();
    let mut title: Option<String> = None;

    let mut quote_stack: Vec<(usize, Vec<MarkdownBlock>)> = Vec::new();
    let mut list_stack: Vec<ListFrame> = Vec::new();
    let mut item_stack: Vec<ItemFrame> = Vec::new();
    let mut table_state: Option<TableFrame> = None;

    let mut heading_state: Option<(u8, usize, String)> = None;
    let mut para_state: Option<(usize, Vec<InlineSpan>)> = None;
    let mut code_state: Option<(Option<String>, usize, String)> = None;
    let mut image_state: Option<(String, usize, String)> = None;
    let mut link_state: Option<(String, String)> = None;

    let mut strong_depth = 0usize;
    let mut emphasis_depth = 0usize;
    let mut strike_depth = 0usize;

    let push_block = |block: MarkdownBlock,
                      item_stack: &mut Vec<ItemFrame>,
                      quote_stack: &mut Vec<(usize, Vec<MarkdownBlock>)>,
                      blocks: &mut Vec<MarkdownBlock>| {
        if let Some(item) = item_stack.last_mut() {
            item.children.push(block);
        } else if let Some((_, qblocks)) = quote_stack.last_mut() {
            qblocks.push(block);
        } else {
            blocks.push(block);
        }
    };

    let push_inline = |span: InlineSpan,
                       heading_state: &mut Option<(u8, usize, String)>,
                       table_state: &mut Option<TableFrame>,
                       para_state: &mut Option<(usize, Vec<InlineSpan>)>,
                       item_stack: &mut Vec<ItemFrame>,
                       link_state: &mut Option<(String, String)>| {
        if let Some((_, link_text)) = link_state.as_mut() {
            link_text.push_str(span.plain_text());
            return;
        }
        if let Some((_, _, htext)) = heading_state.as_mut() {
            htext.push_str(span.plain_text());
            return;
        }
        if let Some(table) = table_state.as_mut() {
            table.current_cell.push(span);
            return;
        }
        if let Some((_, spans)) = para_state.as_mut() {
            spans.push(span);
            return;
        }
        if let Some(item) = item_stack.last_mut() {
            item.spans.push(span);
        }
    };

    for (event, range) in Parser::new_ext(input, options).into_offset_iter() {
        let source_line = line_for_offset(&line_starts, range.start);

        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                heading_state = Some((heading_level_num(level), source_line, String::new()));
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((level, line, text)) = heading_state.take() {
                    let clean = text.trim().to_owned();
                    let anchor = slugify(&clean);
                    if title.is_none() && level == 1 && !clean.is_empty() {
                        title = Some(clean.clone());
                    }
                    outline.push(OutlineItem {
                        title: clean.clone(),
                        page_index: Some(line.saturating_sub(1)),
                        anchor: Some(anchor.clone()),
                        children: Vec::new(),
                    });
                    push_block(
                        MarkdownBlock::Heading {
                            level,
                            text: clean,
                            anchor,
                            source_line: line,
                        },
                        &mut item_stack,
                        &mut quote_stack,
                        &mut blocks,
                    );
                }
            }
            Event::Start(Tag::Paragraph) => {
                para_state = Some((source_line, Vec::new()));
            }
            Event::End(TagEnd::Paragraph) => {
                if let Some((line, spans)) = para_state.take()
                    && !spans.is_empty()
                {
                    push_block(
                        MarkdownBlock::Paragraph {
                            spans,
                            source_line: line,
                        },
                        &mut item_stack,
                        &mut quote_stack,
                        &mut blocks,
                    );
                }
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        let s = info.trim();
                        if s.is_empty() {
                            None
                        } else {
                            Some(s.to_owned())
                        }
                    }
                    CodeBlockKind::Indented => None,
                };
                code_state = Some((lang, source_line, String::new()));
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some((language, line, code)) = code_state.take() {
                    push_block(
                        MarkdownBlock::CodeBlock {
                            language,
                            code,
                            source_line: line,
                        },
                        &mut item_stack,
                        &mut quote_stack,
                        &mut blocks,
                    );
                }
            }
            Event::Start(Tag::BlockQuote(_)) => {
                quote_stack.push((source_line, Vec::new()));
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                if let Some((line, qblocks)) = quote_stack.pop() {
                    push_block(
                        MarkdownBlock::BlockQuote {
                            blocks: qblocks,
                            source_line: line,
                        },
                        &mut item_stack,
                        &mut quote_stack,
                        &mut blocks,
                    );
                }
            }
            Event::Start(Tag::List(start)) => {
                list_stack.push(ListFrame {
                    ordered: start.is_some(),
                    start: start.unwrap_or(1),
                    items: Vec::new(),
                    source_line,
                });
            }
            Event::End(TagEnd::List(_)) => {
                if let Some(frame) = list_stack.pop() {
                    push_block(
                        MarkdownBlock::List {
                            ordered: frame.ordered,
                            start: frame.start,
                            items: frame.items,
                            source_line: frame.source_line,
                        },
                        &mut item_stack,
                        &mut quote_stack,
                        &mut blocks,
                    );
                }
            }
            Event::Start(Tag::Item) => {
                item_stack.push(ItemFrame {
                    checked: None,
                    spans: Vec::new(),
                    children: Vec::new(),
                    source_line,
                });
            }
            Event::End(TagEnd::Item) => {
                if let Some(item) = item_stack.pop()
                    && let Some(list) = list_stack.last_mut()
                {
                    list.items.push(ListItem {
                        checked: item.checked,
                        spans: item.spans,
                        children: item.children,
                        source_line: item.source_line,
                    });
                }
            }
            Event::TaskListMarker(checked) => {
                if let Some(item) = item_stack.last_mut() {
                    item.checked = Some(checked);
                }
            }
            Event::Start(Tag::Table(_)) => {
                table_state = Some(TableFrame {
                    headers: Vec::new(),
                    rows: Vec::new(),
                    current_row: Vec::new(),
                    current_cell: Vec::new(),
                    in_head: false,
                    source_line,
                });
            }
            Event::End(TagEnd::Table) => {
                if let Some(table) = table_state.take() {
                    push_block(
                        MarkdownBlock::Table {
                            headers: table.headers,
                            rows: table.rows,
                            source_line: table.source_line,
                        },
                        &mut item_stack,
                        &mut quote_stack,
                        &mut blocks,
                    );
                }
            }
            Event::Start(Tag::TableHead) => {
                if let Some(table) = table_state.as_mut() {
                    table.in_head = true;
                    table.current_row.clear();
                }
            }
            Event::End(TagEnd::TableHead) => {
                if let Some(table) = table_state.as_mut() {
                    if !table.current_row.is_empty() {
                        table.headers = std::mem::take(&mut table.current_row);
                    }
                    table.in_head = false;
                }
            }
            Event::Start(Tag::TableRow) => {
                if let Some(table) = table_state.as_mut() {
                    table.current_row.clear();
                }
            }
            Event::End(TagEnd::TableRow) => {
                if let Some(table) = table_state.as_mut()
                    && !table.current_row.is_empty()
                {
                    let row = std::mem::take(&mut table.current_row);
                    table.rows.push(row);
                }
            }
            Event::Start(Tag::TableCell) => {
                if let Some(table) = table_state.as_mut() {
                    table.current_cell.clear();
                }
            }
            Event::End(TagEnd::TableCell) => {
                if let Some(table) = table_state.as_mut() {
                    let cell = std::mem::take(&mut table.current_cell);
                    table.current_row.push(cell);
                }
            }
            Event::Start(Tag::Strong) => strong_depth += 1,
            Event::End(TagEnd::Strong) => strong_depth = strong_depth.saturating_sub(1),
            Event::Start(Tag::Emphasis) => emphasis_depth += 1,
            Event::End(TagEnd::Emphasis) => emphasis_depth = emphasis_depth.saturating_sub(1),
            Event::Start(Tag::Strikethrough) => strike_depth += 1,
            Event::End(TagEnd::Strikethrough) => strike_depth = strike_depth.saturating_sub(1),
            Event::Start(Tag::Link { dest_url, .. }) => {
                link_state = Some((dest_url.into_string(), String::new()));
            }
            Event::End(TagEnd::Link) => {
                if let Some((url, text)) = link_state.take() {
                    let policy = classify_uri(&url);
                    let display = if text.is_empty() { url.clone() } else { text };
                    push_inline(
                        InlineSpan::Link {
                            text: display,
                            url,
                            policy,
                        },
                        &mut heading_state,
                        &mut table_state,
                        &mut para_state,
                        &mut item_stack,
                        &mut link_state,
                    );
                }
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                image_state = Some((dest_url.into_string(), source_line, String::new()));
            }
            Event::End(TagEnd::Image) => {
                if let Some((raw_url, line, alt)) = image_state.take() {
                    let policy = classify_uri(&raw_url);
                    let resolved_local = match (policy, base_dir) {
                        (UriPolicy::LocalRelative, Some(dir)) => {
                            resolve_safe_local_relative(dir, &raw_url).ok()
                        }
                        _ => None,
                    };
                    push_block(
                        MarkdownBlock::Image(ImageRef {
                            alt,
                            raw_url,
                            policy,
                            resolved_local,
                            source_line: line,
                        }),
                        &mut item_stack,
                        &mut quote_stack,
                        &mut blocks,
                    );
                }
            }
            Event::Code(text) => {
                let s = text.into_string();
                if let Some((_, _, alt)) = image_state.as_mut() {
                    alt.push_str(&s);
                } else {
                    push_inline(
                        InlineSpan::Code(s),
                        &mut heading_state,
                        &mut table_state,
                        &mut para_state,
                        &mut item_stack,
                        &mut link_state,
                    );
                }
            }
            Event::Text(text) => {
                let s = text.into_string();
                if let Some((_, _, code)) = code_state.as_mut() {
                    code.push_str(&s);
                } else if let Some((_, _, alt)) = image_state.as_mut() {
                    alt.push_str(&s);
                } else {
                    let span = if strike_depth > 0 {
                        InlineSpan::Strikethrough(s)
                    } else if strong_depth > 0 {
                        InlineSpan::Strong(s)
                    } else if emphasis_depth > 0 {
                        InlineSpan::Emphasis(s)
                    } else {
                        InlineSpan::Text(s)
                    };
                    push_inline(
                        span,
                        &mut heading_state,
                        &mut table_state,
                        &mut para_state,
                        &mut item_stack,
                        &mut link_state,
                    );
                }
            }
            Event::SoftBreak => {
                if code_state.is_some() {
                    if let Some((_, _, code)) = code_state.as_mut() {
                        code.push('\n');
                    }
                } else {
                    push_inline(
                        InlineSpan::Text(" ".to_owned()),
                        &mut heading_state,
                        &mut table_state,
                        &mut para_state,
                        &mut item_stack,
                        &mut link_state,
                    );
                }
            }
            Event::HardBreak => {
                push_inline(
                    InlineSpan::Text("\n".to_owned()),
                    &mut heading_state,
                    &mut table_state,
                    &mut para_state,
                    &mut item_stack,
                    &mut link_state,
                );
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                let preview: String = html.trim().chars().take(120).collect();
                if !preview.is_empty() {
                    push_block(
                        MarkdownBlock::HtmlBlocked {
                            preview,
                            source_line,
                        },
                        &mut item_stack,
                        &mut quote_stack,
                        &mut blocks,
                    );
                }
            }
            Event::Rule => {
                push_block(
                    MarkdownBlock::Rule { source_line },
                    &mut item_stack,
                    &mut quote_stack,
                    &mut blocks,
                );
            }
            _ => {}
        }
    }

    ParsedMarkdown {
        blocks,
        outline,
        title,
        line_count,
    }
}

fn heading_level_num(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn slugify(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_dash = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if (ch.is_whitespace() || ch == '-' || ch == '_') && !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

fn compute_line_starts(input: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (idx, b) in input.bytes().enumerate() {
        if b == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

fn line_for_offset(line_starts: &[usize], offset: usize) -> usize {
    match line_starts.binary_search(&offset) {
        Ok(idx) => idx + 1,
        Err(idx) => idx,
    }
}
