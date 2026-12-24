//! UI-independent JSON, YAML, TOML, and XML parsing, validation diagnostics,
//! formatting, and depth-limited tree model.

use std::io::{Cursor, Read};
use std::sync::Arc;

use omniview_core::{AppError, ErrorCategory, Result};
use omniview_document_editor::{Diagnostic, line_col_for_byte};
use omniview_document_jobs::CancellationToken;
use omniview_document_model::{
    DocumentCapabilities, DocumentMetadata, FormatId, OpenedDocument, SearchMatch,
};
use omniview_document_registry::FormatFactory;
use omniview_document_source::DocumentSource;
use quick_xml::events::Event as XmlEvent;
use quick_xml::{Reader as XmlReader, Writer as XmlWriter};
use serde_json::Value as JsonValue;
use toml::Value as TomlValue;
use yaml_rust::{Yaml, YamlEmitter, YamlLoader};

/// Maximum recursion depth allowed while building the structured inspection tree.
pub const MAX_TREE_DEPTH: usize = 64;
/// Maximum child nodes materialized per container so huge JSON arrays/objects stay responsive.
pub const MAX_CONTAINER_CHILDREN: usize = 500;

/// Supported structured-data formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StructuredKind {
    Json,
    Yaml,
    Toml,
    Xml,
}

impl StructuredKind {
    pub fn from_extension(ext: Option<&str>) -> Option<Self> {
        match ext.map(|e| e.to_ascii_lowercase()).as_deref() {
            Some("json") => Some(Self::Json),
            Some("yaml" | "yml") => Some(Self::Yaml),
            Some("toml") => Some(Self::Toml),
            Some("xml" | "svg" | "xhtml") => Some(Self::Xml),
            _ => None,
        }
    }

    pub const fn syntax_token(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Yaml => "yaml",
            Self::Toml => "toml",
            Self::Xml => "xml",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Json => "JSON",
            Self::Yaml => "YAML",
            Self::Toml => "TOML",
            Self::Xml => "XML",
        }
    }
}

/// Format-neutral node displayed in the collapsible tree inspector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataNode {
    pub key: String,
    pub value_summary: String,
    pub copy_value: String,
    pub children: Vec<DataNode>,
}

/// Opened structured-data document with validation status and optional tree.
#[derive(Debug, Clone)]
pub struct StructuredDocument {
    pub kind: StructuredKind,
    pub raw_source: String,
    pub tree: Option<DataNode>,
    pub diagnostic: Option<Diagnostic>,
    pub metadata: DocumentMetadata,
}

impl StructuredDocument {
    pub fn from_source(source: &dyn DocumentSource) -> Result<Self> {
        let mut raw_source = String::new();
        source
            .open_read()?
            .read_to_string(&mut raw_source)
            .map_err(|err| {
                AppError::new(
                    ErrorCategory::MalformedDocument,
                    "read_structured",
                    "file is not valid UTF-8 text",
                )
                .with_source(err)
            })?;
        let kind = sniff_structured_kind(raw_source.as_bytes())
            .or_else(|| StructuredKind::from_extension(source.extension_hint()))
            .ok_or_else(|| {
                AppError::new(
                    ErrorCategory::UnsupportedFormat,
                    "open_structured",
                    "expected a JSON, YAML, TOML, or XML file",
                )
            })?;

        Ok(Self::parse(
            kind,
            raw_source,
            Some(source.display_name().to_owned()),
        ))
    }

    pub fn parse(kind: StructuredKind, raw_source: String, title: Option<String>) -> Self {
        let (tree, diagnostic) = validate_and_build_tree(kind, &raw_source);
        let line_count = raw_source.lines().count().max(1);
        let metadata = DocumentMetadata {
            title,
            byte_len: Some(raw_source.len() as u64),
            page_count: Some(line_count),
            ..Default::default()
        };
        Self {
            kind,
            raw_source,
            tree,
            diagnostic,
            metadata,
        }
    }
}

impl OpenedDocument for StructuredDocument {
    fn format_id(&self) -> FormatId {
        self.kind.syntax_token()
    }

    fn metadata(&self) -> &DocumentMetadata {
        &self.metadata
    }

    fn capabilities(&self) -> DocumentCapabilities {
        DocumentCapabilities {
            searchable: true,
            selectable_text: true,
            has_outline: self.tree.is_some(),
            ..Default::default()
        }
    }

    fn search(&self, query: &str) -> Result<Vec<SearchMatch>> {
        let needle = query.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return Ok(Vec::new());
        }
        let mut hits = Vec::new();
        for (idx, line) in self.raw_source.lines().enumerate() {
            if line.to_ascii_lowercase().contains(&needle) {
                hits.push(SearchMatch {
                    page_index: Some(idx),
                    excerpt: line.trim().chars().take(120).collect(),
                    byte_offset: None,
                });
                if hits.len() >= 200 {
                    break;
                }
            }
        }
        Ok(hits)
    }
}

/// Validates JSON, YAML, TOML, or XML and returns either a root [`DataNode`] tree or a [`Diagnostic`].
pub fn validate_and_build_tree(
    kind: StructuredKind,
    input: &str,
) -> (Option<DataNode>, Option<Diagnostic>) {
    match kind {
        StructuredKind::Json => match serde_json::from_str::<JsonValue>(input) {
            Ok(val) => (Some(json_to_node("$".to_owned(), &val, 0)), None),
            Err(err) => (
                None,
                Some(Diagnostic {
                    line: err.line(),
                    column: err.column(),
                    message: err.to_string(),
                }),
            ),
        },
        StructuredKind::Yaml => match YamlLoader::load_from_str(input) {
            Ok(docs) => {
                if docs.is_empty() {
                    (
                        Some(DataNode {
                            key: "$".to_owned(),
                            value_summary: "empty".to_owned(),
                            copy_value: String::new(),
                            children: Vec::new(),
                        }),
                        None,
                    )
                } else if docs.len() == 1 {
                    (Some(yaml_to_node("$".to_owned(), &docs[0], 0)), None)
                } else {
                    let children = docs
                        .iter()
                        .enumerate()
                        .map(|(i, doc)| yaml_to_node(format!("doc[{i}]"), doc, 1))
                        .collect();
                    (
                        Some(DataNode {
                            key: "$".to_owned(),
                            value_summary: format!("{} documents", docs.len()),
                            copy_value: input.to_owned(),
                            children,
                        }),
                        None,
                    )
                }
            }
            Err(err) => {
                let marker = err.marker();
                (
                    None,
                    Some(Diagnostic {
                        line: marker.line(),
                        column: marker.col() + 1,
                        message: err.to_string(),
                    }),
                )
            }
        },
        StructuredKind::Toml => match toml::from_str::<TomlValue>(input) {
            Ok(val) => (Some(toml_to_node("$".to_owned(), &val, 0)), None),
            Err(err) => {
                let (line, column) = err
                    .span()
                    .map(|span| line_col_for_byte(input, span.start))
                    .unwrap_or((1, 1));
                (
                    None,
                    Some(Diagnostic {
                        line,
                        column,
                        message: err.message().to_owned(),
                    }),
                )
            }
        },
        StructuredKind::Xml => parse_xml_tree(input),
    }
}

/// Pretty-formats valid JSON, YAML, TOML, or XML, returning a [`Diagnostic`] on invalid input.
pub fn format_structured(
    kind: StructuredKind,
    input: &str,
) -> std::result::Result<String, Diagnostic> {
    match kind {
        StructuredKind::Json => {
            let val: JsonValue = serde_json::from_str(input).map_err(|err| Diagnostic {
                line: err.line(),
                column: err.column(),
                message: err.to_string(),
            })?;
            serde_json::to_string_pretty(&val).map_err(|err| Diagnostic {
                line: 1,
                column: 1,
                message: err.to_string(),
            })
        }
        StructuredKind::Yaml => {
            let docs = YamlLoader::load_from_str(input).map_err(|err| {
                let marker = err.marker();
                Diagnostic {
                    line: marker.line(),
                    column: marker.col() + 1,
                    message: err.to_string(),
                }
            })?;
            let mut out = String::new();
            for (i, doc) in docs.iter().enumerate() {
                if i > 0 {
                    out.push_str("\n---\n");
                }
                let mut emitter = YamlEmitter::new(&mut out);
                emitter.dump(doc).map_err(|err| Diagnostic {
                    line: 1,
                    column: 1,
                    message: err.to_string(),
                })?;
            }
            Ok(out)
        }
        StructuredKind::Toml => {
            let val: TomlValue = toml::from_str(input).map_err(|err| {
                let (line, column) = err
                    .span()
                    .map(|span| line_col_for_byte(input, span.start))
                    .unwrap_or((1, 1));
                Diagnostic {
                    line,
                    column,
                    message: err.message().to_owned(),
                }
            })?;
            toml::to_string_pretty(&val).map_err(|err| Diagnostic {
                line: 1,
                column: 1,
                message: err.to_string(),
            })
        }
        StructuredKind::Xml => format_xml(input),
    }
}

fn parse_xml_tree(input: &str) -> (Option<DataNode>, Option<Diagnostic>) {
    let mut reader = XmlReader::from_str(input);
    reader.config_mut().trim_text(true);
    let mut stack: Vec<DataNode> = vec![DataNode {
        key: "$".to_owned(),
        value_summary: "document".to_owned(),
        copy_value: String::new(),
        children: Vec::new(),
    }];
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(XmlEvent::Start(e)) => {
                if stack.len() > MAX_TREE_DEPTH {
                    let (line, column) =
                        line_col_for_byte(input, reader.buffer_position() as usize);
                    return (
                        None,
                        Some(Diagnostic {
                            line,
                            column,
                            message: "XML exceeds maximum nesting depth".to_owned(),
                        }),
                    );
                }
                stack.push(xml_element_node(&e));
            }
            Ok(XmlEvent::Empty(e)) => {
                let node = xml_element_node(&e);
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(node);
                }
            }
            Ok(XmlEvent::End(_)) => {
                if stack.len() > 1
                    && let Some(node) = stack.pop()
                    && let Some(parent) = stack.last_mut()
                {
                    parent.children.push(node);
                }
            }
            Ok(XmlEvent::Text(t)) => {
                let text = t.trim();
                if !text.is_empty()
                    && let Some(parent) = stack.last_mut()
                {
                    parent.value_summary = format!("\"{text}\"");
                    parent.copy_value = text.to_owned();
                }
            }
            Ok(XmlEvent::DocType(_)) => {
                // Reject DTDs to mitigate XXE / Billion Laughs attacks.
                let (line, column) = line_col_for_byte(input, reader.buffer_position() as usize);
                return (
                    None,
                    Some(Diagnostic {
                        line,
                        column,
                        message: "XML DOCTYPE/DTD declarations are blocked for security".to_owned(),
                    }),
                );
            }
            Ok(XmlEvent::Eof) => break,
            Err(err) => {
                let (line, column) = line_col_for_byte(input, reader.buffer_position() as usize);
                return (
                    None,
                    Some(Diagnostic {
                        line,
                        column,
                        message: err.to_string(),
                    }),
                );
            }
            _ => {}
        }
        buf.clear();
    }

    (stack.into_iter().next(), None)
}

fn xml_element_node(elem: &quick_xml::events::BytesStart<'_>) -> DataNode {
    let key = elem.name().as_ref().to_owned();
    let mut children = Vec::new();
    for attr in elem.attributes().flatten() {
        let attr_key = format!("@{}", attr.key.as_ref());
        let attr_val = attr.value.into_owned();
        children.push(DataNode {
            key: attr_key,
            value_summary: format!("\"{attr_val}\""),
            copy_value: attr_val,
            children: Vec::new(),
        });
    }
    DataNode {
        key,
        value_summary: String::new(),
        copy_value: String::new(),
        children,
    }
}

fn format_xml(input: &str) -> std::result::Result<String, Diagnostic> {
    let mut reader = XmlReader::from_str(input);
    reader.config_mut().trim_text(true);
    let mut writer = XmlWriter::new_with_indent(Cursor::new(Vec::new()), b' ', 2);
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(XmlEvent::DocType(_)) => {
                let (line, column) = line_col_for_byte(input, reader.buffer_position() as usize);
                return Err(Diagnostic {
                    line,
                    column,
                    message: "XML DOCTYPE/DTD declarations are blocked for security".to_owned(),
                });
            }
            Ok(XmlEvent::Eof) => break,
            Ok(event) => {
                writer.write_event(event).map_err(|err| Diagnostic {
                    line: 1,
                    column: 1,
                    message: err.to_string(),
                })?;
            }
            Err(err) => {
                let (line, column) = line_col_for_byte(input, reader.buffer_position() as usize);
                return Err(Diagnostic {
                    line,
                    column,
                    message: err.to_string(),
                });
            }
        }
        buf.clear();
    }

    String::from_utf8(writer.into_inner().into_inner()).map_err(|err| Diagnostic {
        line: 1,
        column: 1,
        message: err.to_string(),
    })
}

fn json_to_node(key: String, val: &JsonValue, depth: usize) -> DataNode {
    if depth >= MAX_TREE_DEPTH {
        return max_depth_node(key);
    }
    match val {
        JsonValue::Null => leaf_node(key, "null", "null"),
        JsonValue::Bool(b) => leaf_node(key, b.to_string(), b.to_string()),
        JsonValue::Number(n) => leaf_node(key, n.to_string(), n.to_string()),
        JsonValue::String(s) => leaf_node(key, format!("\"{s}\""), s.clone()),
        JsonValue::Array(items) => {
            let cap = items.len().min(MAX_CONTAINER_CHILDREN);
            let mut children: Vec<DataNode> = items
                .iter()
                .take(cap)
                .enumerate()
                .map(|(i, item)| json_to_node(format!("[{i}]"), item, depth + 1))
                .collect();
            if items.len() > cap {
                children.push(leaf_node(
                    "…".to_owned(),
                    format!("{} more items omitted", items.len() - cap),
                    "",
                ));
            }
            DataNode {
                key,
                value_summary: format!("[{}]", items.len()),
                copy_value: format!("[{} items]", items.len()),
                children,
            }
        }
        JsonValue::Object(map) => {
            let cap = map.len().min(MAX_CONTAINER_CHILDREN);
            let mut children: Vec<DataNode> = map
                .iter()
                .take(cap)
                .map(|(k, v)| json_to_node(k.clone(), v, depth + 1))
                .collect();
            if map.len() > cap {
                children.push(leaf_node(
                    "…".to_owned(),
                    format!("{} more keys omitted", map.len() - cap),
                    "",
                ));
            }
            DataNode {
                key,
                value_summary: format!("{{{}}}", map.len()),
                copy_value: format!("{{{} keys}}", map.len()),
                children,
            }
        }
    }
}

fn yaml_to_node(key: String, val: &Yaml, depth: usize) -> DataNode {
    if depth >= MAX_TREE_DEPTH {
        return max_depth_node(key);
    }
    match val {
        Yaml::Null => leaf_node(key, "null", "null"),
        Yaml::Boolean(b) => leaf_node(key, b.to_string(), b.to_string()),
        Yaml::Integer(i) => leaf_node(key, i.to_string(), i.to_string()),
        Yaml::Real(r) => leaf_node(key, r.clone(), r.clone()),
        Yaml::String(s) => leaf_node(key, format!("\"{s}\""), s.clone()),
        Yaml::Array(items) => DataNode {
            key,
            value_summary: format!("[{}]", items.len()),
            copy_value: format!("[{} items]", items.len()),
            children: items
                .iter()
                .enumerate()
                .map(|(i, item)| yaml_to_node(format!("[{i}]"), item, depth + 1))
                .collect(),
        },
        Yaml::Hash(map) => DataNode {
            key,
            value_summary: format!("{{{}}}", map.len()),
            copy_value: format!("{{{} keys}}", map.len()),
            children: map
                .iter()
                .map(|(k, v)| yaml_to_node(yaml_key_string(k), v, depth + 1))
                .collect(),
        },
        other => leaf_node(key, format!("{other:?}"), format!("{other:?}")),
    }
}

fn toml_to_node(key: String, val: &TomlValue, depth: usize) -> DataNode {
    if depth >= MAX_TREE_DEPTH {
        return max_depth_node(key);
    }
    match val {
        TomlValue::String(s) => leaf_node(key, format!("\"{s}\""), s.clone()),
        TomlValue::Integer(i) => leaf_node(key, i.to_string(), i.to_string()),
        TomlValue::Float(f) => leaf_node(key, f.to_string(), f.to_string()),
        TomlValue::Boolean(b) => leaf_node(key, b.to_string(), b.to_string()),
        TomlValue::Datetime(dt) => leaf_node(key, dt.to_string(), dt.to_string()),
        TomlValue::Array(items) => DataNode {
            key,
            value_summary: format!("[{}]", items.len()),
            copy_value: format!("[{} items]", items.len()),
            children: items
                .iter()
                .take(MAX_CONTAINER_CHILDREN)
                .enumerate()
                .map(|(i, item)| toml_to_node(format!("[{i}]"), item, depth + 1))
                .collect(),
        },
        TomlValue::Table(map) => DataNode {
            key,
            value_summary: format!("{{{}}}", map.len()),
            copy_value: format!("{{{} keys}}", map.len()),
            children: map
                .iter()
                .take(MAX_CONTAINER_CHILDREN)
                .map(|(k, v)| toml_to_node(k.clone(), v, depth + 1))
                .collect(),
        },
    }
}

fn leaf_node(key: String, summary: impl Into<String>, copy_value: impl Into<String>) -> DataNode {
    DataNode {
        key,
        value_summary: summary.into(),
        copy_value: copy_value.into(),
        children: Vec::new(),
    }
}

fn max_depth_node(key: String) -> DataNode {
    leaf_node(key, "<max depth reached>", "")
}

fn yaml_key_string(val: &Yaml) -> String {
    match val {
        Yaml::String(s) => s.clone(),
        Yaml::Integer(i) => i.to_string(),
        Yaml::Boolean(b) => b.to_string(),
        other => format!("{other:?}"),
    }
}

/// Lightweight registry factory for JSON, YAML, TOML, and XML files.
#[derive(Debug, Default)]
pub struct StructuredFormatFactory;

fn sniff_structured_kind(header: &[u8]) -> Option<StructuredKind> {
    let trimmed = header.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(header);
    let start = trimmed
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(trimmed.len());
    let sample = &trimmed[start..];
    if sample.starts_with(b"<?xml") {
        Some(StructuredKind::Xml)
    } else {
        None
    }
}

impl FormatFactory for StructuredFormatFactory {
    fn id(&self) -> FormatId {
        "structured-data"
    }

    fn display_name(&self) -> &'static str {
        "JSON / YAML / TOML / XML"
    }

    fn priority(&self) -> i32 {
        15
    }

    fn matches_magic(&self, header: &[u8]) -> bool {
        sniff_structured_kind(header).is_some()
    }

    fn matches(&self, header: &[u8], extension_hint: Option<&str>) -> bool {
        sniff_structured_kind(header).is_some()
            || StructuredKind::from_extension(extension_hint).is_some()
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
                "open_structured",
                "cancelled before reading",
            ));
        }
        Ok(Box::new(StructuredDocument::from_source(source.as_ref())?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_formats_and_builds_json_tree() {
        let raw = r#"{"app":"omniview","features":["pdf","md"]}"#;
        let pretty = format_structured(StructuredKind::Json, raw).expect("format json");
        assert!(pretty.contains("\n  \"app\": \"omniview\""));

        let (tree, diag) = validate_and_build_tree(StructuredKind::Json, &pretty);
        assert!(diag.is_none());
        let root = tree.expect("root");
        assert_eq!(root.children.len(), 2);
        assert_eq!(root.children[0].key, "app");
        assert_eq!(root.children[0].copy_value, "omniview");

        let (bad_tree, bad_diag) = validate_and_build_tree(StructuredKind::Json, "{\n  \"a\": \n}");
        assert!(bad_tree.is_none());
        assert!(bad_diag.expect("diagnostic").line >= 2);
    }

    #[test]
    fn validates_and_reports_yaml_errors() {
        let raw = "name: omniview\nitems:\n  - pdf\n  - markdown\n";
        let (tree, diag) = validate_and_build_tree(StructuredKind::Yaml, raw);
        assert!(diag.is_none());
        assert_eq!(tree.expect("yaml root").children.len(), 2);

        let formatted = format_structured(StructuredKind::Yaml, raw).expect("format yaml");
        assert!(formatted.contains("name: omniview"));

        let (bad_tree, bad_diag) = validate_and_build_tree(StructuredKind::Yaml, "a: [1, 2\nb: 3");
        assert!(bad_tree.is_none());
        assert!(bad_diag.is_some());
    }

    #[test]
    fn validates_and_formats_toml_and_xml_with_dtd_blocking() {
        let toml_raw = "[app]\nname = \"omniview\"\n";
        let (toml_tree, toml_diag) = validate_and_build_tree(StructuredKind::Toml, toml_raw);
        assert!(toml_diag.is_none());
        assert_eq!(toml_tree.expect("toml root").children[0].key, "app");
        assert!(format_structured(StructuredKind::Toml, toml_raw).is_ok());

        let (bad_toml, bad_toml_diag) = validate_and_build_tree(StructuredKind::Toml, "name = [");
        assert!(bad_toml.is_none());
        assert!(bad_toml_diag.is_some());

        let xml_raw = "<root id=\"1\"><item>ok</item></root>";
        let (xml_tree, xml_diag) = validate_and_build_tree(StructuredKind::Xml, xml_raw);
        assert!(xml_diag.is_none());
        let root = xml_tree.expect("xml root");
        assert_eq!(root.children[0].key, "root");
        let pretty_xml = format_structured(StructuredKind::Xml, xml_raw).expect("format xml");
        assert!(pretty_xml.contains("\n  <item>ok</item>"));

        // DTD / XXE must be blocked.
        let xxe = "<!DOCTYPE lol [<!ENTITY lol \"lol\">]><root/>";
        let (xxe_tree, xxe_diag) = validate_and_build_tree(StructuredKind::Xml, xxe);
        assert!(xxe_tree.is_none());
        assert!(xxe_diag.expect("dtd blocked").message.contains("blocked"));
    }

    #[test]
    fn large_json_array_caps_children_without_pretty_copying() {
        let items: Vec<String> = (0..650).map(|i| format!("{{\"id\":{i}}}")).collect();
        let raw = format!("[{}]", items.join(","));
        let (tree, diag) = validate_and_build_tree(StructuredKind::Json, &raw);
        assert!(diag.is_none());
        let root = tree.expect("large json root");
        assert_eq!(root.value_summary, "[650]");
        assert_eq!(root.copy_value, "[650 items]");
        assert_eq!(root.children.len(), MAX_CONTAINER_CHILDREN + 1);
        assert_eq!(
            root.children.last().unwrap().value_summary,
            "150 more items omitted"
        );
    }
}
