use crate::{Error, Result, blocks::touch, siyuan};
use serde_json::{Value, json};

fn invalid() -> Error {
    Error::Invalid("请选择连续的普通文字，不能跨越引用、标签、公式或其他特殊内容")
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

pub(crate) fn editable(node: &Value) -> bool {
    Span::read(std::slice::from_ref(node), 0, 0, None).is_ok()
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
    let line = Line::read(nodes, (first, start), Some((last, end)))?;
    if !line.selected() {
        return Err(invalid());
    }
    let remove = line.fully_marked(style);
    let (range, replacement) = line.replace(style, remove);
    nodes.splice(range, replacement);
    Ok(())
}

// The first/last indices count JSON children, including inline attribute
// lists. A missing end means "the rest of this paragraph", including a
// trailing attribute list that belongs to the last real text span.
struct Line<'a> {
    range: std::ops::Range<usize>,
    spans: Vec<Span<'a>>,
}
impl<'a> Line<'a> {
    fn read(
        nodes: &'a [Value],
        (first, start): (usize, usize),
        end: Option<(usize, usize)>,
    ) -> Result<Self> {
        let last = end.map_or_else(|| nodes.len().saturating_sub(1), |p| p.0);
        if first > last || last >= nodes.len() {
            return Err(invalid());
        }
        let mut spans = Vec::new();
        let mut index = first;
        while index <= last {
            let span = Span::read(
                nodes,
                index,
                if index == first { start } else { 0 },
                end.filter(|p| p.0 == index).map(|p| p.1),
            )?;
            if span.ial.is_some() && end.is_some() && index + 1 == last {
                return Err(invalid());
            }
            index += 1 + usize::from(span.ial.is_some());
            spans.push(span);
        }
        Ok(Self {
            range: first..index,
            spans,
        })
    }

    fn selected(&self) -> bool {
        self.spans.iter().any(|s| s.from != s.to)
    }

    fn fully_marked(&self, style: &str) -> bool {
        self.spans
            .iter()
            .all(|s| s.from == s.to || s.marks.contains(&style))
    }

    fn replace(self, style: &str, remove: bool) -> (std::ops::Range<usize>, Vec<Value>) {
        let mut out = Vec::with_capacity(self.range.len());
        for span in self.spans {
            span.apply(&mut out, style, remove);
        }
        (self.range, out)
    }
}

pub(crate) fn blocks(
    root: &mut Value,
    (first, start): (&[usize], usize),
    (last, end): (&[usize], usize),
    style: &str,
    now: &str,
) -> Result<()> {
    if !(2..=64).contains(&first.len())
        || first.len() != last.len()
        || (!supported(style) && style != "clear")
    {
        return Err(invalid());
    }
    let depth = first.len() - 2;
    let (left, right) = (first[depth], last[depth]);
    if first[..depth] != last[..depth] || left > right {
        return Err(Error::Invalid("选区必须位于同一层的连续段落或标题中"));
    }
    if right - left >= 500 {
        return Err(Error::Invalid("一次最多设置 500 个段落的格式"));
    }
    let parent = &first[..depth];
    if !parent.is_empty() {
        crate::paragraph::siblings(root, parent, left, right)?;
    }
    let container = crate::paragraph::touch_path(root, parent, now)?;
    let lines = container["Children"]
        .as_array_mut()
        .and_then(|array| array.get_mut(left..=right))
        .ok_or_else(invalid)?;
    let mut selection = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if !matches!(line["Type"].as_str(), Some("NodeParagraph" | "NodeHeading")) {
            return Err(invalid());
        }
        let children = match &line["Children"] {
            Value::Array(items) => items.as_slice(),
            Value::Null => &[],
            _ => return Err(invalid()),
        };
        let marker = usize::from(
            line["Type"] == "NodeHeading"
                && children
                    .first()
                    .is_some_and(|n| n["Type"] == "NodeHeadingC8hMarker"),
        );
        if children.len() == marker && i != 0 && i + left != right {
            continue;
        }
        let from = if i == 0 {
            (first[depth + 1], start)
        } else {
            (marker, 0)
        };
        let to = (i + left == right).then_some((last[depth + 1], end));
        let item = Line::read(children, from, to)?;
        if item.selected() {
            selection.push((i, item));
        }
    }
    if selection.is_empty() {
        return Err(invalid());
    }
    // Toggle the selection as a whole. A mixed selection must become uniform,
    // not invert every paragraph independently.
    let remove = selection.iter().all(|(_, line)| line.fully_marked(style));
    let replacements = selection
        .into_iter()
        .map(|(index, line)| (index, line.replace(style, remove)))
        .collect::<Vec<_>>();
    for (index, (range, fragments)) in replacements {
        let line = &mut lines[index];
        touch(line, now)?;
        line["Children"]
            .as_array_mut()
            .ok_or_else(invalid)?
            .splice(range, fragments);
    }
    Ok(())
}

/// Split one supported inline leaf and carry each neighboring span attribute
/// list with its original owner. The display offset must be a scalar boundary.
pub(crate) fn split_leaf(
    nodes: &[Value],
    index: usize,
    offset: usize,
) -> Result<(Vec<Value>, Vec<Value>)> {
    let span = Span::read(nodes, index, offset, None)?;
    let mut left = nodes[..index].to_vec();
    let mut right = Vec::new();
    if span.from == 0 {
        span.push(&mut right, span.node.clone());
    } else if span.from == span.text.len() {
        span.push(&mut left, span.node.clone());
    } else {
        span.fragment(&mut left, &span.text[..span.from], &span.marks);
        span.fragment(&mut right, &span.text[span.from..], &span.marks);
    }
    right.extend_from_slice(&nodes[index + 1 + usize::from(span.ial.is_some())..]);
    Ok((left, right))
}

// Reuse the formatting validator, including its UTF-16, CRLF and inline IAL
// rules. Keep original entity spelling outside the approved interval.
pub(crate) fn editor_text_span(
    nodes: &[Value],
    index: usize,
    start: usize,
    end: usize,
) -> Result<(&str, std::ops::Range<usize>, bool)> {
    let span = Span::read(nodes, index, start, Some(end))?;
    Ok((span.text, span.from..span.to, !span.marks.is_empty()))
}
