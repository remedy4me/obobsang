//! Protyle emits two variants: a new genAssetHTML() image lacks some
//! renderer chrome, and a loaded image carries lazy loading and caption.
//! Canonicalize only the fixed differences. The entire subtree, including
//! every attribute and SVG use, must then equal our own rendering.
use super::{Element, INVALID, Result, Value, ZW, json};
use crate::{block_dom, siyuan};

fn is_image(e: &Element) -> bool {
    e.tag == "span" && e.get("data-type").ok() == Some("img")
}

fn normalize_image(span: &mut Element) -> Result<()> {
    let outer = span.children.get_mut(1).ok_or(INVALID)?;
    let [action, image, _, caption] = outer.children.as_mut_slice() else {
        return Err(INVALID);
    };
    let icon = action
        .children
        .first_mut()
        .and_then(|e| e.children.first_mut())
        .ok_or(INVALID)?;
    icon.attrs
        .entry("class".into())
        .or_insert_with(|| "svg".into());
    image
        .attrs
        .entry("loading".into())
        .or_insert_with(|| "lazy".into());
    if image.attrs.get("alt").is_some_and(String::is_empty) {
        image.attrs.remove("alt");
    }
    if caption.children.is_empty() {
        caption.children.push(Element {
            tag: "span".into(),
            ..Default::default()
        });
    }
    Ok(())
}

pub(super) fn normalize(editable: &mut Element) -> Result<()> {
    if !editable.children.iter().any(is_image) {
        return Ok(());
    }
    let mut prev = false;
    let mut normalized: Vec<Element> = vec![];
    let spacer = || Element {
        text: ZW.to_string(),
        ..Default::default()
    };
    for mut child in std::mem::take(&mut editable.children) {
        let img = is_image(&child);
        if img {
            normalize_image(&mut child)?;
            if normalized.is_empty() || prev {
                normalized.push(spacer())
            } else if let Some(last) = normalized.last_mut()
                && last.tag.is_empty()
                && last.text.ends_with('\n')
            {
                // Native multi-file insertion separates adjacent images by a line break.
                last.text.push(ZW);
            }
        }
        normalized.push(child);
        prev = img;
    }
    if prev {
        normalized.push(spacer())
    }
    editable.children = normalized;
    Ok(())
}

pub(super) fn parse(span: &Element, out: &mut Vec<Value>) -> Result<()> {
    let frame = span.child(1)?;
    let img = frame.child(1)?;
    if img.tag != "img" {
        return Err(INVALID);
    }
    let path = img.get("data-src")?;
    if !block_dom::local_image(path) || img.get("src")? != path {
        return Err(INVALID);
    }
    let alt = img.attrs.get("alt").map(String::as_str).unwrap_or("");
    let mut children = vec![
        json!({"Type":"NodeBang"}),
        json!({"Type":"NodeOpenBracket"}),
        json!({"Type":"NodeLinkText","Data":siyuan::encode_mark(alt)}),
        json!({"Type":"NodeCloseBracket"}),
        json!({"Type":"NodeOpenParen"}),
        json!({"Type":"NodeLinkDest","Data":path}),
    ];
    if let Some(title) = img.attrs.get("title") {
        children.push(json!({"Type":"NodeLinkSpace"}));
        children.push(json!({"Type":"NodeLinkTitle","Data":title}));
    }
    children.push(json!({"Type":"NodeCloseParen"}));
    let mut node = json!({"Type":"NodeImage","Data":"span","Children":children});
    let mut ial = String::from("{:");
    for (key, part) in [("style", frame), ("parent-style", span)] {
        if let Some(style) = part.attrs.get("style") {
            // Rendering checks the dimensions and exact supported properties.
            block_dom::attr(&mut ial, key, style)?;
            node["Properties"][key] = json!(style);
        }
    }
    out.push(node);
    if ial != "{:" {
        ial.push('}');
        out.push(json!({"Type":"NodeKramdownSpanIAL","Data":ial}));
    }
    Ok(())
}

// The relaxed image syntax is restricted to the native desktop endpoint.
// Never permit a changed projection to discard an extension on an old image.
pub(crate) fn render(node: &Value) -> Result<String> {
    fn images(node: &Value) -> Vec<&Value> {
        let mut stack = vec![node];
        let mut imgs = vec![];
        while let Some(n) = stack.pop() {
            if n["Type"] == "NodeImage" {
                imgs.push(n)
            } else if let Some(children) = n["Children"].as_array() {
                stack.extend(children)
            }
        }
        imgs
    }
    let originals = images(node);
    if originals.is_empty() && node["Type"] != "NodeTable" {
        return block_dom::render(node);
    }
    let mut renderer = block_dom::Renderer {
        view: true,
        ..Default::default()
    };
    renderer.block(node, Some(1), 0, None)?;
    let projected = super::renderer_block(&renderer.html)?;
    if originals != images(&projected) {
        return Err(INVALID);
    }
    Ok(renderer.html)
}
