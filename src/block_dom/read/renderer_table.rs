//! Rectangular, ordinary Protyle tables only. Parse rows/cells into an
//! editable projection and compare every element against regenerated markup.
//! Cell metadata is copied from the old tree by the transaction layer.
use super::*;

fn props(e: &Element, n: &mut Value) -> Result<()> {
    for (k, v) in &e.attrs {
        match k.as_str() {
            "style" if super::super::protyle::style(v) => (),
            "updated" if v.len() == 14 && v.bytes().all(|b| b.is_ascii_digit()) => (),
            _ => return Err(INVALID),
        }
        n["Properties"][k] = json!(v)
    }
    Ok(())
}

fn content(e: &mut Element) -> Result<Vec<Value>> {
    renderer_image::normalize(e)?;
    renderer_edit::selection(e)?;
    let mut parts = vec![];
    for node in inline(e)? {
        if node["Type"] == "NodeText"
            && let Some(text) = node["Data"].as_str()
            && text.contains('\n')
        {
            for (index, line) in text.split('\n').enumerate() {
                if index > 0 {
                    parts.push(json!({"Type":"NodeBr","Data":"br"}))
                }
                if !line.is_empty() {
                    parts.push(json!({"Type":"NodeText","Data":line}))
                }
            }
        } else {
            parts.push(node)
        }
    }
    // Lute emits a leading caret spacer for an image at either of the first
    // two cell offsets. It is not part of the label or the image itself.
    if parts.get(1).is_some_and(|n| n["Type"] == "NodeImage")
        && let Some(t) = parts[0]["Data"].as_str().and_then(|s| s.strip_suffix(ZW))
    {
        if t.is_empty() {
            parts.remove(0);
        } else {
            parts[0]["Data"] = json!(t)
        }
    }
    Ok(parts)
}

fn row(e: &mut Element, header: bool, width: usize) -> Result<Value> {
    if e.tag != "tr" || e.children.len() != width {
        return Err(INVALID);
    }
    let mut out = json!({"Type":"NodeTableRow","Data":"tr"});
    props(e, &mut out)?;
    let mut cells = Vec::with_capacity(width);
    for td in &mut e.children {
        if td.tag != if header { "th" } else { "td" } {
            return Err(INVALID);
        }
        let mut cell = json!({"Type":"NodeTableCell","Data":td.tag});
        props(td, &mut cell)?;
        let nodes = content(td)?;
        if !nodes.is_empty() {
            cell["Children"] = Value::Array(nodes)
        }
        cells.push(cell);
    }
    out["Children"] = Value::Array(cells);
    Ok(out)
}

fn selection_style(raw: &str) -> bool {
    raw.len() < 512
        && raw
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .all(|s| {
                s.split_once(':').is_some_and(|(k, v)| match k.trim() {
                    "display" => matches!(v.trim(), "none" | "block"),
                    "top" | "left" | "height" | "width" => v
                        .trim()
                        .strip_suffix("px")
                        .is_some_and(|s| s.parse::<f32>().is_ok_and(|n| n.abs() < 1e7)),
                    _ => false,
                })
            })
}

pub(super) fn table(e: &mut Element) -> Result<Value> {
    let id = e.get("data-node-id")?;
    let mut out = json!({"Type":"NodeTable","ID":id,"Properties":{"id":id}});
    for (k, v) in &e.attrs {
        if property(k) {
            out["Properties"][k] = json!(siyuan::encode_mark(v))
        }
    }
    if out["Properties"].get("custom-sy-table-rich").is_some() {
        return Err(INVALID);
    }
    let [wrapper, _] = e.children.as_mut_slice() else {
        return Err(INVALID);
    };
    let [table, tools] = wrapper.children.as_mut_slice() else {
        return Err(INVALID);
    };
    for tool in &mut tools.children {
        if let Some(raw) = tool.attrs.remove("style")
            && !selection_style(&raw)
        {
            return Err(INVALID);
        }
    }
    if let Some(v) = table.attrs.get_mut("spellcheck")
        && v == "true"
    {
        *v = "false".into()
    }
    let [cols, head, tail @ ..] = table.children.as_mut_slice() else {
        return Err(INVALID);
    };
    let width = cols.children.len();
    if cols.tag != "colgroup"
        || head.tag != "thead"
        || head.children.len() != 1
        || tail.len() > 1
        || !(1..=256).contains(&width)
    {
        return Err(INVALID);
    }
    let mut styles = Vec::with_capacity(width);
    for col in &cols.children {
        let style = col
            .attrs
            .get("style")
            .map(String::as_str)
            .unwrap_or_default();
        if col.tag != "col" || !style.is_empty() && !super::super::protyle::style(style) {
            return Err(INVALID);
        }
        styles.push(style)
    }
    let encoded = styles.join("|");
    if encoded.len() > 65536 {
        return Err(LARGE);
    }
    let mut rows = vec![
        json!({"Type":"NodeTableHead","Data":"thead","Children":[row(&mut head.children[0],true,width)?]}),
    ];
    if let [body] = tail {
        if body.tag != "tbody" || (body.children.len() + 1) * width > 16384 {
            return Err(INVALID);
        }
        for tr in &mut body.children {
            rows.push(row(tr, false, width)?)
        }
    }
    out["TableAligns"] = json!(vec![0; width]);
    out["Children"] = Value::Array(rows);
    // The table toolbar changes <col> elements before the block-level
    // width cache. Validate that stale cache but rebuild it only from cols.
    if let Some(v) = e.attrs.remove("colgroup")
        && (v.len() > 65536 || !super::super::protyle::property(&out, "colgroup", &v))
    {
        return Err(INVALID);
    }
    if !encoded.is_empty() {
        out["Properties"]["colgroup"] = json!(encoded);
        e.attrs.insert("colgroup".into(), encoded);
    }
    let mut renderer = super::super::Renderer {
        view: true,
        ..Default::default()
    };
    renderer.block(&out, Some(1), 0, None)?;
    if tokens(&renderer.html, false, true)?.as_slice() != std::slice::from_ref(e) {
        return Err(INVALID);
    }
    Ok(out)
}
