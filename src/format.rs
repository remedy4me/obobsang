use crate::{Error, Result, blocks::touch, siyuan};
use serde_json::{Value, json};

fn invalid() -> Error {
    Error::Invalid("请选择同一段落或标题内的普通文字，不能跨越引用、标签等特殊内容")
}

fn supported(mark: &str) -> bool {
    matches!(mark, "strong" | "em" | "s" | "mark" | "code" | "u")
}

fn scalar(text: &str, marked: bool) -> Option<(char, usize)> {
    if marked
        && let Some(rest) = text.strip_prefix('&')
        && let Some((ch, n)) = siyuan::entity(rest)
    {
        return Some((ch, n + 1));
    }
    text.chars().next().map(|ch| (ch, ch.len_utf8()))
}

// WebView offsets count displayed UTF-16 units, with CRLF rendered as a
// single newline. Keep raw byte offsets to avoid rewriting untouched entities.
pub(crate) fn boundary(text: &str, mut offset: usize, marked: bool) -> Result<usize> {
    let mut at = 0;
    while offset > 0 {
        let (ch, n) = scalar(&text[at..], marked).ok_or_else(invalid)?;
        offset = offset.checked_sub(ch.len_utf16()).ok_or_else(invalid)?;
        at += n;
        if ch == '\r'
            && let Some(('\n', n)) = scalar(&text[at..], marked)
        {
            at += n;
        }
    }
    Ok(at)
}

fn leaf(node: &Value) -> bool {
    node.get("ID").is_none()
        && (node["Properties"].is_null() || node["Properties"].is_object())
        && node["Properties"].get("id").is_none()
        && (node["Children"].is_null() || node["Children"].as_array().is_some_and(Vec::is_empty))
        && node.as_object().is_some_and(|fields| {
            !fields.keys().any(|k| {
                k.starts_with("TextMark")
                    && !matches!(k.as_str(), "TextMarkType" | "TextMarkTextContent")
            })
        })
}

struct Span<'a> {
    node: &'a Value,
    ial: Option<&'a Value>,
    marks: Vec<&'a str>,
    text: &'a str,
    from: usize,
    to: usize,
}

impl<'a> Span<'a> {
    fn read(nodes: &'a [Value], index: usize, start: usize, end: Option<usize>) -> Result<Self> {
        let node = nodes.get(index).ok_or_else(invalid)?;
        if !leaf(node) {
            return Err(invalid());
        }
        let mut marks = vec![];
        let text = match node["Type"].as_str() {
            Some("NodeText")
                if node.get("TextMarkType").is_none()
                    && node.get("TextMarkTextContent").is_none() =>
            {
                // Lute omits empty string fields on empty inline nodes.
                node.get("Data").map_or(Some(""), Value::as_str)
            }
            Some("NodeTextMark") if node.get("Data").is_none() => {
                for mark in node["TextMarkType"]
                    .as_str()
                    .ok_or_else(invalid)?
                    .split_whitespace()
                {
                    if !supported(mark) || marks.contains(&mark) {
                        return Err(invalid());
                    }
                    marks.push(mark);
                }
                if marks.is_empty() {
                    return Err(invalid());
                }
                node.get("TextMarkTextContent")
                    .map_or(Some(""), Value::as_str)
            }
            _ => None,
        }
        .ok_or_else(invalid)?;
        let marked = !marks.is_empty();
        let from = boundary(text, start, marked)?;
        let to = match end {
            Some(end) => boundary(text, end, marked)?,
            None => text.len(),
        };
        if from > to {
            return Err(invalid());
        }
        // Lute pairs a styled span with a following inline attribute list.
        // Treat this as one unit, including when it trails the last selection.
        let ial = nodes
            .get(index + 1)
            .filter(|v| v["Type"] == "NodeKramdownSpanIAL");
        if let Some(ial) = ial
            && (!leaf(ial)
                || !node["Properties"].is_object()
                || !ial["Data"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("{:") && s.ends_with('}'))
                || nodes
                    .get(index + 2)
                    .is_some_and(|n| n["Type"] == "NodeKramdownSpanIAL"))
        {
            return Err(invalid());
        }
        Ok(Self {
            node,
            ial,
            marks,
            text,
            from,
            to,
        })
    }

    fn push(&self, out: &mut Vec<Value>, node: Value) {
        out.push(node);
        if let Some(ial) = self.ial {
            out.push(ial.clone());
        }
    }

    fn fragment(&self, out: &mut Vec<Value>, raw: &str, marks: &[&str]) {
        if raw.is_empty() {
            return;
        }
        let mut node = self.node.clone();
        // Convert between escaped TextMark and literal NodeText only at a
        // type change. Preserve properties and extension fields on each split.
        if marks.is_empty() {
            if !self.marks.is_empty() {
                let fields = node.as_object_mut().unwrap();
                fields.remove("TextMarkType");
                fields.remove("TextMarkTextContent");
                node["Type"] = json!("NodeText");
                node["Data"] = Value::String(siyuan::decode_entities(raw));
            } else {
                node["Data"] = json!(raw);
            }
        } else {
            if self.marks.is_empty() {
                node.as_object_mut().unwrap().remove("Data");
                node["Type"] = json!("NodeTextMark");
                node["TextMarkTextContent"] = Value::String(siyuan::encode_mark(raw));
            } else {
                node["TextMarkTextContent"] = json!(raw);
            }
            if self.marks != marks {
                node["TextMarkType"] = Value::String(marks.join(" "));
            }
        }
        self.push(out, node);
    }

    fn apply(&self, out: &mut Vec<Value>, style: &str, remove: bool) {
        let mut marks = self.marks.clone();
        if style == "clear" {
            marks.clear();
        } else if remove {
            marks.retain(|&m| m != style);
        } else if !marks.contains(&style) {
            marks.push(style);
        }
        if self.from == self.to || marks == self.marks {
            self.push(out, self.node.clone());
            return;
        }
        self.fragment(out, &self.text[..self.from], &self.marks);
        self.fragment(out, &self.text[self.from..self.to], &marks);
        self.fragment(out, &self.text[self.to..], &self.marks);
    }
}

pub(crate) fn format(
    root: &mut Value,
    path: &[usize],
    start: usize,
    end: usize,
    style: &str,
    now: &str,
) -> Result<()> {
    let (&index, parent) = path.split_last().ok_or_else(invalid)?;
    apply(root, parent, (index, start), (index, end), style, now, true)
}

pub(crate) fn range(
    root: &mut Value,
    parent: &[usize],
    first: (usize, usize),
    last: (usize, usize),
    style: &str,
    now: &str,
) -> Result<()> {
    apply(root, parent, first, last, style, now, false)
}

fn apply(
    root: &mut Value,
    path: &[usize],
    (first, start): (usize, usize),
    (last, end): (usize, usize),
    style: &str,
    now: &str,
    allow_cell: bool,
) -> Result<()> {
    if path.is_empty()
        || path.len() >= 64
        || first > last
        || (!supported(style) && style != "clear")
    {
        return Err(invalid());
    }
    let mut parent = root;
    for &i in path {
        parent = parent
            .get_mut("Children")
            .and_then(|n| n.get_mut(i))
            .ok_or_else(invalid)?;
        if !allow_cell && parent["Type"] == "NodeTable" {
            return Err(invalid());
        }
        touch(parent, now)?;
    }
    if !(matches!(
        parent["Type"].as_str(),
        Some("NodeParagraph" | "NodeHeading")
    ) || allow_cell && parent["Type"] == "NodeTableCell")
    {
        return Err(invalid());
    }
    let nodes = parent["Children"].as_array_mut().ok_or_else(invalid)?;
    if last >= nodes.len() {
        return Err(invalid());
    }
    let mut spans = Vec::new();
    let mut index = first;
    let mut selected = false;
    let mut remove = true;
    while index <= last {
        let span = Span::read(
            nodes,
            index,
            if index == first { start } else { 0 },
            (index == last).then_some(end),
        )?;
        if span.from != span.to {
            selected = true;
            remove &= span.marks.contains(&style);
        }
        if span.ial.is_some() && index + 1 == last {
            return Err(invalid());
        }
        index += 1 + usize::from(span.ial.is_some());
        spans.push(span);
    }
    if !selected {
        return Err(invalid());
    }
    let mut out = Vec::with_capacity(index - first);
    for span in spans {
        span.apply(&mut out, style, remove);
    }
    nodes.splice(first..index, out);
    Ok(())
}
