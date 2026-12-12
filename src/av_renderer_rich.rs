use super::*;
// Protyle serializes even a plain AV text cell as Kramdown followed by
// paragraph and document IALs. Preserve that source byte for byte. Only
// accept a single literal paragraph that agrees with the text projection.
// Never flatten an existing rich cell whose structure we cannot verify.
pub(super) fn literal_rich(value: &Value) -> Result<()> {
    let rich = &value["rich"];
    if rich.is_null() {
        return Ok(());
    }
    if rich["format"] != "kramdown"
        || rich["spec"] != 1
        || rich.as_object().is_none_or(|m| m.len() != 3)
    {
        return Err(BAD);
    }
    let content = value["content"].as_str().ok_or(BAD)?;
    let source = rich["content"].as_str().ok_or(BAD)?;
    if source.len() > 1 << 20
        || content.is_empty()
        || content.contains(['\n', '\r', '\0'])
        || content.contains("{:")
        || content.contains("((")
        || content.contains("{{")
        || content.contains("$$")
        || content.contains("<<")
    {
        return Err(BAD);
    }
    let tail = source
        .strip_prefix(content)
        .and_then(|v| v.strip_prefix('\n'))
        .ok_or(BAD)?;
    let (p, d) = tail.split_once("\n\n").ok_or(BAD)?;
    fn ial(s: &str) -> Result<&str> {
        s.strip_prefix("{: id=\"")
            .and_then(|s| s.strip_suffix("\"}"))
            .filter(|v| valid(v))
            .ok_or(BAD)
    }
    if ial(p)? == ial(d)? {
        return Err(BAD);
    }
    use pulldown_cmark::{Event, Parser, Tag, TagEnd};
    let mut plain = String::new();
    for event in Parser::new(content) {
        match event {
            Event::Start(Tag::Paragraph) | Event::End(TagEnd::Paragraph) => {}
            Event::Text(t) => plain.push_str(&t),
            _ => return Err(BAD),
        }
    }
    if plain != content {
        return Err(BAD);
    }
    Ok(())
}

// The original primary editor sends a paragraph followed by a transient
// empty IAL carrier. Persist only verified Kramdown, never webview HTML.
fn paragraph(node: &crate::block_dom::read::Element) -> Result<(&str, &str)> {
    let id = node
        .attrs
        .get("data-node-id")
        .filter(|id| valid(id))
        .ok_or(BAD)?;
    if node.tag != "div"
        || node.attrs.get("data-type").map(String::as_str) != Some("NodeParagraph")
        || node.attrs.iter().any(|(key, v)| match key.as_str() {
            "data-type" | "data-node-id" => false,
            "class" => v != "p",
            "updated" => v.len() != 14 || !v.bytes().all(|b| b.is_ascii_digit()),
            _ => true,
        })
    {
        return Err(BAD);
    }
    let input = match node.children.as_slice() {
        [input] => input,
        [input, chrome]
            if chrome.tag == "div"
                && chrome
                    .attrs
                    .get("class")
                    .is_some_and(|c| c == "protyle-attr")
                && chrome
                    .attrs
                    .iter()
                    .all(|(k, v)| k == "class" || k == "contenteditable" && v == "false")
                && chrome
                    .children
                    .iter()
                    .all(|child| child.tag.is_empty() && child.text == "\u{200b}") =>
        {
            input
        }
        _ => return Err(BAD),
    };
    if input.tag != "div"
        || input.attrs.iter().any(|(k, v)| {
            !matches!(k.as_str(), "contenteditable" | "spellcheck")
                || !matches!(v.as_str(), "true" | "false")
        })
    {
        return Err(BAD);
    }
    let plain = match input.children.as_slice() {
        [] => "",
        [child] if child.tag.is_empty() => child.text.as_str(),
        _ => return Err(BAD),
    };
    Ok((id, plain))
}
pub(super) fn primary_source(value: &Value) -> Result<Value> {
    if value["richBlockDOM"].is_null() || value["richBlockDOM"] == "" {
        literal_rich(value)?;
        return Ok(value["rich"].clone());
    }
    let dom = value["richBlockDOM"]
        .as_str()
        .filter(|s| s.len() <= 1 << 20)
        .ok_or(BAD)?;
    let roots = crate::block_dom::read::tree(dom, false)?;
    let (first, second) = match roots.as_slice() {
        [first] => (first, None),
        [first, last] => (first, Some(last)),
        _ => return Err(BAD),
    };
    let (p, plain) = paragraph(first)?;
    let content = plain.replace('\u{200b}', "");
    if value["content"] != content {
        return Err(BAD);
    }
    let Some(last) = second else {
        if !value["rich"].is_null() {
            return Err(BAD);
        }
        return Ok(Value::Null);
    };
    let (d, empty) = paragraph(last)?;
    if !empty.trim_matches('\u{200b}').is_empty() {
        return Err(BAD);
    }
    let source = format!("{content}\n{{: id=\"{p}\"}}\n\n{{: id=\"{d}\"}}");
    let rich = json!({"format":"kramdown","spec":1,"content":source});
    if !value["rich"].is_null() && value["rich"] != rich {
        return Err(BAD);
    }
    literal_rich(&json!({"content":content,"rich":rich}))?;
    Ok(rich)
}

pub(crate) fn primary_dom(value: &Value) -> Option<String> {
    let rich = &value["rich"];
    if rich.is_null() || literal_rich(value).is_err() {
        return None;
    }
    let tail = rich["content"]
        .as_str()?
        .strip_prefix(value["content"].as_str()?)?
        .strip_prefix('\n')?;
    let mut result = String::new();
    for (idx, line) in tail.split("\n\n").enumerate() {
        let id = line.strip_prefix("{: id=\"")?.strip_suffix("\"}")?;
        let stamp = id.get(..14)?;
        let content = if idx == 0 {
            crate::siyuan::encode_mark(value["content"].as_str()?)
        } else {
            String::new()
        };
        result.push_str(&format!("<div data-node-id=\"{id}\" data-node-index=\"{}\" data-type=\"NodeParagraph\" class=\"p\" updated=\"{stamp}\"><div contenteditable=\"true\" spellcheck=\"false\">{content}</div><div class=\"protyle-attr\" contenteditable=\"false\">\u{200b}</div></div>",idx+1))
    }
    Some(result)
}
