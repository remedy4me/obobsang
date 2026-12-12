//! Clipboard interchange. The WebView gets text runs, never HTML nodes.
//! Both import and commit validate the same small, identity-free schema.
mod html;

use crate::{Error, Result, Store, api, block_dom, blocks, format, paragraph, siyuan};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;

const INVALID: Error = Error::Invalid("剪贴板格式或选区不受支持");
const LARGE: Error = Error::Invalid("富文本粘贴最多 256 段、4096 个片段和 512 KiB");
const MAX: usize = 512 * 1024;
const DUMMY: &str = "20000101000000-clip000";

#[derive(Serialize, Deserialize, Default, Debug)]
#[serde(deny_unknown_fields)]
pub struct Part {
    text: String,
    #[serde(default)]
    style: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    target: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    subtype: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    href: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    title: String,
}
#[derive(Serialize, Deserialize, Default, Debug)]
#[serde(deny_unknown_fields)]
pub struct Block {
    level: u8,
    parts: Vec<Part>,
}
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Insertion {
    pub(crate) path: Vec<usize>,
    index: usize,
    offset: Option<usize>,
    blocks: Vec<Block>,
}

impl Part {
    fn read(node: &Value) -> Result<Self> {
        let field = |k: &str| node[k].as_str().unwrap_or_default().to_string();
        let part = match node["Type"].as_str() {
            Some("NodeText") => Self {
                text: field("Data"),
                ..Self::default()
            },
            Some("NodeBr" | "NodeHardBreak" | "NodeSoftBreak") => Self {
                text: "\n".to_string(),
                ..Self::default()
            },
            Some("NodeTextMark") if node.get("Properties").is_none() => {
                let style = field("TextMarkType");
                let key = if style == "inline-math" {
                    "TextMarkInlineMathContent"
                } else {
                    "TextMarkTextContent"
                };
                Self {
                    text: siyuan::decode_entities(&field(key)),
                    style,
                    target: field("TextMarkBlockRefID"),
                    subtype: field("TextMarkBlockRefSubtype"),
                    href: siyuan::decode_entities(&field("TextMarkAHref")),
                    title: siyuan::decode_entities(&field("TextMarkATitle")),
                }
            }
            _ => return Err(INVALID),
        };
        Ok(part)
    }
    fn node(&self) -> Result<Value> {
        if self.text.contains(['\0', '\r'])
            || self.style.len() > 64
            || (self.style != "block-ref" && (!self.target.is_empty() || !self.subtype.is_empty()))
            || (self.style != "a" && (!self.href.is_empty() || !self.title.is_empty()))
        {
            return Err(INVALID);
        }
        if self.style.is_empty() {
            return Ok(json!({"Type":"NodeText","Data":self.text}));
        }
        if self.text.is_empty() {
            return Err(INVALID);
        }
        let mut node = json!({"Type":"NodeTextMark","TextMarkType":self.style});
        let encoded = siyuan::encode_mark(&self.text);
        if self.style == "inline-math" {
            node["TextMarkInlineMathContent"] = json!(encoded);
        } else {
            node["TextMarkTextContent"] = json!(encoded);
            match self.style.as_str() {
                "block-ref" => {
                    node["TextMarkBlockRefID"] = json!(self.target);
                    node["TextMarkBlockRefSubtype"] = json!(self.subtype);
                }
                "a" => {
                    if self.href.chars().any(char::is_whitespace)
                        || self.href.contains(['<', '>', '"'])
                    {
                        return Err(INVALID);
                    }
                    if !self.href.starts_with("https://")
                        && !self.href.starts_with("http://")
                        && !self.href.starts_with("mailto:")
                        && !self
                            .href
                            .strip_prefix("siyuan://blocks/")
                            .is_some_and(api::valid)
                    {
                        return Err(INVALID);
                    }
                    node["TextMarkAHref"] = json!(siyuan::encode_mark(&self.href));
                    if !self.title.is_empty() {
                        node["TextMarkATitle"] = json!(siyuan::encode_mark(&self.title))
                    }
                }
                _ if self
                    .style
                    .split(' ')
                    .all(|s| matches!(s, "strong" | "em" | "u" | "s" | "mark" | "code")) => {}
                _ => return Err(INVALID),
            }
        }
        Ok(node)
    }
}

fn checked(blocks: &[Block]) -> Result<Vec<Vec<Value>>> {
    if blocks.is_empty()
        || blocks.len() > 256
        || blocks.iter().map(|b| b.parts.len()).sum::<usize>() > 4096
        || serde_json::to_vec(blocks).map_err(|_| INVALID)?.len() > MAX
    {
        return Err(LARGE);
    }
    let mut out = vec![];
    for block in blocks {
        if block.level > 6 {
            return Err(INVALID);
        }
        let nodes = block
            .parts
            .iter()
            .map(Part::node)
            .collect::<Result<Vec<_>>>()?;
        // Reuse BlockDOM's control character, mark combination, reference,
        // and link policy without ever accepting a caller's node metadata.
        block_dom::render(&json!({"Type":"NodeParagraph","ID":DUMMY,"Children":nodes}))?;
        out.push(nodes)
    }
    Ok(out)
}
fn native(nodes: &[Value]) -> Result<Vec<Block>> {
    nodes
        .iter()
        .map(|n| {
            let level = match n["Type"].as_str() {
                Some("NodeParagraph") => 0,
                Some("NodeHeading") => {
                    u8::try_from(n["HeadingLevel"].as_u64().ok_or(INVALID)?).map_err(|_| INVALID)?
                }
                _ => return Err(INVALID),
            };
            let parts = n["Children"]
                .as_array()
                .into_iter()
                .flatten()
                .map(Part::read)
                .collect::<Result<Vec<_>>>()?;
            Ok(Block { level, parts })
        })
        .collect()
}
// Some text selections in SiYuan contain just the inline span(s).
// The same canonical BlockDOM comparison must pass on the wrapped fragment.
// A fragment cannot escape its wrapper or create other blocks.
fn from_siyuan(data: &str) -> Result<Vec<Block>> {
    let nodes = if data.to_ascii_lowercase().contains("<div") {
        block_dom::parse(data)?
    } else {
        block_dom::parse(&format!(
            r#"<div data-node-id="{DUMMY}" data-type="NodeParagraph" class="p"><div contenteditable="true" spellcheck="false">{data}</div><div class="protyle-attr" contenteditable="false"></div></div>"#
        ))?
    };
    let mut blocks = native(&nodes)?;
    // Lute adds one zero-width boundary on either side of inline code.
    for block in &mut blocks {
        for i in 0..block.parts.len() {
            if !block.parts[i].style.split(' ').any(|s| s == "code") {
                continue;
            }
            if i > 0
                && block.parts[i - 1].style.is_empty()
                && block.parts[i - 1].text.ends_with('\u{200b}')
            {
                block.parts[i - 1].text.pop();
            }
            if let Some(right) = block.parts.get_mut(i + 1)
                && right.style.is_empty()
                && right.text.starts_with('\u{200b}')
            {
                right.text.remove(0);
            }
        }
        block
            .parts
            .retain(|p| !p.style.is_empty() || !p.text.is_empty());
    }
    Ok(blocks)
}

impl Store {
    /// Parse without saving, materializing IDs in the active note, resolving
    /// external URLs or opening referenced documents.
    pub fn parse_clipboard(&self, format: &str, data: &str) -> Result<Vec<Block>> {
        if data.len() > MAX {
            return Err(LARGE);
        }
        if data.is_empty() || data.contains('\0') {
            return Err(INVALID);
        }
        let result = match format {
            "siyuan" => from_siyuan(data)?,
            "html" => html::parse(data)?,
            "markdown" => {
                let parts = api::write::markdown::parse(&self.0, DUMMY, "20000101000000", data)?;
                native(&parts)?
            }
            _ => return Err(INVALID),
        };
        checked(&result)?;
        if result
            .iter()
            .all(|b| b.parts.iter().all(|part| part.text.is_empty()))
        {
            return Err(INVALID);
        }
        Ok(result)
    }
}

impl Insertion {
    pub(crate) fn apply(self, db: &Connection, root: &mut Value, now: &str) -> Result<()> {
        let (&at, parent) = self.path.split_last().ok_or(INVALID)?;
        let old = &paragraph::siblings(root, parent, at, at)?[at];
        let nodes = old["Children"].as_array().map_or(&[][..], Vec::as_slice);
        let mut inserted = checked(&self.blocks)?;
        if self
            .blocks
            .iter()
            .all(|b| b.parts.iter().all(|p| p.text.is_empty()))
        {
            return Err(INVALID);
        }
        let (mut left, right) = match self.offset {
            Some(offset) => format::split_leaf(nodes, self.index, offset)?,
            None if self.index <= nodes.len()
                && !nodes.get(self.index).is_some_and(|n| {
                    matches!(
                        n["Type"].as_str(),
                        Some("NodeKramdownSpanIAL" | "NodeHeadingC8hMarker")
                    )
                }) =>
            {
                (nodes[..self.index].to_vec(), nodes[self.index..].to_vec())
            }
            _ => return Err(INVALID),
        };
        if inserted.len() > 1
            && (!block_dom::dates::labels(old)?.is_empty()
                || old["Properties"].get(block_dom::dates::KEY).is_some())
        {
            return Err(Error::Invalid("标签所在段落暂不支持跨段粘贴"));
        }
        let level = self.blocks[0].level;
        if level != 0
            && (old["Type"] != "NodeParagraph"
                || nodes.iter().any(|n| {
                    n["Type"] != "NodeText" || n["Data"].as_str().is_some_and(|s| !s.is_empty())
                }))
        {
            return Err(INVALID);
        }
        left.append(&mut inserted[0]);
        inserted[0] = left;
        inserted.last_mut().ok_or(INVALID)?.extend(right);
        let mut extra = Vec::new();
        for (i, children) in inserted.drain(1..).enumerate() {
            let id = blocks::new_id(db, now)?;
            let mut node = json!({"Type":"NodeParagraph","ID":id,"Properties":{"id":id,"updated":now},"Children":children});
            let level = self.blocks[i + 1].level;
            if level != 0 {
                node["Type"] = json!("NodeHeading");
                node["HeadingLevel"] = json!(level)
            }
            extra.push(node);
        }
        if !extra.is_empty() {
            let ids = extra
                .iter()
                .filter_map(|n| n["ID"].as_str())
                .collect::<HashSet<_>>();
            if ids.len() != extra.len() || paragraph::occurrences(root, &ids) != 0 {
                return Err(INVALID);
            }
            block_dom::write::fresh(db, &mut extra, now)?;
        }
        let scope = paragraph::touch_path(root, parent, now)?;
        let blocks = scope["Children"].as_array_mut().ok_or(INVALID)?;
        let first = &mut blocks[at];
        if level != 0 {
            first["Type"] = json!("NodeHeading");
            first["HeadingLevel"] = json!(level)
        }
        first["Children"] = Value::Array(inserted.pop().ok_or(INVALID)?);
        blocks::touch(first, now)?;
        blocks.splice(at + 1..at + 1, extra);
        Ok(())
    }
}
