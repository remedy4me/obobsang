//! Safe, offline subset of Lute BlockDOM. This is an interchange format,
//! not general HTML: no scripts, embedded queries, external loads or WebView.
pub(crate) mod dates;
mod protyle;
pub(crate) use protyle::local_image;
pub(crate) mod read;
pub(crate) mod write;

use crate::{Error, Result, api, attributes, siyuan};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub use read::parse;

const ZW: char = '\u{200b}';
const JOINER: char = '\u{2060}';
const LIMIT: usize = 8 * 1024 * 1024;
const MAX_DEPTH: usize = 40;
const INVALID: Error = Error::Invalid("BlockDOM 结构、属性或标记不受支持");
const LARGE: Error = Error::Invalid("BlockDOM 过大或层级过深");
const BAD_ID: Error = Error::Invalid("BlockDOM 块 ID 无效或重复");

fn children(n: &Value) -> Result<&[Value]> {
    match &n["Children"] {
        Value::Null => Ok(&[]),
        Value::Array(a) => Ok(a),
        _ => Err(INVALID),
    }
}
fn field<'a>(n: &'a Value, k: &str) -> Result<&'a str> {
    match n.get(k) {
        Some(v) => v.as_str().ok_or(INVALID),
        None => Ok(""),
    }
}
fn kind(n: &Value) -> Result<&str> {
    field(n, "Type")
}
fn escape(s: &str) -> Result<String> {
    if s.len() > LIMIT
        || s.chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(INVALID);
    }
    Ok(siyuan::encode_mark(s))
}
fn attr(out: &mut String, k: &str, v: &str) -> Result<()> {
    out.push(' ');
    out.push_str(k);
    out.push_str("=\"");
    out.push_str(&escape(v)?);
    out.push('"');
    if out.len() > LIMIT {
        return Err(LARGE);
    }
    Ok(())
}
fn property(k: &str) -> bool {
    matches!(
        k,
        "updated" | "bookmark" | "fold" | "heading-fold" | "style" | dates::KEY
    ) || attributes::editable(k)
}
fn css(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 2048
        && s.split(';').filter(|p| !p.trim().is_empty()).all(|decl| {
            let Some((key, value)) = decl.split_once(':') else {
                return false;
            };
            let value = value.trim();
            match key.trim() {
                "text-align" => matches!(
                    value,
                    "left" | "center" | "right" | "justify" | "start" | "end"
                ),
                "color" | "background-color" => {
                    let v = value
                        .strip_prefix("var(--b3-font-")
                        .and_then(|s| s.strip_suffix(')'))
                        .unwrap_or(value);
                    !v.is_empty()
                        && v.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'#' | b'-'))
                }
                _ => false,
            }
        })
}

fn properties(n: &Value, out: &mut String, view: bool) -> Result<()> {
    let Some(props) = n.get("Properties") else {
        return Ok(());
    };
    let props = props.as_object().ok_or(INVALID)?;
    if props.len() > 64 {
        return Err(LARGE);
    }
    for (k, v) in props {
        let raw = v.as_str().ok_or(INVALID)?;
        if k == "id" {
            if n["ID"] != raw {
                return Err(BAD_ID);
            }
            continue;
        }
        if !(property(k) || view && protyle::property(n, k, raw))
            || raw.len() > 65536
            || k == "style" && !(css(raw) || view && protyle::style(raw))
            || k == "updated" && (raw.len() != 14 || !raw.bytes().all(|c| c.is_ascii_digit()))
            || matches!(k.as_str(), "heading-fold" | "fold") && !matches!(raw, "0" | "1")
        {
            return Err(INVALID);
        }
        if k == dates::KEY {
            if !matches!(n["Type"].as_str(), Some("NodeHeading" | "NodeParagraph")) {
                return Err(INVALID);
            }
            dates::read(raw)?;
        }
        if k == "heading-fold" || (k == "fold" && n["Properties"]["heading-fold"] == "1") {
            continue;
        }
        // Preserve the stored newline escape in the HTML attribute.
        attr(out, k, &siyuan::decode_entities(raw))?;
    }
    Ok(())
}

fn icon(out: &mut String, id: &str) {
    out.push_str("<svg><use xlink:href=\"#icon");
    out.push_str(id);
    out.push_str("\"></use></svg>");
}
fn footer(n: &Value, out: &mut String, refs: usize) -> Result<()> {
    out.push_str("<div class=\"protyle-attr\" contenteditable=\"false\">");
    for (k, symbol) in [
        ("bookmark", ""),
        ("name", "N"),
        ("alias", "A"),
        ("memo", "M"),
    ] {
        let v = attributes::decode(field(&n["Properties"], k)?);
        if v.is_empty() {
            continue;
        }
        out.push_str("<div class=\"protyle-attr--");
        out.push_str(k);
        if k == "memo" {
            out.push_str(" ariaLabel\"");
            attr(out, "aria-label", &v)?;
            out.push_str(" data-position=\"4north\">");
        } else {
            out.push_str("\">")
        }
        if !symbol.is_empty() {
            icon(out, symbol)
        }
        if k != "memo" {
            out.push_str(&escape(&v)?)
        }
        out.push_str("</div>");
    }
    if n["Properties"]["custom-avs"]
        .as_str()
        .is_some_and(|v| !v.is_empty())
    {
        out.push_str(r#"<div class="protyle-attr--av">"#);
        icon(out, "Database");
        out.push_str("</div>");
    }
    if refs > 0 {
        out.push_str(&format!(
            r#"<div class="protyle-attr--refcount popover__block">{refs}</div>"#
        ));
    }
    out.push(ZW);
    out.push_str("</div></div>");
    Ok(())
}

fn safe_uri(s: &str) -> bool {
    if s.is_empty()
        || s.trim() != s
        || s.chars().any(char::is_control)
        || s.contains('\\')
        || s.starts_with("//")
    {
        return false;
    }
    s.split_once(':').is_none_or(|(scheme, _)| {
        matches!(
            scheme.to_ascii_lowercase().as_str(),
            "http" | "https" | "mailto" | "siyuan"
        )
    })
}

fn joined(t: &str) -> bool {
    t.split_whitespace()
        .any(|k| matches!(k, "code" | "tag" | "kbd" | "sup" | "sub"))
}
fn mark(n: &Value, out: &mut String, prev_tag: bool, next: &Value, view: bool) -> Result<bool> {
    let t = field(n, "TextMarkType")?;
    let mut seen = HashSet::new();
    let mut special = 0;
    for k in t.split(' ') {
        if !seen.insert(k) {
            return Err(INVALID);
        }
        match k {
            "text" | "strong" | "em" | "mark" | "u" | "s" | "code" | "kbd" | "sup" | "sub" => (),
            "a" | "inline-math" | "block-ref" | "tag" => special += 1,
            _ => return Err(INVALID),
        }
    }
    let known = |key: &str| match key {
        "Type" | "TextMarkType" | "TextMarkTextContent" | "Properties" => true,
        "TextMarkAHref" | "TextMarkATitle" => seen.contains("a"),
        "TextMarkBlockRefID" | "TextMarkBlockRefSubtype" => seen.contains("block-ref"),
        "TextMarkInlineMathContent" => seen.contains("inline-math"),
        _ => false,
    };
    if special > 1 || !n.as_object().is_some_and(|m| m.keys().all(|k| known(k))) {
        return Err(INVALID);
    }
    let tag = seen.contains("tag");
    if prev_tag && tag {
        out.push(' ')
    }
    if joined(t) && !out.ends_with(ZW) {
        out.push(ZW)
    }
    out.push_str("<span");
    attr(out, "data-type", t)?;
    let mut text = field(n, "TextMarkTextContent")?;
    if seen.contains("a") {
        let href = siyuan::decode_entities(field(n, "TextMarkAHref")?);
        if !safe_uri(&href) {
            return Err(INVALID);
        }
        attr(out, "data-href", &href)?;
        let title = field(n, "TextMarkATitle")?;
        if !title.is_empty() {
            attr(out, "data-title", &siyuan::decode_entities(title))?
        }
    } else if seen.contains("block-ref") {
        let target = field(n, "TextMarkBlockRefID")?;
        let subtype = field(n, "TextMarkBlockRefSubtype")?;
        if !api::valid(target) || !matches!(subtype, "s" | "d") {
            return Err(INVALID);
        }
        if text.chars().all(|c| c.is_whitespace() || c == ZW) {
            text = target;
        }
        attr(out, "data-subtype", subtype)?;
        attr(out, "data-id", target)?;
    } else if seen.contains("inline-math") {
        let formula = field(n, "TextMarkInlineMathContent")?;
        if formula.is_empty() || !text.is_empty() {
            return Err(INVALID);
        }
        out.push_str(" data-subtype=\"math\"");
        attr(out, "data-content", &siyuan::decode_title(formula))?;
        out.push_str(" contenteditable=\"false\" class=\"render-node\"");
    }
    if view && protyle::legacy_inline(n) {
        attr(out, "id", "")?;
    } else if let Some(props) = n.get("Properties") {
        let s = field(props, "style")?;
        if !css(s) || props.as_object().is_none_or(|p| p.len() != 1) {
            return Err(INVALID);
        }
        attr(out, "style", s)?;
    }
    out.push('>');
    if joined(t) {
        out.push(JOINER)
    }
    out.push_str(&escape(&siyuan::decode_entities(text))?);
    out.push_str("</span>");
    if joined(t) && !next["Data"].as_str().is_some_and(|s| s.starts_with(ZW)) {
        out.push(ZW)
    }
    Ok(tag)
}

fn inline(
    nodes: &[Value],
    heading: bool,
    out: &mut String,
    highlight: Option<&regex::Regex>,
    view: bool,
    in_cell: bool,
) -> Result<()> {
    if !in_cell {
        out.push_str("<div contenteditable=\"true\" spellcheck=\"false\">");
    }
    let mut prev_tag = false;
    for (i, n) in nodes.iter().enumerate() {
        if view && kind(n)? == "NodeBackslash" {
            let [content] = children(n)? else {
                return Err(INVALID);
            };
            if !matches!(kind(content)?, "NodeText" | "NodeBackslashContent")
                || !children(content)?.is_empty()
                || n.get("ID").is_some()
                || content.get("ID").is_some()
            {
                return Err(INVALID);
            }
            out.push_str(r#"<span data-type="backslash">"#);
            out.push_str(&escape(field(content, "Data")?)?);
            out.push_str("</span>");
            if out.len() > LIMIT {
                return Err(LARGE);
            }
            prev_tag = false;
            continue;
        }
        if view && kind(n)? == "NodeImage" {
            protyle::image(nodes, i, in_cell, out)?;
            if out.len() > LIMIT {
                return Err(LARGE);
            }
            prev_tag = false;
            continue;
        }
        if !children(n)?.is_empty() || n.get("ID").is_some() {
            return Err(INVALID);
        }
        if kind(n)? != "NodeTextMark"
            && !n.as_object().is_some_and(|m| {
                m.keys().all(|k| {
                    matches!(k.as_str(), "Type" | "Data")
                        || view && k == "Properties" && protyle::legacy_inline(n)
                })
            })
        {
            return Err(INVALID);
        }
        prev_tag = match kind(n)? {
            "NodeHeadingC8hMarker" if heading && i == 0 => false,
            "NodeText" => {
                let text = field(n, "Data")?;
                let mut end = 0;
                if let Some(pattern) = highlight {
                    for m in pattern.find_iter(text) {
                        out.push_str(&escape(&text[end..m.start()])?);
                        out.push_str(r#"<span data-type="search-mark">"#);
                        out.push_str(&escape(m.as_str())?);
                        out.push_str("</span>");
                        if out.len() > LIMIT {
                            return Err(LARGE);
                        }
                        end = m.end();
                    }
                }
                out.push_str(&escape(&text[end..])?);
                false
            }
            "NodeBr" if in_cell => {
                out.push_str("<br />");
                false
            }
            "NodeBr" | "NodeHardBreak" | "NodeSoftBreak" => {
                out.push('\n');
                false
            }
            "NodeTextMark" => mark(
                n,
                out,
                prev_tag,
                nodes.get(i + 1).unwrap_or(&Value::Null),
                view,
            )?,
            "NodeKramdownSpanIAL" if view && i > 0 && nodes[i - 1]["Type"] == "NodeImage" => {
                protyle::image_ial(&nodes[i - 1], n)?;
                false
            }
            "NodeKramdownSpanIAL"
                if i > 0
                    && nodes[i - 1]["Type"] == "NodeTextMark"
                    && nodes[i - 1]["Properties"]["style"].is_string() =>
            {
                let style = field(&nodes[i - 1]["Properties"], "style")?;
                if field(n, "Data")? != format!("{{: style=\"{style}\"}}") {
                    return Err(INVALID);
                }
                false
            }
            _ => return Err(INVALID),
        };
        if out.len() > LIMIT {
            return Err(LARGE);
        }
    }
    if !in_cell {
        out.push_str("</div>");
    }
    Ok(())
}

fn code(nodes: &[Value], out: &mut String) -> Result<()> {
    let [open, info, body, close] = nodes else {
        return Err(INVALID);
    };
    if kind(open)? != "NodeCodeBlockFenceOpenMarker"
        || kind(info)? != "NodeCodeBlockFenceInfoMarker"
        || kind(body)? != "NodeCodeBlockCode"
        || kind(close)? != "NodeCodeBlockFenceCloseMarker"
    {
        return Err(INVALID);
    }
    let language = String::from_utf8(
        STANDARD
            .decode(field(info, "CodeBlockInfo")?)
            .map_err(|_| INVALID)?,
    )
    .map_err(|_| INVALID)?;
    if language.len() > 120
        || !language
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_#.+-".contains(&c))
        || matches!(
            language.to_ascii_lowercase().as_str(),
            "mermaid"
                | "echarts"
                | "graphviz"
                | "flowchart"
                | "mindmap"
                | "plantuml"
                | "abc"
                | "infographic"
        )
    {
        return Err(INVALID);
    }
    out.push_str("<div class=\"protyle-action\"><span class=\"protyle-action--first protyle-action__language\" contenteditable=\"false\">");
    out.push_str(&language);
    out.push_str("</span><span class=\"fn__flex-1\"></span>");
    for (position, action, symbol) in [("first", "copy", "Copy"), ("last", "menu", "More")] {
        out.push_str(&format!("<span class=\"ariaLabel protyle-icon protyle-icon--{position} protyle-action__{action}\" data-position=\"4north\">"));
        icon(out, symbol);
        out.push_str("</span>");
    }
    out.push_str("</div><div class=\"hljs\"><div></div><div contenteditable=\"true\" style=\"flex: 1\" spellcheck=\"false\">");
    out.push_str(&escape(field(body, "Data")?)?);
    out.push_str("</div></div>");
    Ok(())
}

fn list_type(n: &Value) -> Result<&'static str> {
    match n["ListData"].get("Typ").map_or(Some(0), Value::as_i64) {
        Some(0) => Ok("u"),
        Some(1) => Ok("o"),
        Some(3) => Ok("t"),
        _ => Err(INVALID),
    }
}

fn task(nodes: &[Value]) -> Result<bool> {
    Ok(task_marker(nodes)? != " ")
}
pub(crate) fn task_marker(nodes: &[Value]) -> Result<&'static str> {
    let first = nodes.first().ok_or(INVALID)?;
    if kind(first)? != "NodeTaskListItemMarker" {
        return Err(INVALID);
    }
    match first
        .get("TaskListItemMarker")
        .map_or(Some(0), Value::as_u64)
    {
        Some(88 | 120) => Ok("X"),
        Some(47) => Ok("/"),
        Some(45) => Ok("-"),
        Some(32) => Ok(" "),
        Some(0) => match field(first, "Data")? {
            "[/]" => Ok("/"),
            "[-]" => Ok("-"),
            value @ ("" | "[ ]" | "[x]" | "[X]") => Ok(
                if first["TaskListItemChecked"]
                    .as_bool()
                    .unwrap_or(matches!(value, "[x]" | "[X]"))
                {
                    "X"
                } else {
                    " "
                },
            ),
            _ => Err(INVALID),
        },
        _ => Err(INVALID),
    }
}

// Go's GetParentFoldedHeading returns the outermost folded heading in the
// physical sibling list. Keep this display-only state out of stored IALs.
#[derive(Default)]
pub(crate) struct Folds<'a>([Option<&'a str>; 6]);
impl<'a> Folds<'a> {
    pub(crate) fn advance(&mut self, n: &'a Value) -> Option<&'a str> {
        if n["Type"] == "NodeHeading"
            && let Some(level) = n["HeadingLevel"].as_u64().filter(|l| (1..=6).contains(l))
        {
            let i = level as usize - 1;
            self.0[i..].fill(None);
            let parent = self.0.iter().flatten().copied().next();
            if n["Properties"]["fold"] == "1" && n["Properties"]["heading-fold"] != "1" {
                self.0[i] = n["ID"].as_str()
            }
            parent
        } else {
            self.0.iter().flatten().copied().next()
        }
    }
}

#[derive(Default)]
struct Renderer<'a> {
    html: String,
    ids: HashSet<String>,
    view: bool,
    page: Option<&'a HashMap<String, usize>>,
    highlight: Option<&'a regex::Regex>,
}
impl Renderer<'_> {
    fn block(
        &mut self,
        n: &Value,
        index: Option<usize>,
        depth: usize,
        parent: Option<&str>,
    ) -> Result<()> {
        if depth > MAX_DEPTH || self.ids.len() >= 20000 || self.html.len() > LIMIT {
            return Err(LARGE);
        }
        let id = field(n, "ID")?;
        if !api::valid(id) || !self.ids.insert(id.to_owned()) {
            return Err(BAD_ID);
        }
        let t = kind(n)?;
        if n.get("TableCellRich").is_some() || n.get("DocumentTitle").is_some() {
            return Err(INVALID);
        }
        let nodes = children(n)?;
        if matches!(t, "NodeMathBlock" | "NodeCodeBlock")
            && nodes
                .iter()
                .any(|p| !children(p).is_ok_and(|c| c.is_empty()))
        {
            return Err(INVALID);
        }
        if t != "NodeThematicBreak"
            && !field(n, "Data")?.is_empty()
            && !(self.view && protyle::legacy_marker(n))
        {
            return Err(INVALID);
        }
        let out = &mut self.html;
        out.push_str("<div");
        let mut marker = String::new();
        let mut action = "";
        let mut start = 0;
        let mut end = nodes.len();
        let mut columns = false;
        let class = match t {
            "NodeParagraph" => "p".into(),
            "NodeHeading" => {
                let level = n["HeadingLevel"]
                    .as_u64()
                    .filter(|v| (1..=6).contains(v))
                    .ok_or(INVALID)?;
                let class = format!("h{level}");
                attr(out, "data-subtype", &class)?;
                class
            }
            "NodeMathBlock" => "render-node".into(),
            "NodeThematicBreak" => "hr".into(),
            "NodeCodeBlock" => "code-block".into(),
            "NodeTable" if self.view => "table".into(),
            "NodeAttributeView" if self.view && nodes.is_empty() => {
                let av = field(n, "AttributeViewID")?;
                let mode = field(n, "AttributeViewType")?;
                if !api::valid(av) || !matches!(mode, "table" | "gallery" | "kanban") {
                    return Err(INVALID);
                }
                attr(out, "data-av-id", av)?;
                attr(out, "data-av-type", mode)?;
                "av".into()
            }
            "NodeCallout" if self.view => {
                attr(out, "data-subtype", field(n, "CalloutType")?)?;
                "callout".into()
            }
            "NodeSuperBlock" if self.view => {
                if nodes.len() < 4
                    || kind(&nodes[0])? != "NodeSuperBlockOpenMarker"
                    || kind(&nodes[1])? != "NodeSuperBlockLayoutMarker"
                    || kind(&nodes[end - 1])? != "NodeSuperBlockCloseMarker"
                    || !children(&nodes[1])?.is_empty()
                    || !children(&nodes[end - 1])?.is_empty()
                {
                    return Err(INVALID);
                }
                let layout = field(&nodes[1], "Data")?;
                if !matches!(layout, "" | "row" | "col") {
                    return Err(INVALID);
                }
                columns = layout == "col";
                attr(out, "data-sb-layout", if columns { "col" } else { "row" })?;
                start = 2;
                end -= 1;
                "sb".into()
            }
            "NodeBlockquote" => {
                start = usize::from(
                    nodes
                        .first()
                        .is_some_and(|v| v["Type"] == "NodeBlockquoteMarker"),
                );
                "bq".into()
            }
            "NodeList" => {
                attr(out, "data-subtype", list_type(n)?)?;
                "list".into()
            }
            "NodeListItem" => {
                action = list_type(n)?;
                marker = if action == "o" {
                    let num = n["ListData"]
                        .get("Num")
                        .map_or(Some(0), Value::as_u64)
                        .filter(|v| *v <= 999999999)
                        .ok_or(INVALID)?;
                    format!("{num}.")
                } else {
                    "*".into()
                };
                attr(out, "data-marker", &marker)?;
                attr(out, "data-subtype", action)?;
                let done = if action == "t" {
                    let done = task(nodes)?;
                    start = 1;
                    attr(out, "data-task", task_marker(nodes)?)?;
                    done
                } else {
                    false
                };
                if done {
                    "li protyle-task--done".into()
                } else {
                    "li".into()
                }
            }
            _ => return Err(INVALID),
        };
        if start != 0 && !children(&nodes[0])?.is_empty() {
            return Err(INVALID);
        }
        attr(out, "data-node-id", id)?;
        if let Some(i) = index {
            attr(out, "data-node-index", &i.to_string())?
        }
        attr(out, "data-type", t)?;
        attr(out, "class", &class)?;
        properties(n, out, self.view)?;
        let refs = self
            .page
            .as_ref()
            .and_then(|m| m.get(id))
            .copied()
            .unwrap_or(0);
        if refs > 0 {
            attr(out, "refcount", &refs.to_string())?
        }
        if let Some(id) = parent {
            if !api::valid(id) {
                return Err(BAD_ID);
            }
            attr(out, "parent-heading", id)?;
        }
        if t == "NodeMathBlock" {
            let [open, body, close] = nodes else {
                return Err(INVALID);
            };
            if kind(open)? != "NodeMathBlockOpenMarker"
                || kind(body)? != "NodeMathBlockContent"
                || kind(close)? != "NodeMathBlockCloseMarker"
            {
                return Err(INVALID);
            }
            attr(out, "data-content", field(body, "Data")?)?;
            attr(out, "data-subtype", "math")?;
        }
        out.push('>');
        match t {
            "NodeHeading" | "NodeParagraph" => {
                inline(
                    nodes,
                    t == "NodeHeading",
                    out,
                    self.highlight,
                    self.view,
                    false,
                )?;
            }
            "NodeMathBlock" => out.push_str("<div spin=\"1\"></div>"),
            "NodeCodeBlock" => code(nodes, out)?,
            "NodeTable" => protyle::table(n, out, self.highlight)?,
            "NodeAttributeView" => out.push_str(r#"<div spellcheck="false"></div>"#),
            "NodeThematicBreak" if nodes.is_empty() => {
                out.push_str("<div></div></div>");
                return Ok(());
            }
            "NodeList" | "NodeListItem" | "NodeBlockquote" | "NodeCallout" | "NodeSuperBlock" => {
                if t == "NodeCallout" {
                    protyle::callout(n, out)?
                }
                match action {
                    "o" => {
                        out.push_str(r#"<div class="protyle-action protyle-action--order" contenteditable="false" draggable="true">"#);
                        out.push_str(&marker);
                        out.push_str("</div>");
                    }
                    "t" | "u" => {
                        let symbol = if action == "u" {
                            out.push_str(r#"<div class="protyle-action" draggable="true">"#);
                            "Dot"
                        } else {
                            out.push_str(r#"<div class="protyle-action protyle-action--task" draggable="true">"#);
                            if task(nodes)? { "Check" } else { "Uncheck" }
                        };
                        icon(out, symbol);
                        out.push_str("</div>");
                    }
                    _ => (),
                }
                if nodes.len() <= start {
                    return Err(INVALID);
                }
                let mut folds = Folds::default();
                for (i, child) in nodes[start..end].iter().enumerate() {
                    if (t == "NodeList") != (child["Type"] == "NodeListItem")
                        || !self.view && t == "NodeList" && list_type(n)? != list_type(child)?
                    {
                        return Err(INVALID);
                    }
                    let folded = folds.advance(child);
                    if self.page.is_none() || folded.is_none() {
                        if columns && i != 0 {
                            self.html.push_str(
                                r#"<span class="sb__resize" contenteditable="false"></span>"#,
                            );
                        }
                        self.block(child, None, depth + 1, folded)?;
                    }
                }
                if t == "NodeCallout" {
                    self.html.push_str("</div>")
                }
            }
            _ => return Err(INVALID),
        }
        footer(n, &mut self.html, refs)?;
        if self.html.len() > LIMIT {
            return Err(LARGE);
        }
        Ok(())
    }
}

/// Render one stored raw Lute block. For NodeDocument emit its child forest,
/// exactly as the native getBlockDOM route does (no title or document wrapper).
pub fn render(node: &Value) -> Result<String> {
    if node["Type"] == "NodeDocument" {
        if !node["Children"].is_array() {
            return Err(INVALID);
        }
        render_many(children(node)?)
    } else {
        render_many(std::slice::from_ref(node))
    }
}

/// Render an ordered sibling sequence, giving each root a one-based index.
pub fn render_many(nodes: &[Value]) -> Result<String> {
    let mut renderer = Renderer::default();
    let mut folds = Folds::default();
    for (i, node) in nodes.iter().enumerate() {
        renderer.block(node, Some(i + 1), 0, folds.advance(node))?
    }
    Ok(renderer.html)
}

pub(crate) fn render_target(root: &Value, target: &Value) -> Result<String> {
    let mut renderer = Renderer {
        view: true,
        ..Renderer::default()
    };
    if std::ptr::eq(root, target) {
        let mut folds = Folds::default();
        for (i, node) in children(root)?.iter().enumerate() {
            renderer.block(node, Some(i + 1), 0, folds.advance(node))?;
        }
        return Ok(renderer.html);
    }
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        let mut folds = Folds::default();
        for sub in children(n)? {
            let parent = folds.advance(sub);
            if std::ptr::eq(sub, target) {
                renderer.block(sub, Some(1), 0, parent)?;
                return Ok(renderer.html);
            }
            stack.push(sub)
        }
    }
    Err(BAD_ID)
}

/// getDoc pages use an explicit index origin, hide folded children and
/// attach live reference counts, which must never enter persisted IALs.
pub(crate) fn render_page(
    nodes: &[&Value],
    index: usize,
    counts: &HashMap<String, usize>,
    highlight: Option<&regex::Regex>,
    target: Option<&str>,
) -> Result<String> {
    let mut renderer = Renderer {
        view: true,
        page: Some(counts),
        highlight,
        ..Renderer::default()
    };
    for (offset, node) in nodes.iter().enumerate() {
        renderer.highlight = highlight.filter(|_| target.is_none_or(|key| node["ID"] == key));
        renderer.block(node, Some(index + offset), 0, None)?
    }
    Ok(renderer.html)
}

/// Heading previews expose a single semantic parent for the entire section,
/// including deeper subheadings. This attribute is never saved into the AST.
pub(crate) fn render_section(nodes: &[Value], parent: Option<&str>) -> Result<String> {
    let mut renderer = Renderer::default();
    for (i, node) in nodes.iter().enumerate() {
        renderer.block(node, Some(i + 1), 0, if i == 0 { None } else { parent })?;
    }
    Ok(renderer.html)
}

/// Best-effort plain text for a local recovery copy. Never submit this view
/// as an edit. The original operations remain available separately.
pub fn recovery_text(dom: &str) -> String {
    fn collect(el: &read::Element, out: &mut String) {
        if el
            .attrs
            .get("class")
            .is_some_and(|s| s.split_ascii_whitespace().any(|c| c == "protyle-attr"))
        {
            return;
        }
        if matches!(el.tag.as_str(), "br" | "div" | "tr") && !out.is_empty() && !out.ends_with('\n')
        {
            out.push('\n');
        }
        if let Some(data) = el.attrs.get("data-content") {
            out.push_str(data);
            return;
        }
        if el.tag == "img"
            && let Some(src) = el.attrs.get("data-src").or_else(|| el.attrs.get("src"))
        {
            out.push_str(src);
        }
        out.push_str(&el.text);
        for child in &el.children {
            collect(child, out);
        }
    }
    let Ok(elements) = read::tokens(dom, false, true) else {
        return dom.to_owned();
    };
    let mut text = String::new();
    for el in elements {
        collect(&el, &mut text);
    }
    text.replace([ZW, JOINER], "")
}
