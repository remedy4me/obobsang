//! Normalize only known transient highlighter and KaTeX decorations. Never
//! evaluate code or formulas, and never copy a cached preview into the AST.
use super::*;

fn measurement(raw: &str) -> bool {
    let s = ["em", "px", "%"]
        .into_iter()
        .find_map(|unit| raw.strip_suffix(unit))
        .unwrap_or(raw);
    !s.is_empty()
        && s.len() <= 16
        && s.bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-'))
        && s.parse::<f32>().is_ok_and(|f| f.abs() < 65536.)
}
fn declarations(raw: &str, allow: impl Fn(&str, &str) -> bool) -> bool {
    raw.len() <= 2048
        && raw
            .split(';')
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .all(|d| {
                d.split_once(':')
                    .is_some_and(|(k, v)| allow(k.trim(), v.trim()))
            })
}
fn classes(value: &str) -> bool {
    value.len() <= 256
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b' '))
}
fn flag(e: &mut Element) -> Result<bool> {
    match e.attrs.remove("data-render").as_deref() {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        _ => Err(INVALID),
    }
}

fn highlight(e: &Element, out: &mut String) -> Result<()> {
    if e.tag.is_empty() {
        out.push_str(&e.text);
        return Ok(());
    }
    if e.tag != "span"
        || e.attrs.len() != 1
        || !classes(e.get("class")?)
        || !e.get("class")?.starts_with("hljs-")
    {
        return Err(INVALID);
    }
    for c in &e.children {
        highlight(c, out)?
    }
    Ok(())
}

fn lines(e: &mut Element) -> Result<()> {
    if e.tag != "div" {
        return Err(INVALID);
    }
    if e.attrs.is_empty() && e.children.is_empty() {
        return Ok(());
    }
    if !matches!(e.get("class")?, "fn__none" | "protyle-linenumber__rows")
        || e.attrs.iter().any(|(k, v)| {
            !matches!(
                (k.as_str(), v.as_str()),
                ("class", _) | ("contenteditable", "false")
            )
        })
    {
        return Err(INVALID);
    }
    for line in &e.children {
        if line.tag != "span"
            || !line.content()?.bytes().all(|b| b.is_ascii_digit())
            || line.attrs.iter().any(|(k, v)| {
                k != "style" || !declarations(v, |k, v| k == "height" && measurement(v))
            })
        {
            return Err(INVALID);
        }
    }
    e.attrs.clear();
    e.children.clear();
    Ok(())
}

pub(super) fn code(e: &mut Element) -> Result<()> {
    if let Some(style) = e.attrs.get("style")
        && declarations(style, |k, v| k == "line-height" && measurement(v))
    {
        e.attrs.remove("style");
    }
    let [action, hljs, _] = e.children.as_mut_slice() else {
        return Err(INVALID);
    };
    for icon in action.children.iter_mut().skip(2) {
        if icon
            .attrs
            .remove("aria-label")
            .is_some_and(|v| v.len() > 256)
        {
            return Err(INVALID);
        }
    }
    flag(hljs)?;
    if let Some(style) = hljs.attrs.remove("style")
        && !declarations(&style, |k, v| k == "display" && v == "block")
    {
        return Err(INVALID);
    }
    let [numbers, source] = hljs.children.as_mut_slice() else {
        return Err(INVALID);
    };
    lines(numbers)?;
    if source.get("spellcheck")? == "true" {
        source.attrs.insert("spellcheck".into(), "false".into());
    }
    if !declarations(source.get("style")?, |key, v| match key {
        "flex" => matches!(v, "1" | "1 1 0%" | "1 1 0px"),
        "white-space" => matches!(v, "pre" | "pre-wrap"),
        "word-break" => matches!(v, "initial" | "break-word" | "normal"),
        "font-variant-ligatures" => matches!(v, "normal" | "none"),
        "padding-left" => measurement(v),
        _ => false,
    }) {
        return Err(INVALID);
    }
    source.attrs.insert("style".into(), "flex: 1".into());
    let mut text = String::new();
    for c in &source.children {
        highlight(c, &mut text)?
    }
    source.children.clear();
    source.push(&text);
    Ok(())
}

fn cache(element: &Element) -> Result<()> {
    if element.tag.is_empty() {
        return Ok(());
    }
    if element.tag != "span"
        || element.attrs.iter().any(|(k, v)| !match k.as_str() {
            "class" => classes(v),
            "aria-hidden" => v == "true",
            "contenteditable" => v == "false",
            "style" => declarations(v, |k, v| match k {
                "height"
                | "width"
                | "min-width"
                | "top"
                | "bottom"
                | "margin-left"
                | "margin-right"
                | "padding-left"
                | "padding-right"
                | "vertical-align"
                | "border-bottom-width"
                | "border-top-width"
                | "font-size" => measurement(v),
                "position" => v == "relative",
                "display" => matches!(v, "block" | "inline-block"),
                _ => false,
            }),
            _ => false,
        })
    {
        return Err(INVALID);
    }
    for c in &element.children {
        cache(c)?
    }
    Ok(())
}

pub(super) fn math(e: &mut Element, inline: bool) -> Result<()> {
    let rendered = flag(e)?;
    if inline
        && let Some(style) = e.attrs.get("style")
        && declarations(style, |k, v| {
            matches!(
                (k, v),
                ("max-width", "100%")
                    | ("overflow-x", "auto")
                    | ("overflow-y", "hidden")
                    | ("display", "inline-block")
            )
        })
    {
        e.attrs.remove("style");
    }
    let target = if inline {
        e
    } else {
        e.children.first_mut().ok_or(INVALID)?
    };
    if !target.children.is_empty() {
        if !rendered {
            return Err(INVALID);
        }
        for part in &target.children {
            cache(part)?
        }
        target.children.clear();
    }
    Ok(())
}
