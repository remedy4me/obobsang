//! SiYuan Spec 7 inline title sources. The stored title string is a cache.
//! The envelope and the JSON string inside it have independent trust boundaries.
use crate::{Error, Result, siyuan::decode_entities};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{self, IgnoredAny, MapAccess, Visitor},
};
use serde_json::{Value, value::RawValue};
use std::{collections::BTreeMap, fmt};

const MAX_BYTES: usize = 1 << 20;
const MAX_NODES: usize = 8192;

#[derive(Debug, Serialize, PartialEq)]
pub struct RichTitle {
    pub text: String,
    pub nodes: Vec<Value>,
}

fn invalid() -> Error {
    Error::Invalid("思源富标题源、版本或节点结构无效")
}

// Walk only node headers and Children. In particular, a custom property
// called DocumentTitle or a string containing that word is not an envelope.
struct Source<'a> {
    title: Option<&'a RawValue>,
    children_array: bool,
}

impl<'de> Deserialize<'de> for Source<'de> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Header;
        impl<'de> Visitor<'de> for Header {
            type Value = Source<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a document node")
            }
            fn visit_map<M: MapAccess<'de>>(
                self,
                mut map: M,
            ) -> std::result::Result<Self::Value, M::Error> {
                let mut title = None;
                let mut spec = None;
                let mut kind = None;
                let mut children_array = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "DocumentTitle" if title.is_none() => {
                            title = Some(map.next_value::<&RawValue>()?)
                        }
                        "Spec" if spec.is_none() => spec = Some(map.next_value::<String>()?),
                        "Type" if kind.is_none() => kind = Some(map.next_value::<String>()?),
                        "Children" if children_array.is_none() => {
                            // Legacy body leaves may store a nil slice. Track
                            // presence separately so null cannot hide a duplicate.
                            let nodes = map.next_value::<Option<Vec<Source>>>()?;
                            children_array = Some(nodes.is_some());
                            if nodes.is_some_and(|nodes| nodes.iter().any(|n| n.title.is_some())) {
                                return Err(de::Error::custom("nested title"));
                            }
                        }
                        k if reserved(k) => return Err(de::Error::custom("ambiguous node fields")),
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                if title.is_some()
                    && (spec.as_deref() != Some("7") || kind.as_deref() != Some("NodeDocument"))
                {
                    return Err(de::Error::custom("invalid title owner"));
                }
                Ok(Source {
                    title,
                    children_array: children_array.unwrap_or(false),
                })
            }
        }
        d.deserialize_map(Header)
    }
}

fn reserved(key: &str) -> bool {
    ["Spec", "Type", "Children", "DocumentTitle"]
        .iter()
        .any(|field| field.eq_ignore_ascii_case(key))
}

/// Validate raw input before conversion to Value can hide duplicate keys.
pub fn parse_source(raw: &str) -> Result<Option<RichTitle>> {
    let source: Source =
        serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| invalid())?;
    if !source.children_array {
        return Err(invalid());
    }
    source.title.map(|s| parse_envelope(s.get())).transpose()
}

/// For trees that have already passed the duplicate-key checks at import.
pub fn read(root: &Value) -> Result<Option<RichTitle>> {
    fn check(node: &Value, depth: usize) -> Result<()> {
        let Some(fields) = node.as_object() else {
            return Err(invalid());
        };
        if depth > 64
            || fields.keys().any(|k| {
                reserved(k) && !matches!(k.as_str(), "Spec" | "Type" | "Children" | "DocumentTitle")
            })
            || (depth > 0 && fields.contains_key("DocumentTitle"))
        {
            return Err(invalid());
        }
        if let Some(children) = fields.get("Children") {
            if depth > 0 && children.is_null() {
                return Ok(());
            }
            for child in children.as_array().ok_or_else(invalid)? {
                check(child, depth + 1)?;
            }
        }
        Ok(())
    }
    if !root["Children"].is_array() {
        return Err(invalid());
    }
    check(root, 0)?;
    let Some(source) = root.get("DocumentTitle") else {
        return Ok(None);
    };
    if root["Spec"] != "7" || root["Type"] != "NodeDocument" {
        return Err(invalid());
    }
    // Avoid reserializing a possibly large content string during each read.
    if source.as_object().is_none_or(|obj| obj.len() != 3)
        || source["spec"] != 1
        || source["format"] != "inline-ast"
    {
        return Err(invalid());
    }
    project(source["content"].as_str().ok_or_else(invalid)?).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    spec: u8,
    format: String,
    content: String,
}

fn parse_envelope(raw: &str) -> Result<RichTitle> {
    if raw.len() > 6 * MAX_BYTES || !raw.trim_start().starts_with('{') {
        return Err(invalid());
    }
    let envelope: Envelope = serde_json::from_str(raw).map_err(|_| invalid())?;
    if envelope.spec != 1 || envelope.format != "inline-ast" {
        return Err(invalid());
    }
    project(&envelope.content)
}

fn project(content: &str) -> Result<RichTitle> {
    if content.len() > MAX_BYTES {
        return Err(invalid());
    }
    let mut budget = MAX_NODES;
    let nodes = parse_nodes(content, "NodeParagraph", &mut budget)?;
    let mut text = String::new();
    for node in &nodes {
        summarize(node, &mut text)
    }
    text.retain(|c| c != '\u{200b}');
    Ok(RichTitle {
        text: text.replace(['\r', '\n'], " "),
        nodes,
    })
}

// Preserve every allowed source attribute exactly, including custom IAL.
// Unlike Value's ordinary object decoder, disallow repeated (even escaped)
// keys. Children are decoded only after checking their allowed parent type,
// so valid types bound recursion to four levels, well below Lute's limit 64.
struct Fields<'a>(BTreeMap<String, &'a RawValue>);
impl<'de> Deserialize<'de> for Fields<'de> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Unique;
        impl<'de> Visitor<'de> for Unique {
            type Value = Fields<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("unique fields")
            }
            fn visit_map<M: MapAccess<'de>>(
                self,
                mut map: M,
            ) -> std::result::Result<Self::Value, M::Error> {
                let mut fields = BTreeMap::new();
                while let Some((key, raw)) = map.next_entry::<String, &RawValue>()? {
                    if key.contains('\0') || fields.insert(key, raw).is_some() {
                        return Err(de::Error::custom("invalid key"));
                    }
                }
                Ok(Fields(fields))
            }
        }
        d.deserialize_map(Unique)
    }
}

fn string(raw: &RawValue) -> Result<String> {
    let s: String = serde_json::from_str(raw.get()).map_err(|_| invalid())?;
    if s.contains('\0') {
        return Err(invalid());
    }
    Ok(s)
}

fn parse_nodes(raw: &str, parent: &str, budget: &mut usize) -> Result<Vec<Value>> {
    let list: Vec<&RawValue> = serde_json::from_str(raw).map_err(|_| invalid())?;
    *budget = budget.checked_sub(list.len()).ok_or_else(invalid)?;
    let mut nodes = Vec::with_capacity(list.len());
    for raw in list {
        let Fields(fields) = serde_json::from_str(raw.get()).map_err(|_| invalid())?;
        let kind = string(fields.get("Type").ok_or_else(invalid)?)?;
        if !allowed(parent, &kind) {
            return Err(invalid());
        }
        let mut object = serde_json::Map::new();
        for (key, value) in fields {
            let v = match key.as_str() {
                "Children" => Value::Array(parse_nodes(value.get(), &kind, budget)?),
                "Properties" => {
                    let Fields(props) = serde_json::from_str(value.get()).map_err(|_| invalid())?;
                    let mut attrs = serde_json::Map::new();
                    for (name, data) in props {
                        if name == "id" {
                            return Err(invalid());
                        }
                        attrs.insert(name, Value::String(string(data)?));
                    }
                    Value::Object(attrs)
                }
                "LinkType" | "CodeMarkerLen" => {
                    Value::from(serde_json::from_str::<i64>(value.get()).map_err(|_| invalid())?)
                }
                "HtmlEntityTokens" | "LinkRefLabel" => {
                    // Go encodes []byte as base64, and accepts a byte array too.
                    if value.get().starts_with('[') {
                        Value::from(
                            serde_json::from_str::<Vec<u8>>(value.get()).map_err(|_| invalid())?,
                        )
                    } else {
                        let s = string(value)?;
                        STANDARD
                            .decode(s.replace(['\r', '\n'], ""))
                            .map_err(|_| invalid())?;
                        Value::String(s)
                    }
                }
                "Type"
                | "Data"
                | "TextMarkType"
                | "TextMarkAHref"
                | "TextMarkATitle"
                | "TextMarkInlineMathContent"
                | "TextMarkInlineMemoContent"
                | "TextMarkBlockRefID"
                | "TextMarkBlockRefSubtype"
                | "TextMarkFileAnnotationRefID"
                | "TextMarkFlashcardOcclusionID"
                | "TextMarkTextContent" => Value::String(string(value)?),
                _ => return Err(invalid()),
            };
            object.insert(key, v);
        }
        let node = Value::Object(object);
        let children = node["Children"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        match kind.as_str() {
            "NodeTextMark" => validate_marks(&node)?,
            "NodeImage" if !valid_image(children) => return Err(invalid()),
            "NodeBackslash" if children.len() != 1 => return Err(invalid()),
            _ => {}
        }
        nodes.push(node);
    }
    Ok(nodes)
}

fn allowed(parent: &str, kind: &str) -> bool {
    match parent {
        "NodeParagraph" => matches!(
            kind,
            "NodeText"
                | "NodeTextMark"
                | "NodeImage"
                | "NodeKramdownSpanIAL"
                | "NodeSoftBreak"
                | "NodeHardBreak"
                | "NodeBr"
                | "NodeBackslash"
                | "NodeHTMLEntity"
                | "NodeEmoji"
        ),
        "NodeImage" => matches!(
            kind,
            "NodeBang"
                | "NodeOpenBracket"
                | "NodeCloseBracket"
                | "NodeOpenParen"
                | "NodeCloseParen"
                | "NodeLinkText"
                | "NodeLinkDest"
                | "NodeLinkSpace"
                | "NodeLinkTitle"
        ),
        "NodeBackslash" => matches!(kind, "NodeBackslashContent" | "NodeText"),
        "NodeEmoji" => matches!(kind, "NodeEmojiUnicode" | "NodeEmojiImg"),
        "NodeEmojiUnicode" | "NodeEmojiImg" => kind == "NodeEmojiAlias",
        _ => false,
    }
}

fn valid_image(children: &[Value]) -> bool {
    let mut types = children.iter().map(|n| attr(n, "Type")).peekable();
    for expected in [
        "NodeBang",
        "NodeOpenBracket",
        "NodeLinkText",
        "NodeCloseBracket",
        "NodeOpenParen",
        "NodeLinkDest",
    ] {
        if expected == "NodeLinkText" && types.peek() == Some(&"NodeCloseBracket") {
            continue;
        }
        if types.next() != Some(expected) {
            return false;
        }
    }
    if types.next_if_eq(&"NodeLinkSpace").is_some() {
        types.next_if_eq(&"NodeLinkTitle");
    }
    types.next() == Some("NodeCloseParen") && types.next().is_none()
}

fn attr<'a>(node: &'a Value, key: &str) -> &'a str {
    node[key].as_str().unwrap_or_default()
}

fn validate_marks(node: &Value) -> Result<()> {
    for mark in attr(node, "TextMarkType").split_whitespace() {
        match mark {
            "text"
            | "strong"
            | "em"
            | "u"
            | "s"
            | "mark"
            | "sup"
            | "sub"
            | "kbd"
            | "code"
            | "tag"
            | "a"
            | "inline-math"
            | "inline-memo"
            | "file-annotation-ref" => {}
            "block-ref" => {
                let id = attr(node, "TextMarkBlockRefID").as_bytes();
                if id.len() != 22
                    || id[14] != b'-'
                    || !id[..14].iter().all(u8::is_ascii_digit)
                    || !id[15..]
                        .iter()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                    || !matches!(attr(node, "TextMarkBlockRefSubtype"), "s" | "d")
                {
                    return Err(invalid());
                }
            }
            _ => return Err(invalid()),
        }
    }
    Ok(())
}

pub(crate) fn summarize(node: &Value, text: &mut String) {
    match attr(node, "Type") {
        "NodeText"
        | "NodeLinkText"
        | "NodeBackslashContent"
        | "NodeEmojiUnicode"
        | "NodeEmojiAlias" => {
            text.push_str(attr(node, "Data"));
            return;
        }
        "NodeHTMLEntity" => text.push_str(&decode_entities(attr(node, "Data"))),
        "NodeTextMark" => {
            let field = if attr(node, "TextMarkType")
                .split(' ')
                .any(|m| m == "inline-math")
            {
                "TextMarkInlineMathContent"
            } else {
                "TextMarkTextContent"
            };
            text.push_str(&decode_entities(attr(node, field)));
        }
        "NodeSoftBreak" | "NodeHardBreak" | "NodeBr" => text.push(' '),
        _ => {}
    }
    if let Some(children) = node["Children"].as_array() {
        for child in children {
            summarize(child, text);
        }
    }
}
