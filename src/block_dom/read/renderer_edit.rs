//! A live Protyle selection is not always canonical BlockDOM. Normalize
//! text boundaries only; the ordinary strict parser still checks attributes,
//! action icons, marker nodes and the full round trip.
use super::*;

pub(super) fn selection(editable: &mut Element) -> Result<()> {
    let mut separator = false;
    for mut part in std::mem::take(&mut editable.children) {
        if part.tag.is_empty() {
            if separator && !part.text.starts_with(ZW) {
                editable.push(&ZW.to_string());
            }
            editable.push(&part.text.replace('\u{a0}', " "));
            separator = false;
            continue;
        }
        if separator {
            editable.push(&ZW.to_string());
            separator = false;
        }
        if part.tag == "span"
            && part.attrs.get("data-title").is_some_and(String::is_empty)
            && part.get("data-type")?.split_whitespace().any(|v| v == "a")
        {
            part.attrs.remove("data-title");
        }
        if part.tag == "span"
            && let Ok(t) = part.get("data-type")
        {
            if t.split_whitespace().any(|v| v == "inline-math") {
                renderer_formats::math(&mut part, true)?;
                editable.children.push(part);
                continue;
            }
            let plain = t
                .split(' ')
                .all(|k| matches!(k, "strong" | "em" | "u" | "s" | "mark"));
            let glue = joined(t);
            if plain && part.attrs.len() == 1 {
                let content = part.content()?;
                let value = content.trim_matches(' ');
                if value.is_empty() {
                    return Err(INVALID);
                }
                let leading = content.len() - content.trim_start_matches(' ').len();
                let trailing = content.len() - content.trim_end_matches(' ').len();
                editable.push(&content[..leading]);
                let value = value.to_owned();
                if let Some(prev) = editable.children.last_mut()
                    && prev.tag == "span"
                    && prev.attrs == part.attrs
                {
                    prev.push(&value);
                } else {
                    part.children[0].text = value;
                    editable.children.push(part);
                }
                editable.push(&" ".repeat(trailing));
                continue;
            }
            if glue {
                if !editable
                    .children
                    .last()
                    .is_some_and(|c| c.text.ends_with(ZW))
                {
                    editable.push(&ZW.to_string());
                }
                if !part.content()?.starts_with(JOINER) {
                    part.children
                        .first_mut()
                        .ok_or(INVALID)?
                        .text
                        .insert(0, JOINER);
                }
                separator = true;
            }
        }
        editable.children.push(part);
    }
    if separator {
        editable.push(&ZW.to_string());
    }
    Ok(())
}

fn normalize(e: &mut Element) -> Result<()> {
    if let Some(v) = e.attrs.remove("data-node-index")
        && v.parse::<u32>().is_err()
    {
        return Err(INVALID);
    }
    if let Some(v) = e.attrs.remove("data-editing")
        && !matches!(v.as_str(), "true" | "false")
    {
        return Err(INVALID);
    }
    if let Some(class) = e.attrs.get_mut("class") {
        *class = class
            .split_ascii_whitespace()
            .filter(|v| {
                !matches!(
                    *v,
                    "protyle-wysiwyg--select" | "protyle-wysiwyg--hl" | "protyle-wysiwyg--empty"
                )
            })
            .collect::<Vec<_>>()
            .join(" ");
    }
    match e.get("data-type")? {
        "NodeCodeBlock" => renderer_formats::code(e)?,
        "NodeMathBlock" => renderer_formats::math(e, false)?,
        "NodeThematicBreak" | "NodeTable" => (),
        "NodeParagraph" | "NodeHeading" => {
            let paragraph = e.get("data-type")? == "NodeParagraph";
            let editable = e.children.first_mut().ok_or(INVALID)?;
            // onGet.ts decorates an empty document's only paragraph. The
            // undo capture can still include that decoration after typing.
            if paragraph && editable.get("class").ok() == Some("protyle-wysiwyg--empty") {
                let hint = editable.get("placeholder")?;
                if hint.len() > 2048 || hint.contains(['<', '>', '\0']) {
                    return Err(INVALID);
                }
                editable.attrs.remove("class");
                editable.attrs.remove("placeholder");
            }
            if let Some(s) = editable.attrs.get_mut("spellcheck")
                && s == "true"
            {
                *s = "false".into()
            }
            renderer_image::normalize(editable)?;
            selection(editable)?;
        }
        "NodeList" | "NodeListItem" | "NodeBlockquote" => {
            for child in &mut e.children {
                if child.attrs.contains_key("data-node-id") {
                    normalize(child)?
                }
            }
        }
        _ => return Err(INVALID),
    }
    Ok(())
}

// A focused Tab operation first inserts an empty list wrapper and then
// reparents the item. Accept that transient shape only inside a batch.
pub(crate) fn empty_list(n: &Value) -> Result<String> {
    let key = n["ID"]
        .as_str()
        .filter(|k| crate::api::valid(k))
        .ok_or(INVALID)?;
    let subtype = super::super::list_type(n)?;
    let mut s = format!(
        r#"<div data-subtype="{subtype}" data-node-id="{key}" data-node-index="1" data-type="NodeList" class="list""#
    );
    super::super::properties(n, &mut s, false)?;
    s.push('>');
    super::super::footer(n, &mut s, 0)?;
    Ok(s)
}

pub(super) fn prepare(e: &mut Element) -> Result<Option<Value>> {
    normalize(e)?;
    if e.get("data-type")? == "NodeTable" {
        return Ok(Some(renderer_table::table(e)?));
    }
    if !matches!(
        e.get("data-type")?,
        "NodeList" | "NodeListItem" | "NodeBlockquote"
    ) {
        return Ok(None);
    }
    let mut n = block(e, 0)?;
    let rendered = if n["Type"] == "NodeList" && n.get("Children").is_none() {
        n["Children"] = json!([]);
        empty_list(&n)?
    } else {
        super::super::render(&n)?
    };
    if tokens(&rendered, false, true)?.as_slice() != std::slice::from_ref(e) {
        return Err(INVALID);
    }
    Ok(Some(n))
}

/// Pasting multiple top-level blocks uses a single insert whose ID is the
/// first root. Only accept a complete, losslessly regenerable forest.
pub(crate) fn forest(dom: &str) -> Result<Vec<Value>> {
    let mut roots = tokens(dom, false, true)?;
    if !(2..=256).contains(&roots.len()) {
        return Err(INVALID);
    }
    let mut nodes = Vec::with_capacity(roots.len());
    for e in &mut roots {
        normalize(e)?;
        nodes.push(block(e, 0)?);
    }
    if tokenize(&render_many(&nodes)?)? != roots {
        return Err(INVALID);
    }
    Ok(nodes)
}
