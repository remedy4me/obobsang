use super::{Block, INVALID, Part};
use crate::{
    Result,
    block_dom::read::{Element, tree},
};

fn inline(
    nodes: &[Element],
    styles: &mut Vec<&'static str>,
    link: Option<&Element>,
    out: &mut Vec<Part>,
) -> Result<()> {
    for n in nodes {
        if n.tag == "a" {
            if link.is_some()
                || !styles.is_empty()
                || !n.attrs.contains_key("href")
                || n.attrs
                    .keys()
                    .any(|s| !matches!(s.as_str(), "href" | "title"))
            {
                return Err(INVALID);
            }
            inline(&n.children, styles, Some(n), out)?;
            continue;
        }
        if !n.attrs.is_empty() {
            return Err(INVALID);
        }
        let style = match n.tag.as_str() {
            "b" | "strong" => "strong",
            "i" | "em" => "em",
            "u" => "u",
            "s" | "del" | "strike" => "s",
            "mark" => "mark",
            "code" => "code",
            "span" => {
                inline(&n.children, styles, link, out)?;
                continue;
            }
            "" => {
                let mut part = Part {
                    text: n.text.clone(),
                    style: styles.join(" "),
                    ..Part::default()
                };
                if let Some(a) = link {
                    if !styles.is_empty() {
                        return Err(INVALID);
                    }
                    part.style = "a".to_string();
                    part.href = a.attrs["href"].clone();
                    part.title = a.attrs.get("title").cloned().unwrap_or_default();
                }
                out.push(part);
                continue;
            }
            _ => return Err(INVALID),
        };
        if styles.contains(&style) {
            return Err(INVALID);
        }
        styles.push(style);
        inline(&n.children, styles, link, out)?;
        styles.pop();
    }
    Ok(())
}
fn forest(nodes: &[Element], out: &mut Vec<Block>) -> Result<()> {
    let block = |e: &Element| {
        matches!(
            e.tag.as_str(),
            "html" | "body" | "div" | "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
        )
    };
    if !nodes.iter().any(block) {
        let mut parts = vec![];
        inline(nodes, &mut vec![], None, &mut parts)?;
        out.push(Block { level: 0, parts });
        return Ok(());
    }
    for n in nodes {
        if n.tag.is_empty() && n.text.trim().is_empty() {
            continue;
        }
        if !block(n) || !n.attrs.is_empty() {
            return Err(INVALID);
        }
        if matches!(n.tag.as_str(), "html" | "body" | "div") {
            forest(&n.children, out)?;
        } else {
            let level = n
                .tag
                .strip_prefix('h')
                .unwrap_or("0")
                .parse::<u8>()
                .map_err(|_| INVALID)?;
            let mut parts = vec![];
            inline(&n.children, &mut vec![], None, &mut parts)?;
            out.push(Block { level, parts });
        }
    }
    Ok(())
}
// WebKitGTK annotates a pasted HTML fragment with its default computed CSS,
// even when the source application only supplied <p><strong>…</strong></p>.
// Discard a narrow set of presentational defaults. Never render this CSS or
// convert an unknown declaration into a silent loss of semantic formatting.
fn neutral_css(style: &str) -> bool {
    fn color(value: &str) -> bool {
        let Some(channels) = value.strip_suffix(')') else {
            return false;
        };
        let (channels, n) = if let Some(rgb) = channels.strip_prefix("rgb(") {
            (rgb, 3)
        } else if let Some(rgba) = channels.strip_prefix("rgba(") {
            (rgba, 4)
        } else {
            return false;
        };
        let mut values = channels.split(',').map(str::trim);
        for _ in 0..3 {
            if !values.next().is_some_and(|s| s.parse::<u8>().is_ok()) {
                return false;
            }
        }
        if n == 4
            && !values
                .next()
                .is_some_and(|s| s.parse::<f32>().is_ok_and(|a| (0.0..=1.0).contains(&a)))
        {
            return false;
        }
        values.next().is_none()
    }
    style.len() <= 2048
        && style
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .all(|s| {
                let Some((property, value)) = s.split_once(':') else {
                    return false;
                };
                match (property.trim(), value.trim()) {
                    ("caret-color" | "color" | "-webkit-tap-highlight-color", c) => color(c),
                    (
                        "font-style" | "font-variant-caps" | "letter-spacing" | "white-space",
                        "normal",
                    )
                    | ("font-weight", "400" | "normal")
                    | ("text-align", "start")
                    | ("text-transform" | "text-decoration-line", "none")
                    | ("text-decoration-thickness", "auto")
                    | ("text-decoration-style", "solid")
                    | ("text-indent" | "word-spacing" | "-webkit-text-stroke-width", "0px")
                    | ("orphans" | "widows", "2") => true,
                    _ => false,
                }
            })
}

fn strip_defaults(nodes: &mut [Element]) -> Result<()> {
    for n in nodes {
        if let Some(style) = n.attrs.remove("style")
            && !neutral_css(&style)
        {
            return Err(INVALID);
        }
        strip_defaults(&mut n.children)?;
    }
    Ok(())
}

pub(super) fn parse(input: &str) -> Result<Vec<Block>> {
    // WebKit and Windows may annotate the fragment boundary. Retain the
    // surrounding HTML for validation instead of trusting comments to hide it.
    let html = input
        .replacen("<!--StartFragment-->", "", 1)
        .replacen("<!--EndFragment-->", "", 1);
    let mut nodes = tree(&html, true)?;
    strip_defaults(&mut nodes)?;
    let mut out = vec![];
    forest(&nodes, &mut out)?;
    Ok(out)
}
