//! Spec 4+ stores authoritative Kramdown separately from a lossy inline
//! projection. Never synthesize one from the other when saving a document.
use crate::{Error, Result};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag};
use serde::{
    Deserialize, Deserializer,
    de::{self, MapAccess, SeqAccess, Visitor},
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    fmt,
};

const MARKER: &str = "custom-sy-table-rich";

fn invalid() -> Error {
    Error::Invalid("富表格版本、单元格位置或 Kramdown 源无效，已保留原文件")
}

// Check raw keys before relying on Value's last-write-wins semantics.
// Projection fields are extensible, so check unknown keys as well. The
// visitor holds only the keys on the current path, never a second tree.
struct Unique;
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        d.deserialize_any(Unique)
    }
}
impl<'de> Visitor<'de> for Unique {
    type Value = Self;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON with unique object fields")
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> std::result::Result<Self, M::Error> {
        let mut seen = HashSet::new();
        while let Some(key) = map.next_key::<String>()? {
            if !seen.insert(key) {
                return Err(de::Error::custom("duplicate field"));
            }
            map.next_value::<Unique>()?;
        }
        Ok(self)
    }
    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> std::result::Result<Self, S::Error> {
        while seq.next_element::<Unique>()?.is_some() {}
        Ok(self)
    }
    fn visit_unit<E>(self) -> std::result::Result<Self, E> {
        Ok(self)
    }
    fn visit_bool<E>(self, _: bool) -> std::result::Result<Self, E> {
        Ok(self)
    }
    fn visit_str<E>(self, _: &str) -> std::result::Result<Self, E> {
        Ok(self)
    }
    fn visit_i64<E>(self, _: i64) -> std::result::Result<Self, E> {
        Ok(self)
    }
    fn visit_u64<E>(self, _: u64) -> std::result::Result<Self, E> {
        Ok(self)
    }
    fn visit_f64<E>(self, _: f64) -> std::result::Result<Self, E> {
        Ok(self)
    }
}

pub fn validate(raw: &str, root: &Value) -> Result<()> {
    if raw.contains("TableCellRich") || raw.contains("\\u") {
        serde_json::from_str::<Unique>(raw.trim_start_matches('\u{feff}'))
            .map_err(|_| invalid())?;
    }
    validate_tree(root)
}

/// Exact unrendered source. Call only on cells of a validated document.
pub fn source(cell: &Value) -> Option<&str> {
    cell.get("TableCellRich")?.get("content")?.as_str()
}

// This is a structural screen, not an HTML sanitizer. The caller must
// display content as inert text, including SiYuan span markup and links.
fn check_fragment(text: &str) -> Result<()> {
    if text.contains('\0') {
        return Err(invalid());
    }
    let options = Options::ENABLE_TABLES | Options::ENABLE_MATH;
    for event in Parser::new_ext(text, options) {
        let forbidden = match event {
            Event::Start(Tag::Table(_)) | Event::Rule => true,
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
                matches!(
                    info.split_whitespace()
                        .next()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .as_str(),
                    "abc"
                        | "echarts"
                        | "flowchart"
                        | "graphviz"
                        | "infographic"
                        | "mermaid"
                        | "mindmap"
                        | "plantuml"
                )
            }
            Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                dest_url.chars().any(char::is_control)
                    || dest_url.trim().split_once(':').is_some_and(|(scheme, _)| {
                        matches!(
                            scheme.to_ascii_lowercase().as_str(),
                            "javascript"
                                | "vbscript"
                                | "data"
                                | "blob"
                                | "filesystem"
                                | "about"
                                | "chrome"
                                | "chrome-extension"
                                | "devtools"
                                | "view-source"
                                | "resource"
                                | "moz-extension"
                        )
                    })
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                let tag = html
                    .trim()
                    .trim_start_matches('<')
                    .trim_start_matches('/')
                    .split([' ', '\t', '\r', '\n', '/', '>'])
                    .next()
                    .unwrap_or("");
                !matches!(
                    tag.to_ascii_lowercase().as_str(),
                    "span"
                        | "br"
                        | "kbd"
                        | "u"
                        | "sup"
                        | "sub"
                        | "s"
                        | "mark"
                        | "strong"
                        | "em"
                        | "code"
                )
            }
            _ => false,
        };
        if forbidden {
            return Err(invalid());
        }
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
enum Context {
    Other,
    Table,
    Head,
    Row,
    Projection,
}

fn walk(node: &Value, context: Context, supported: bool) -> Result<()> {
    let kind = node["Type"].as_str().unwrap_or("");
    if node.as_object().is_some_and(|fields| {
        fields.keys().any(|key| {
            ["TableCellRich", "Children", "Type", "Spec"]
                .iter()
                .any(|name| key != name && key.eq_ignore_ascii_case(name))
        })
    }) || (node["Properties"][MARKER] == "1" && kind != "NodeTable")
    {
        return Err(invalid());
    }
    let next = if let Some(payload) = node.get("TableCellRich") {
        if !supported
            || context != Context::Row
            || kind != "NodeTableCell"
            || payload.as_object().is_none_or(|obj| obj.len() != 3)
            || payload["spec"].as_u64() != Some(1)
            || payload["format"] != "kramdown"
        {
            return Err(invalid());
        }
        check_fragment(source(node).ok_or_else(invalid)?)?;
        Context::Projection
    } else if context == Context::Projection {
        if node["ID"].as_str().is_some_and(|id| !id.is_empty())
            || matches!(
                kind,
                "" | "NodeDocument"
                    | "NodeTable"
                    | "NodeTableHead"
                    | "NodeTableRow"
                    | "NodeTableCell"
                    | "NodeParagraph"
                    | "NodeHeading"
                    | "NodeList"
                    | "NodeListItem"
                    | "NodeBlockquote"
                    | "NodeCodeBlock"
                    | "NodeMathBlock"
                    | "NodeHTMLBlock"
                    | "NodeSuperBlock"
                    | "NodeAttributeView"
            )
        {
            return Err(invalid());
        }
        Context::Projection
    } else {
        match (kind, context) {
            ("NodeTable", _) => Context::Table,
            ("NodeTableHead", Context::Table) => Context::Head,
            ("NodeTableRow", Context::Table | Context::Head) => Context::Row,
            _ => Context::Other,
        }
    };
    if !node["Children"].is_null() {
        for child in node["Children"].as_array().ok_or_else(invalid)? {
            walk(child, next, supported)?;
        }
    }
    Ok(())
}

pub fn validate_tree(root: &Value) -> Result<()> {
    let supported = root["Type"] == "NodeDocument"
        && matches!(root["Spec"].as_str(), Some("4" | "5" | "6" | "7"));
    walk(root, Context::Other, supported)
}

// Coordinates are relative to the table, allowing unrelated blocks to
// change index. Keep the entire cell, including unknown projection fields.
type Cells<'a> = BTreeMap<&'a str, Vec<(Vec<usize>, &'a Value)>>;
fn collect<'a>(node: &'a Value, table: &'a str, path: &mut Vec<usize>, cells: &mut Cells<'a>) {
    if node.get("TableCellRich").is_some() {
        cells.entry(table).or_default().push((path.clone(), node));
        return;
    }
    if let Some(children) = node["Children"].as_array() {
        let mut relative = Vec::new();
        let (table, path) = if node["Type"] == "NodeTable" {
            (node["ID"].as_str().unwrap_or(""), &mut relative)
        } else {
            (table, path)
        };
        for (i, child) in children.iter().enumerate() {
            path.push(i);
            collect(child, table, path, cells);
            path.pop();
        }
    }
}

pub fn check_edit(before: &Value, after: &Value) -> Result<()> {
    let mut old = Cells::new();
    let mut new = Cells::new();
    collect(before, "", &mut vec![], &mut old);
    collect(after, "", &mut vec![], &mut new);
    if old != new {
        return Err(Error::Invalid(
            "富表格单元格只读，不能修改或删除源文本及其行内投影",
        ));
    }
    validate_tree(after)
}
