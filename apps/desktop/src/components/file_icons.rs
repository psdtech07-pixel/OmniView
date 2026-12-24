//! Centralized file-type icon family used consistently across OmniView's UI.
//!
//! Covers every supported document, spreadsheet, presentation, ebook, web, structured-data,
//! text, image, and comic format — plus honest fallback for unknown or unsupported files.

use std::path::Path;

use gpui::{FontWeight, IntoElement, Rgba, div, prelude::*, px, rgb, rgba};

/// Canonical file type used for icons, badges, tabs, Home screen, and notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileTypeKind {
    Pdf,
    Docx,
    Odt,
    Rtf,
    Pptx,
    Odp,
    Xlsx,
    Ods,
    Csv,
    Tsv,
    Epub,
    Fb2,
    Html,
    Json,
    Xml,
    Yaml,
    Toml,
    Txt,
    Log,
    Markdown,
    Png,
    Jpg,
    Webp,
    Gif,
    Bmp,
    Svg,
    Tiff,
    Cbz,
    Cbr,
    Unknown,
}

impl FileTypeKind {
    /// Resolves a canonical icon kind from a path's file extension (case-insensitive).
    pub fn from_path(path: &Path) -> Self {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase());
        Self::from_extension(ext.as_deref())
    }

    /// Resolves a canonical icon kind from an extension string (without leading dot).
    pub fn from_extension(ext: Option<&str>) -> Self {
        match ext.map(|e| e.to_ascii_lowercase()).as_deref() {
            Some("pdf") => Self::Pdf,
            Some("docx" | "docm") => Self::Docx,
            Some("odt") => Self::Odt,
            Some("rtf") => Self::Rtf,
            Some("pptx" | "pptm") => Self::Pptx,
            Some("odp") => Self::Odp,
            Some("xlsx" | "xlsm") => Self::Xlsx,
            Some("ods") => Self::Ods,
            Some("csv") => Self::Csv,
            Some("tsv") => Self::Tsv,
            Some("epub") => Self::Epub,
            Some("fb2") => Self::Fb2,
            Some("html" | "htm") => Self::Html,
            Some("json") => Self::Json,
            Some("xml" | "xhtml") => Self::Xml,
            Some("yaml" | "yml") => Self::Yaml,
            Some("toml") => Self::Toml,
            Some("txt" | "text" | "cfg" | "conf" | "ini") => Self::Txt,
            Some("log" | "out" | "syslog") => Self::Log,
            Some("md" | "markdown" | "mdx" | "mkd") => Self::Markdown,
            Some("png") => Self::Png,
            Some("jpg" | "jpeg") => Self::Jpg,
            Some("webp") => Self::Webp,
            Some("gif") => Self::Gif,
            Some("bmp") => Self::Bmp,
            Some("svg") => Self::Svg,
            Some("tif" | "tiff") => Self::Tiff,
            Some("cbz") => Self::Cbz,
            Some("cbr") => Self::Cbr,
            _ => Self::Unknown,
        }
    }

    /// Short uppercase abbreviation displayed on the icon and compact badges.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Pdf => "PDF",
            Self::Docx => "DOC",
            Self::Odt => "ODT",
            Self::Rtf => "RTF",
            Self::Pptx => "PPT",
            Self::Odp => "ODP",
            Self::Xlsx => "XLS",
            Self::Ods => "ODS",
            Self::Csv => "CSV",
            Self::Tsv => "TSV",
            Self::Epub => "EPUB",
            Self::Fb2 => "FB2",
            Self::Html => "HTML",
            Self::Json => "JSON",
            Self::Xml => "XML",
            Self::Yaml => "YAML",
            Self::Toml => "TOML",
            Self::Txt => "TXT",
            Self::Log => "LOG",
            Self::Markdown => "MD",
            Self::Png => "PNG",
            Self::Jpg => "JPG",
            Self::Webp => "WEBP",
            Self::Gif => "GIF",
            Self::Bmp => "BMP",
            Self::Svg => "SVG",
            Self::Tiff => "TIFF",
            Self::Cbz => "CBZ",
            Self::Cbr => "CBR",
            Self::Unknown => "FILE",
        }
    }

    /// Human-readable name suitable for tooltips and the Home screen Supported Formats strip.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Pdf => "PDF Document",
            Self::Docx => "Word (DOCX)",
            Self::Odt => "OpenDocument Text",
            Self::Rtf => "Rich Text (RTF)",
            Self::Pptx => "PowerPoint (PPTX)",
            Self::Odp => "OpenDocument Slide (built-in view)",
            Self::Xlsx => "Excel (XLSX)",
            Self::Ods => "OpenDocument Sheet",
            Self::Csv => "CSV Table",
            Self::Tsv => "TSV Table",
            Self::Epub => "EPUB Ebook",
            Self::Fb2 => "FictionBook (FB2)",
            Self::Html => "Offline HTML",
            Self::Json => "JSON Data",
            Self::Xml => "XML Data",
            Self::Yaml => "YAML Data",
            Self::Toml => "TOML Config",
            Self::Txt => "Plain Text",
            Self::Log => "Log File",
            Self::Markdown => "Markdown",
            Self::Png => "PNG Image",
            Self::Jpg => "JPEG Image",
            Self::Webp => "WebP Image",
            Self::Gif => "GIF Image",
            Self::Bmp => "BMP Image",
            Self::Svg => "SVG (XML inspection)",
            Self::Tiff => "TIFF Image",
            Self::Cbz => "CBZ Comic Archive",
            Self::Cbr => "CBR (not yet supported)",
            Self::Unknown => "Unknown File",
        }
    }

    /// Concise legacy format category label used in sidebar/tab routing.
    pub const fn category_label(self) -> &'static str {
        match self {
            Self::Pdf => "PDF",
            Self::Docx | Self::Odt | Self::Rtf => "DOC",
            Self::Pptx | Self::Odp => "SLIDE",
            Self::Xlsx | Self::Ods | Self::Csv | Self::Tsv => "SHEET",
            Self::Epub | Self::Fb2 => "EBOOK",
            Self::Html => "HTML",
            Self::Json | Self::Xml | Self::Yaml | Self::Toml | Self::Svg => "DATA",
            Self::Txt => "TXT",
            Self::Log => "LOG",
            Self::Markdown => "MD",
            Self::Png | Self::Jpg | Self::Webp | Self::Gif | Self::Bmp | Self::Tiff => "IMG",
            Self::Cbz | Self::Cbr => "COMIC",
            Self::Unknown => "FILE",
        }
    }

    /// Distinctive `(body_color, folded_corner_color)` palette matching `assets/icons/file-types/`.
    pub fn colors(self) -> (Rgba, Rgba) {
        match self {
            Self::Pdf => (rgb(0xdc2626), rgb(0x991b1b)),
            Self::Docx => (rgb(0x2563eb), rgb(0x1d4ed8)),
            Self::Odt => (rgb(0x0284c7), rgb(0x0369a1)),
            Self::Rtf => (rgb(0x4f46e5), rgb(0x3730a3)),
            Self::Pptx => (rgb(0xea580c), rgb(0xc2410c)),
            Self::Odp => (rgb(0xd97706), rgb(0xb45309)),
            Self::Xlsx => (rgb(0x16a34a), rgb(0x15803d)),
            Self::Ods => (rgb(0x0d9488), rgb(0x0f766e)),
            Self::Csv => (rgb(0x059669), rgb(0x047857)),
            Self::Tsv => (rgb(0x10b981), rgb(0x047857)),
            Self::Epub => (rgb(0x7c3aed), rgb(0x6d28d9)),
            Self::Fb2 => (rgb(0x9333ea), rgb(0x7e22ce)),
            Self::Html => (rgb(0xe11d48), rgb(0xbe123c)),
            Self::Json => (rgb(0xca8a04), rgb(0xa16207)),
            Self::Xml => (rgb(0x0891b2), rgb(0x0e7490)),
            Self::Yaml => (rgb(0xdb2777), rgb(0xbe185d)),
            Self::Toml => (rgb(0x6366f1), rgb(0x4338ca)),
            Self::Txt => (rgb(0x64748b), rgb(0x475569)),
            Self::Log => (rgb(0x475569), rgb(0x334155)),
            Self::Markdown => (rgb(0x1e293b), rgb(0x475569)),
            Self::Png => (rgb(0x06b6d4), rgb(0x0e7490)),
            Self::Jpg => (rgb(0x0284c7), rgb(0x1d4ed8)),
            Self::Webp => (rgb(0x0ea5e9), rgb(0x0369a1)),
            Self::Gif => (rgb(0xec4899), rgb(0xbe185d)),
            Self::Bmp => (rgb(0x6366f1), rgb(0x4338ca)),
            Self::Svg => (rgb(0xf59e0b), rgb(0xb45309)),
            Self::Tiff => (rgb(0x14b8a6), rgb(0x0f766e)),
            Self::Cbz => (rgb(0x8b5cf6), rgb(0x6d28d9)),
            Self::Cbr => (rgb(0x6b7280), rgb(0x4b5563)),
            Self::Unknown => (rgb(0x64748b), rgb(0x475569)),
        }
    }

    /// Formats showcased on the Home screen's Supported Formats strip (genuinely supported only).
    pub const HOME_SUPPORTED_FORMATS: &'static [Self] = &[
        Self::Pdf,
        Self::Docx,
        Self::Xlsx,
        Self::Pptx,
        Self::Epub,
        Self::Fb2,
        Self::Html,
        Self::Odt,
        Self::Ods,
        Self::Odp,
        Self::Markdown,
        Self::Json,
        Self::Csv,
        Self::Txt,
        Self::Png,
        Self::Cbz,
    ];
}

/// Renders a crisp folded-corner document icon at `height_px` matching `assets/icons/file-types/`.
///
/// Works cleanly in both dark and light themes and remains sharp from 16 px tabs up to 52 px cards.
pub fn file_type_icon(kind: FileTypeKind, height_px: f32) -> impl IntoElement {
    let w = (height_px * 0.84).round();
    let fold = (height_px * 0.25).max(3.5).round();
    let radius = (height_px * 0.12).max(2.0);
    let (body, corner) = kind.colors();
    let label = kind.label();
    let show_label = height_px >= 24.0;
    let show_lines = height_px >= 32.0;

    let label_size = if label.len() <= 3 {
        (height_px * 0.24).clamp(7.0, 11.5)
    } else {
        (height_px * 0.19).clamp(6.5, 9.5)
    };

    div()
        .relative()
        .flex_none()
        .w(px(w))
        .h(px(height_px))
        .rounded(px(radius))
        .bg(body)
        .overflow_hidden()
        // Folded top-right corner accent
        .child(
            div()
                .absolute()
                .top_0()
                .right_0()
                .w(px(fold))
                .h(px(fold))
                .bg(corner)
                .rounded_bl(px((fold * 0.35).max(1.5))),
        )
        // Subtle ruled document lines for larger sizes
        .when(show_lines, |this| {
            this.child(
                div()
                    .absolute()
                    .top(px((height_px * 0.22).round()))
                    .left(px((w * 0.18).round()))
                    .w(px((w * 0.38).round()))
                    .h(px(2.0))
                    .rounded(px(1.0))
                    .bg(rgba(0xffffff73)),
            )
            .child(
                div()
                    .absolute()
                    .top(px((height_px * 0.34).round()))
                    .left(px((w * 0.18).round()))
                    .w(px((w * 0.56).round()))
                    .h(px(2.0))
                    .rounded(px(1.0))
                    .bg(rgba(0xffffff52)),
            )
        })
        // Contrast pill holding the format abbreviation
        .when(show_label, |this| {
            this.child(
                div()
                    .absolute()
                    .left(px(2.0))
                    .right(px(2.0))
                    .bottom(px((height_px * 0.12).max(2.0).round()))
                    .py(px((height_px * 0.04).max(1.0)))
                    .rounded(px((radius * 0.7).max(1.5)))
                    .bg(rgba(0x00000038))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(label_size))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(0xffffff))
                    .child(label),
            )
        })
        // Tiny dot/bar accent for compact 16–22px tab icons
        .when(!show_label, |this| {
            this.child(
                div()
                    .absolute()
                    .left(px(2.0))
                    .right(px(2.0))
                    .bottom(px(3.0))
                    .h(px(3.0))
                    .rounded(px(1.5))
                    .bg(rgba(0xffffff88)),
            )
        })
}

/// Convenience wrapper rendering a format icon directly from a file path.
pub fn file_icon_for_path(path: &Path, height_px: f32) -> impl IntoElement {
    file_type_icon(FileTypeKind::from_path(path), height_px)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_extensions_case_insensitively_and_honestly() {
        assert_eq!(
            FileTypeKind::from_path(Path::new("A.PDF")),
            FileTypeKind::Pdf
        );
        assert_eq!(
            FileTypeKind::from_path(Path::new("doc.DocX")),
            FileTypeKind::Docx
        );
        assert_eq!(
            FileTypeKind::from_path(Path::new("scan.TIF")),
            FileTypeKind::Tiff
        );
        assert_eq!(
            FileTypeKind::from_path(Path::new("vector.svg")),
            FileTypeKind::Svg
        );
        assert_eq!(
            FileTypeKind::from_path(Path::new("read.md")),
            FileTypeKind::Markdown
        );
        assert_eq!(
            FileTypeKind::from_path(Path::new("issue.cbr")),
            FileTypeKind::Cbr
        );
        assert_eq!(
            FileTypeKind::from_path(Path::new("mystery.xyz")),
            FileTypeKind::Unknown
        );

        // Unsupported formats must not appear in the Home Supported Formats showcase.
        assert!(!FileTypeKind::HOME_SUPPORTED_FORMATS.contains(&FileTypeKind::Cbr));
        assert!(!FileTypeKind::HOME_SUPPORTED_FORMATS.contains(&FileTypeKind::Svg));
        assert!(!FileTypeKind::HOME_SUPPORTED_FORMATS.contains(&FileTypeKind::Unknown));
    }
}
