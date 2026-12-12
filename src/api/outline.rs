//! Local administrator view, with SiYuan's default editor/export preferences.
//! Outline expansion is independent of the fold attribute on a body heading.
//! Expansion storage and user-specific numbering presets are not imported.
use super::{
    Document, INVALID_ID, bad_type, escape, load,
    order::{children, id},
    safe_link, snippet_style, valid,
};
use crate::{Error, Result, attributes, siyuan};
use rusqlite::Connection;
use serde_json::{Value, json};

const OUTLINE: &str = "/api/outline/getDocOutline";
const LARGE: Error = Error::Invalid("大纲返回内容过大");
const LIMIT: usize = 32 * 1024 * 1024;

fn field<'a>(n: &'a Value, key: &str) -> &'a str {
    n[key].as_str().unwrap_or_default()
}

fn plain(out: &mut String, text: &str) {
    out.push_str(&siyuan::encode_mark(text).replace(' ', "&nbsp;"));
}

// TextMark fields already contain Lute entities. Preserve these while
// escaping raw delimiters left by third-party writers.
fn escaped(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
}
fn attr(out: &mut String, key: &str, value: &str) {
    out.push(' ');
    out.push_str(key);
    out.push_str("=\"");
    escaped(out, value);
    out.push('"');
}

fn mark(out: &mut String, node: &Value, previous_tag: bool) {
    let kinds = field(node, "TextMarkType");
    let mut text = field(node, "TextMarkTextContent");
    let boundary = kinds
        .split_whitespace()
        .any(|k| matches!(k, "tag" | "code" | "kbd" | "sup" | "sub"));
    if previous_tag && kinds.split_whitespace().any(|k| k == "tag") {
        out.push(' ');
    }
    if boundary {
        out.push('\u{200b}');
    }
    out.push_str("<span");
    attr(out, "data-type", kinds);
    // Even a malformed repeated mark must emit each potentially long
    // attribute only once.
    let mut emitted = Vec::new();
    for kind in kinds.split_whitespace() {
        if emitted.contains(&kind) {
            continue;
        }
        match kind {
            "block-ref" => {
                let target = field(node, "TextMarkBlockRefID");
                attr(out, "data-subtype", field(node, "TextMarkBlockRefSubtype"));
                attr(out, "data-id", target);
                if text
                    .trim_matches(|c: char| c.is_whitespace() || c == '\u{200b}')
                    .is_empty()
                {
                    text = target;
                }
            }
            "a" => {
                let dest = field(node, "TextMarkAHref");
                let decoded = siyuan::decode_entities(dest);
                attr(
                    out,
                    "data-href",
                    if safe_link(&decoded) { dest } else { "" },
                );
                let title = field(node, "TextMarkATitle");
                if !title.is_empty() {
                    attr(out, "data-title", title);
                }
            }
            "inline-math" => {
                attr(out, "data-subtype", "math");
                attr(
                    out,
                    "data-content",
                    &field(node, "TextMarkInlineMathContent").replace("_esc_newline_", "\n"),
                );
                out.push_str(" contenteditable=\"false\" class=\"render-node\"");
            }
            "inline-memo" => attr(
                out,
                "data-inline-memo-content",
                &siyuan::encode_mark(
                    &field(node, "TextMarkInlineMemoContent").replace("_esc_newline_", "\n"),
                ),
            ),
            "file-annotation-ref" => attr(
                out,
                "data-id",
                &siyuan::encode_mark(field(node, "TextMarkFileAnnotationRefID")),
            ),
            _ => continue,
        }
        emitted.push(kind);
    }
    if let Some(css) = snippet_style(node) {
        attr(out, "style", &siyuan::encode_mark(&css));
    }
    out.push('>');
    if boundary {
        out.push('\u{2060}');
    }
    escaped(out, text);
    out.push_str("</span>");
    if boundary {
        out.push('\u{200b}');
    }
}

fn inline(out: &mut String, node: &Value) -> Result<()> {
    let mut previous_tag = false;
    for child in children(node) {
        match field(child, "Type") {
            "NodeText" | "NodeLinkText" | "NodeCodeBlockCode" | "NodeMathBlockContent" => {
                plain(out, field(child, "Data"))
            }
            "NodeBackslashContent" => out.push_str(&siyuan::encode_mark(field(child, "Data"))),
            "NodeTextMark" => mark(out, child, previous_tag),
            // Keep the label without embedding image URLs or editor controls.
            "NodeImage" | "NodeEmoji" => {
                let preferred = if child["Type"] == "NodeImage" {
                    "NodeLinkText"
                } else {
                    "NodeEmojiUnicode"
                };
                let label = children(child)
                    .iter()
                    .find(|n| n["Type"] == preferred)
                    .or_else(|| {
                        children(child)
                            .iter()
                            .find(|n| n["Type"] == "NodeEmojiAlias")
                    });
                if let Some(label) = label {
                    plain(out, field(label, "Data"));
                }
            }
            _ => inline(out, child)?,
        }
        if out.len() > LIMIT {
            return Err(LARGE);
        }
        previous_tag = field(child, "TextMarkType")
            .split_whitespace()
            .any(|k| k == "tag");
    }
    Ok(())
}

fn render(node: &Value) -> Result<String> {
    let mut out = String::new();
    let css = snippet_style(node);
    if let Some(value) = &css {
        out.push_str("<span style=\"");
        out.push_str(&escape(value));
        out.push_str("\">");
    }
    inline(&mut out, node)?;
    if css.is_some() {
        out.push_str("</span>");
    }
    Ok(out.trim().replace('\n', ""))
}

struct Heading<'a> {
    node: &'a Value,
    level: u64,
    number: Option<String>,
}

fn collect<'a>(node: &'a Value, out: &mut Vec<Heading<'a>>) -> Result<()> {
    match field(node, "Type") {
        "NodeBlockquote" | "NodeCallout" | "NodeTabItem" | "NodeBlockQueryEmbed" => (),
        "NodeHeading" => {
            let level = node["HeadingLevel"]
                .as_u64()
                .filter(|v| (1..=6).contains(v))
                .ok_or(Error::Invalid("标题层级无效"))?;
            out.push(Heading {
                node,
                level,
                number: None,
            });
        }
        _ => {
            for child in children(node) {
                collect(child, out)?;
            }
        }
    }
    Ok(())
}

fn number(headings: &mut [Heading<'_>]) {
    // Skipped levels do not introduce zeros. A shallower heading can be a
    // sibling of an earlier, deeper heading if they have the same parent.
    let mut levels = vec![];
    let mut counts = [0u32; 6];
    for h in headings {
        while levels.last().is_some_and(|n| *n >= h.level) {
            levels.pop();
        }
        let depth = levels.len();
        counts[depth] += 1;
        counts[depth + 1..].fill(0);
        levels.push(h.level);
        h.number = Some(
            counts[..=depth]
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join("."),
        );
    }
}

fn numbered(doc: &Value) -> bool {
    doc["Properties"]["custom-sy-heading-number"]
        .as_str()
        .is_some_and(|value| attributes::decode(value) == "true")
}

/// Use the document's heading-number override and the default decimal preset.
/// Input is the document tree, including its root Properties.
pub fn heading_numbers(doc: &Value) -> Result<Value> {
    if !numbered(doc) {
        return Ok(json!({}));
    }
    let mut headings = vec![];
    collect(doc, &mut headings)?;
    number(&mut headings);
    Ok(Value::Object(
        headings
            .into_iter()
            .filter_map(|h| h.number.map(|n| (id(h.node).to_owned(), Value::String(n))))
            .collect(),
    ))
}

struct Outline<'a> {
    doc: &'a Document,
    path: String,
    headings: std::iter::Peekable<std::vec::IntoIter<Heading<'a>>>,
    remaining: usize,
}

impl Outline<'_> {
    fn branch(&mut self, parent: u64, depth: usize) -> Result<Vec<Value>> {
        let mut result = Vec::new();
        while self.headings.peek().is_some_and(|h| h.level > parent) {
            let h = self.headings.next().unwrap();
            let name = render(h.node)?;
            let doc = self.doc;
            self.remaining = self
                .remaining
                .checked_sub(
                    name.len()
                        + id(h.node).len()
                        + doc.book.len()
                        + self.path.len()
                        + id(&doc.root).len()
                        + 512,
                )
                .ok_or(LARGE)?;
            let sub = format!("h{}", h.level);
            let children = self.branch(h.level, depth + 1)?;
            let mut item = if depth == 0 {
                json!({"id":id(h.node),"box":doc.book,"name":name,"nameIsHTML":true,
                  "hPath":"","type":"outline","nodeType":"NodeHeading","subType":sub,
                  "depth":depth,"count":children.len(),"folded":false,"updated":"","created":""})
            } else {
                json!({"box":doc.book,"path":self.path,"hPath":"","id":id(h.node),
                    "rootID":id(&doc.root),"parentID":"","name":"","alias":"","memo":"","tag":"",
                    "content":name,"fcontent":"","markdown":"","folded":false,"type":"NodeHeading",
                    "subType":sub,"refText":"","refs":null,"defID":"","defPath":"","ial":null,
                    "children":null,"depth":depth,"count":children.len(),"refCount":0,"sort":0,
                    "created":"","updated":"","riffCardID":"","riffCard":null})
            };
            if let Some(label) = h.number {
                item["number"] = Value::String(label);
            }
            if !children.is_empty() {
                item[if depth == 0 { "blocks" } else { "children" }] = Value::Array(children);
            }
            result.push(item);
        }
        Ok(result)
    }
}

pub(super) fn query(db: &Connection, path: &str, body: &Value) -> Result<Value> {
    let outline = path == OUTLINE;
    let key = match &body["id"] {
        Value::String(id) => id,
        Value::Null => return Ok(Value::Null),
        v if outline => return Err(bad_type("id", v, "string")),
        _ => return Ok(Value::Null),
    };
    let preview = outline
        && match &body["preview"] {
            Value::Null => false,
            Value::Bool(value) => *value,
            v => return Err(bad_type("preview", v, "bool")),
        };
    if !valid(key) {
        return Err(INVALID_ID);
    }
    let doc = load(db, key)?.ok_or_else(|| Error::Api {
        code: 1,
        msg: "tree not found".into(),
        data: Value::Null,
    })?;
    if !outline {
        return heading_numbers(&doc.root);
    }
    let mut headings = vec![];
    collect(&doc.root, &mut headings)?;
    if numbered(&doc.root) {
        number(&mut headings);
    }
    // Export preview inserts a synthetic h1 after numbering the real tree.
    let title;
    if preview {
        title = json!({"Type":"NodeHeading","ID":id(&doc.root),"Properties":{"style":doc.root["Properties"]["style"]},
            "Children":[{"Type":"NodeText","Data":siyuan::decode_entities(&doc.title)}]});
        headings.insert(
            0,
            Heading {
                node: &title,
                level: 1,
                number: None,
            },
        );
    }
    if headings.is_empty() {
        return Ok(Value::Null);
    }
    let mut outline = Outline {
        doc: &doc,
        path: doc.path(db, false)?,
        headings: headings.into_iter().peekable(),
        remaining: LIMIT,
    };
    Ok(Value::Array(outline.branch(0, 0)?))
}
