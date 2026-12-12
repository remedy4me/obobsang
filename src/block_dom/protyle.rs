//! Additional projections for the first-party Protyle client. Tables and
//! images require a separate strict renderer transaction round trip to edit.
use super::{INVALID, LARGE, LIMIT, ZW, attr, children, escape, field, kind};
use crate::{Result, siyuan};
use serde_json::Value;

pub(super) fn legacy_marker(n: &Value) -> bool {
    n["Type"] == "NodeListItem"
        && n["Data"].as_str().is_some_and(|s| {
            matches!(s, "*" | "-" | "+")
                || s.parse::<u64>().is_ok_and(|i| n["ListData"]["Num"] == i)
        })
}

pub(super) fn legacy_inline(n: &Value) -> bool {
    matches!(
        n["Type"].as_str(),
        Some("NodeText" | "NodeHeadingC8hMarker" | "NodeTextMark")
    ) && n["Properties"]
        .as_object()
        .is_some_and(|props| props.len() == 1 && props["id"] == "")
}

fn length(value: &str) -> bool {
    ["%", "px", "vw", "em", "rem"].iter().any(|unit| {
        value.strip_suffix(unit).is_some_and(|v| {
            v.len() <= 12
                && v.bytes().all(|c| c.is_ascii_digit() || c == b'.')
                && v.parse::<f32>().is_ok_and(|n| n <= 65535.)
        })
    })
}

pub(super) fn style(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 2048
        && s.split(';')
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .all(|v| {
                if super::css(v) {
                    return true;
                }
                let Some((name, value)) = v.split_once(':') else {
                    return false;
                };
                let value = value.trim();
                match name.trim() {
                    "min-width" | "width" | "max-width" | "height" | "line-height" => length(value),
                    "color" | "background-color" => value
                        .strip_prefix("var(--b3-")
                        .and_then(|v| v.strip_suffix(')'))
                        .is_some_and(|v| {
                            !v.is_empty()
                                && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                        }),
                    _ => false,
                }
            })
}

pub(super) fn property(n: &Value, k: &str, v: &str) -> bool {
    match (n["Type"].as_str(), k) {
        (Some("NodeTable"), "colgroup") => v.split('|').all(|col| col.is_empty() || style(col)),
        (Some("NodeAttributeView"), "custom-sy-av-view") => crate::api::valid(v),
        // Database membership is display metadata. Never let generic block
        // writes create a binding, or use this hint as a read grant.
        (_, "custom-avs") => v.split(',').all(crate::api::valid),
        _ => false,
    }
}

pub(crate) fn local_image(path: &str) -> bool {
    path.starts_with("assets/")
        && path.len() <= 2048
        && path.split('/').all(|part| {
            !part.is_empty()
                && part.trim() == part
                && !part.starts_with('.')
                && part
                    .chars()
                    .all(|c| c.is_alphanumeric() || " ._-()[]".contains(c))
        })
        && path.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "jpg" | "jpeg" | "png" | "webp" | "gif" | "avif" | "bmp"
            )
        })
}

pub(super) fn image_ial(image: &Value, ial: &Value) -> Result<()> {
    let props = &image["Properties"];
    let mut expected = String::from("{:");
    for key in ["style", "parent-style"] {
        if let Some(v) = props[key].as_str() {
            attr(&mut expected, key, v)?
        }
    }
    expected.push('}');
    if field(ial, "Data")? != expected {
        return Err(INVALID);
    }
    Ok(())
}

pub(super) fn image(nodes: &[Value], i: usize, in_cell: bool, out: &mut String) -> Result<()> {
    let n = &nodes[i];
    let parts = children(n)?;
    let [bang, lb, alt, rb, lp, dest, tail @ ..] = parts else {
        return Err(INVALID);
    };
    if !matches!(field(n, "Data")?, "" | "span")
        || n.get("ID").is_some()
        || [
            kind(bang)?,
            kind(lb)?,
            kind(alt)?,
            kind(rb)?,
            kind(lp)?,
            kind(dest)?,
        ] != [
            "NodeBang",
            "NodeOpenBracket",
            "NodeLinkText",
            "NodeCloseBracket",
            "NodeOpenParen",
            "NodeLinkDest",
        ]
        || parts
            .iter()
            .any(|p| p.get("ID").is_some() || !children(p).is_ok_and(|v| v.is_empty()))
    {
        return Err(INVALID);
    }
    let title = match tail {
        [rp] if kind(rp)? == "NodeCloseParen" => "",
        [space, title, rp]
            if kind(space)? == "NodeLinkSpace"
                && kind(title)? == "NodeLinkTitle"
                && kind(rp)? == "NodeCloseParen" =>
        {
            field(title, "Data")?
        }
        _ => return Err(INVALID),
    };
    let src = field(dest, "Data")?;
    if !local_image(src) {
        return Err(INVALID);
    }
    if i == 0 || (i == 1 && in_cell) || out.ends_with('\n') {
        out.push(ZW)
    }
    out.push_str(r#"<span contenteditable="false" data-type="img" class="img""#);
    let props = &n["Properties"];
    if !props.is_null()
        && !props.as_object().is_some_and(|m| {
            m.keys()
                .all(|k| matches!(k.as_str(), "style" | "parent-style"))
        })
    {
        return Err(INVALID);
    }
    let parent = field(props, "parent-style")?.replace("display: block;", "");
    if !parent.trim().is_empty() {
        if !style(parent.trim()) {
            return Err(INVALID);
        }
        attr(out, "style", parent.trim())?;
    }
    out.push_str("><span> </span><span");
    let mut extras = Vec::new();
    let mut width = None;
    for part in field(props, "style")?
        .split(';')
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        if matches!(part, "display: block" | "flex: 0 0 auto") {
            continue;
        }
        if !style(part) {
            return Err(INVALID);
        }
        if part
            .split_once(':')
            .is_some_and(|(key, _)| key.trim().ends_with("width"))
        {
            if width.is_some() {
                return Err(INVALID);
            }
            width = Some(format!("{};", part.replace("vw", "%")));
        } else {
            extras.push(format!("{part};"))
        }
    }
    if let Some(width) = width {
        attr(out, "style", &width)?
    }
    out.push_str(r##"><span class="protyle-action protyle-icons"><span class="protyle-icon protyle-icon--only"><svg class="svg"><use xlink:href="#iconMore"></use></svg></span></span><img"##);
    attr(out, "src", src)?;
    attr(out, "data-src", src)?;
    attr(out, "loading", "lazy")?;
    let alt = field(alt, "Data")?;
    if !alt.is_empty() {
        attr(out, "alt", &siyuan::decode_entities(alt))?
    }
    if !title.is_empty() {
        attr(out, "title", title)?
    }
    if !extras.is_empty() {
        attr(out, "style", &extras.join(" "))?
    }
    out.push_str(r#" /><span class="protyle-action__drag"></span><span class="protyle-action__title"><span>"#);
    out.push_str(&escape(title)?);
    out.push_str("</span></span></span><span> </span></span>");
    if nodes.get(i + 1).is_none_or(|v| {
        v["Type"] == "NodeImage" || v["Type"] == "NodeKramdownSpanIAL" && nodes.len() == i + 2
    }) {
        out.push(ZW)
    }
    Ok(())
}

pub(super) fn callout(n: &Value, out: &mut String) -> Result<()> {
    let ty = field(n, "CalloutType")?;
    if ty.is_empty()
        || ty.len() > 64
        || !ty
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return Err(INVALID);
    }
    out.push_str(
        r#"<div class="callout-info" contenteditable="false"><span class="callout-icon">"#,
    );
    let icon = field(n, "CalloutIcon")?;
    match n.get("CalloutIconType").map_or(Some(0), Value::as_u64) {
        Some(0) => out.push_str(&escape(icon)?),
        Some(1) if local_image(icon) => {
            out.push_str(r#"<img class="callout-img""#);
            attr(out, "src", icon)?;
            out.push_str(" />");
        }
        _ => return Err(INVALID),
    }
    out.push_str(
        r#"</span><span contenteditable="true" spellcheck="false" class="callout-title">"#,
    );
    let mut title = field(n, "CalloutTitle")?;
    if title.is_empty() && n["CalloutTitleExplicit"] != true {
        title = match ty {
            "NOTE" => "Note",
            "TIP" => "Tip",
            "WARNING" => "Warning",
            "CAUTION" => "Caution",
            "IMPORTANT" => "Important",
            _ => ty,
        }
    }
    out.push_str(&escape(title)?);
    out.push_str(r#"</span></div><div class="callout-content">"#);
    Ok(())
}

fn cell_attrs(cell: &Value, out: &mut String) -> Result<()> {
    let mut style_value = String::new();
    if let Some(map) = cell.get("Properties") {
        for (key, value) in map.as_object().ok_or(INVALID)? {
            let v = value.as_str().ok_or(INVALID)?;
            match key.as_str() {
                "style" if style(v) => style_value = v.to_owned(),
                "rowspan" | "colspan"
                    if v.parse::<u16>().is_ok_and(|n| (1..=1024).contains(&n)) =>
                {
                    attr(out, key, v)?
                }
                "updated" if v.len() == 14 && v.bytes().all(|n| n.is_ascii_digit()) => {
                    attr(out, key, v)?
                }
                _ => return Err(INVALID),
            }
        }
    }
    let align = match cell.get("TableCellAlign").map_or(Some(0), Value::as_u64) {
        Some(0) => "",
        Some(1) => "left",
        Some(2) => "center",
        Some(3) => "right",
        _ => return Err(INVALID),
    };
    if !align.is_empty() && !style_value.contains("text-align") {
        if !style_value.is_empty() && !style_value.ends_with(';') {
            style_value.push(';')
        }
        style_value.push_str(&format!("text-align: {align};"));
    }
    if !style_value.is_empty() {
        attr(out, "style", &style_value)?
    }
    Ok(())
}

pub(super) fn table(n: &Value, out: &mut String, highlight: Option<&regex::Regex>) -> Result<()> {
    let [head, body @ ..] = children(n)? else {
        return Err(INVALID);
    };
    let [header] = children(head)? else {
        return Err(INVALID);
    };
    if kind(head)? != "NodeTableHead" || children(header)?.is_empty() {
        return Err(INVALID);
    }
    out.push_str(r#"<div contenteditable="false"><table contenteditable="true" spellcheck="false"><colgroup>"#);
    let cols = field(&n["Properties"], "colgroup")?;
    if cols.is_empty() {
        for cell in children(header)? {
            let mut widths = String::new();
            for decl in field(&cell["Properties"], "style")?
                .split(';')
                .map(str::trim)
            {
                if decl
                    .split_once(':')
                    .is_some_and(|(k, _)| k.trim().ends_with("width"))
                {
                    widths.push_str(decl);
                    widths.push(';')
                }
            }
            out.push_str("<col");
            if !widths.is_empty() {
                attr(out, "style", &widths)?
            }
            out.push_str(" />");
        }
    } else {
        for col in cols.split('|') {
            out.push_str("<col");
            if !col.is_empty() {
                attr(out, "style", col)?
            }
            out.push_str(" />");
        }
    }
    out.push_str("</colgroup><thead>");
    for (i, row) in std::iter::once(header).chain(body).enumerate() {
        if i == 1 {
            out.push_str("<tbody>")
        }
        if kind(row)? != "NodeTableRow" || row.get("ID").is_some() {
            return Err(INVALID);
        }
        out.push_str("<tr");
        cell_attrs(row, out)?;
        out.push('>');
        for cell in children(row)? {
            if kind(cell)? != "NodeTableCell"
                || cell.get("TableCellRich").is_some()
                || cell.get("ID").is_some()
            {
                return Err(INVALID);
            }
            out.push_str(if i == 0 { "<th" } else { "<td" });
            cell_attrs(cell, out)?;
            out.push('>');
            let mut nodes = children(cell)?;
            if let Some((marker, rest)) = nodes.split_first()
                && marker["Type"] == "NodeKramdownSpanIAL"
            {
                let props = cell["Properties"].as_object().ok_or(INVALID)?;
                let mut expected = String::from("{:");
                for (key, value) in props {
                    attr(&mut expected, key, value.as_str().ok_or(INVALID)?)?;
                }
                expected.push('}');
                if marker["Data"] != expected
                    || marker.get("ID").is_some()
                    || !children(marker)?.is_empty()
                {
                    return Err(INVALID);
                }
                nodes = rest;
            }
            super::inline(nodes, false, out, highlight, true, true)?;
            out.push_str(if i == 0 { "</th>" } else { "</td>" });
            if out.len() > LIMIT {
                return Err(LARGE);
            }
        }
        out.push_str("</tr>");
        if i == 0 {
            out.push_str("</thead>")
        }
    }
    if !body.is_empty() {
        out.push_str("</tbody>")
    }
    out.push_str(r#"</table><div class="protyle-action__table"><div class="table__resize"></div><div class="table__select"></div></div></div>"#);
    Ok(())
}
