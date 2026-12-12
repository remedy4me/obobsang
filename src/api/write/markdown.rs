//! Strict subset for API edits. Native #tags# and ((refs)) are recognized
//! only in plain text, never in code, URLs, formula payloads or HTML.
use super::{BAD, native};
use crate::{Error, Result, md_import, siyuan};
use pulldown_cmark::{Event, Parser, Tag};
use rusqlite::Connection;
use serde_json::{Value, json};

const UNSUPPORTED: Error =
    Error::Invalid("此 Markdown 包含暂不支持的语法，请改用受支持的 BlockDOM");
fn reference(inner: &str) -> Result<Value> {
    let (target, label, subtype) = if let Some((key, arg)) = inner.split_once(' ') {
        let quote = arg
            .chars()
            .next()
            .filter(|c| matches!(c, '\'' | '"'))
            .ok_or(UNSUPPORTED)?;
        let text = arg
            .strip_prefix(quote)
            .and_then(|s| s.strip_suffix(quote))
            .filter(|s| !s.contains([quote, '\n', '\\']))
            .ok_or(UNSUPPORTED)?;
        (key, text, if quote == '"' { "s" } else { "d" })
    } else {
        (inner, inner, "d")
    };
    Ok(json!({"Type":"NodeTextMark","TextMarkType":"block-ref",
        "TextMarkBlockRefID":native(target)?,"TextMarkBlockRefSubtype":subtype,
        "TextMarkTextContent":siyuan::encode_mark(label)}))
}

fn plain(mut text: &str, out: &mut Vec<Value>) -> Result<()> {
    if ["{{", "{:", "[[", "==", "<br"]
        .iter()
        .any(|k| text.contains(k))
    {
        return Err(UNSUPPORTED);
    }
    while !text.is_empty() {
        let at = text
            .char_indices()
            .find(|(i, c)| *c == '#' || (*c == '(' && text[*i..].starts_with("((")))
            .map_or(text.len(), |(i, _)| i);
        let rest = &text[at..];
        let mut consumed = at;
        let mark = if let Some(after) = rest.strip_prefix("((") {
            let (inner, tail) = after.split_once("))").ok_or(UNSUPPORTED)?;
            consumed = text.len() - tail.len();
            Some(reference(inner)?)
        } else if let Some(after) = rest.strip_prefix('#')
            && let Some((label, tail)) = after.split_once('#')
        {
            if label.is_empty() || label.trim() != label || label.contains(['\n', '\t']) {
                return Err(UNSUPPORTED);
            }
            consumed = text.len() - tail.len();
            Some(
                json!({"Type":"NodeTextMark","TextMarkType":"tag","TextMarkTextContent":siyuan::encode_mark(label)}),
            )
        } else {
            None
        };
        let length = if mark.is_none() && at < text.len() {
            consumed += 1;
            consumed
        } else {
            at
        };
        if length > 0 {
            out.push(json!({"Type":"NodeText","Data":&text[..length]}))
        }
        if let Some(mark) = mark {
            out.push(mark)
        }
        text = &text[consumed..]
    }
    Ok(())
}

fn marks(node: &mut Value) -> Result<()> {
    match node["Type"].as_str() {
        Some("NodeParagraph" | "NodeHeading") => {
            let Some(nodes) = node.get_mut("Children").and_then(Value::as_array_mut) else {
                return Ok(());
            };
            let mut out = vec![];
            for mut n in std::mem::take(nodes) {
                if n["Type"] == "NodeText" {
                    plain(n["Data"].as_str().ok_or(BAD)?, &mut out)?;
                    continue;
                }
                if n["Type"] == "NodeTextMark" {
                    // The file importer promotes siyuan://blocks/... links to
                    // references. Lute preserves the explicit Markdown link.
                    if let Some(id) = n["TextMarkBlockRefID"].as_str() {
                        let href = format!("siyuan://blocks/{id}");
                        let types = n["TextMarkType"]
                            .as_str()
                            .ok_or(BAD)?
                            .replace("block-ref", "a");
                        n["TextMarkType"] = json!(types);
                        n["TextMarkAHref"] = json!(href);
                        let obj = n.as_object_mut().ok_or(BAD)?;
                        obj.remove("TextMarkBlockRefID");
                        obj.remove("TextMarkBlockRefSubtype");
                    }
                    for k in ["TextMarkAHref", "TextMarkATitle"] {
                        if let Some(t) = n[k].as_str() {
                            n[k] = json!(siyuan::encode_mark(t))
                        }
                    }
                }
                out.push(n)
            }
            *nodes = out;
        }
        Some("NodeList" | "NodeListItem" | "NodeBlockquote") => {
            for child in node["Children"].as_array_mut().ok_or(BAD)? {
                marks(child)?
            }
        }
        _ => (),
    }
    Ok(())
}

pub(super) fn parse(db: &Connection, root_id: &str, now: &str, data: &str) -> Result<Vec<Value>> {
    // A generic Markdown importer may preserve HTML as text or omit link
    // definitions. Neither fallback is appropriate for a destructive update.
    let normalized = data.replace("\r\n", "\n").replace('\r', "\n");
    if normalized.contains("\\#")
        || normalized.contains("\\(")
        || Parser::new(&normalized)
            .reference_definitions()
            .iter()
            .next()
            .is_some()
    {
        return Err(UNSUPPORTED);
    }
    let mut starts = 0;
    for event in md_import::Markdown::new(&normalized).events() {
        if matches!(event, Event::Start(_)) {
            starts += 1;
            if starts > 4096 {
                return Err(UNSUPPORTED);
            }
        }
        if matches!(
            event,
            Event::Html(_)
                | Event::InlineHtml(_)
                | Event::Start(Tag::Image { .. } | Tag::Table(_) | Tag::HtmlBlock)
        ) {
            return Err(UNSUPPORTED);
        }
    }
    let mut draft = json!({"ID":root_id});
    md_import::set_markdown(db, &mut draft, now, &normalized)?;
    let nodes = draft["Children"].as_array_mut().ok_or(BAD)?;
    for node in nodes.iter_mut() {
        marks(node)?
    }
    Ok(std::mem::take(nodes))
}
