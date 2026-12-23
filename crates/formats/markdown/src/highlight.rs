//! Lazy, pure-Rust syntax highlighting powered by `syntect` (`default-fancy`).

use std::sync::OnceLock;

use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, Theme, ThemeSet};
use syntect::parsing::SyntaxSet;
use syntect::util::LinesWithEndings;

use crate::ast::HighlightSpan;

static SYNTAX_SET: OnceLock<SyntaxSet> = OnceLock::new();
static THEME_SET: OnceLock<ThemeSet> = OnceLock::new();

fn syntax_set() -> &'static SyntaxSet {
    SYNTAX_SET.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn theme(dark: bool) -> &'static Theme {
    let set = THEME_SET.get_or_init(ThemeSet::load_defaults);
    if dark {
        set.themes
            .get("base16-ocean.dark")
            .unwrap_or_else(|| set.themes.values().next().expect("at least one theme"))
    } else {
        set.themes
            .get("InspiredGitHub")
            .or_else(|| set.themes.get("base16-ocean.light"))
            .unwrap_or_else(|| set.themes.values().next().expect("at least one theme"))
    }
}

/// Highlights code lines for the given language token (falls back gracefully to plain text).
pub fn highlight_code(code: &str, language: Option<&str>, dark: bool) -> Vec<Vec<HighlightSpan>> {
    let ss = syntax_set();
    let syntax = language
        .and_then(|lang| {
            let token = lang.split_whitespace().next().unwrap_or(lang);
            ss.find_syntax_by_token(token)
        })
        .unwrap_or_else(|| ss.find_syntax_plain_text());

    let mut highlighter = HighlightLines::new(syntax, theme(dark));
    let mut lines = Vec::new();
    let default_fg = if dark { 0xeceef2 } else { 0x17191c };

    for line in LinesWithEndings::from(code) {
        let stripped = line.trim_end_matches(['\r', '\n']);
        match highlighter.highlight_line(line, ss) {
            Ok(ranges) => {
                let mut spans = Vec::with_capacity(ranges.len());
                for (style, text) in ranges {
                    let clean = text.trim_end_matches(['\r', '\n']);
                    if clean.is_empty() {
                        continue;
                    }
                    let fg_rgb = (u32::from(style.foreground.r) << 16)
                        | (u32::from(style.foreground.g) << 8)
                        | u32::from(style.foreground.b);
                    spans.push(HighlightSpan {
                        text: clean.to_owned(),
                        fg_rgb,
                        bold: style.font_style.contains(FontStyle::BOLD),
                        italic: style.font_style.contains(FontStyle::ITALIC),
                    });
                }
                lines.push(spans);
            }
            Err(_) => {
                lines.push(vec![HighlightSpan {
                    text: stripped.to_owned(),
                    fg_rgb: default_fg,
                    bold: false,
                    italic: false,
                }]);
            }
        }
    }

    if lines.is_empty() && !code.is_empty() {
        lines.push(vec![HighlightSpan {
            text: code.to_owned(),
            fg_rgb: default_fg,
            bold: false,
            italic: false,
        }]);
    }

    lines
}
