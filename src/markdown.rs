use crate::{Result, Store, rich_table, rich_title, siyuan::decode_entities};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::Value;

impl Store {
    /// Export the current version, without replacing the plain search index or
    /// materializing a block tree for notes that still contain Markdown source.
    pub fn markdown(&self, id: i64) -> Result<String> {
        let note = self.get(id)?;
        let mut title = escape(&note.title);
        let body = if note.structured {
            let root = self.document(id, note.revision)?;
            if root.get("DocumentTitle").is_some()
                && let Some(source) = rich_title::read(&root)?
            {
                title = source.nodes.iter().map(rich_inline).collect();
                title.retain(|ch| ch != '\u{200b}');
            }
            render(&root)
        } else {
            note.body
        };
        // An ATX heading must stay on one line. Trailing space-separated
        // hashes otherwise disappear as Markdown closing delimiters.
        let mut title = title.replace("\r\n", " ").replace(['\r', '\n'], " ");
        let end = title.trim_end();
        let hashes = end.trim_end_matches('#');
        if hashes != end && (hashes.is_empty() || hashes.ends_with(char::is_whitespace)) {
            title.insert(hashes.len(), '\\');
        }
        Ok(format!("# {title}\n\n{body}"))
    }
}

fn children(node: &Value) -> &[Value] {
    node["Children"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn kind(node: &Value) -> &str {
    node["Type"].as_str().unwrap_or_default()
}

fn data(node: &Value) -> &str {
    node["Data"].as_str().unwrap_or_default()
}

fn child_text<'a>(node: &'a Value, name: &str) -> &'a str {
    children(node)
        .iter()
        .find(|n| kind(n) == name)
        .map(data)
        .unwrap_or_default()
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '\\' | '[' | ']' | '*' | '_' | '`' | '~' | '$' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

fn link(label: &str, url: &str, title: &str, image: bool) -> String {
    let url = url.trim();
    let decoded = decode_entities(url);
    let prefix = decoded.split(['/', '?', '#']).next().unwrap_or_default();
    if url.is_empty()
        || url.chars().any(char::is_control)
        || prefix.split_once(':').is_some_and(|(scheme, _)| {
            !matches!(
                scheme.to_ascii_lowercase().as_str(),
                "http" | "https" | "mailto" | "siyuan" | "tel"
            )
        })
    {
        return label.to_owned();
    }
    let dest = url
        .replace('&', "&amp;")
        .replace(' ', "%20")
        .replace('(', "%28")
        .replace(')', "%29")
        .replace('<', "%3C")
        .replace('>', "%3E")
        .replace('\\', "%5C");
    let suffix = if title.is_empty() {
        String::new()
    } else {
        format!(
            " \"{}\"",
            title
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace(['\r', '\n'], " ")
        )
    };
    let bang = if image { "!" } else { "" };
    format!("{bang}[{label}]({dest}{suffix})")
}

// Choose a delimiter longer than every run of backticks inside the content.
fn ticks(text: &str, minimum: usize) -> String {
    let longest = text
        .as_bytes()
        .split(|b| *b != b'`')
        .map(<[u8]>::len)
        .max()
        .unwrap_or(0);
    "`".repeat(minimum.max(longest + 1))
}

fn code_span(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let delim = ticks(text, 1);
    let pad = if text.starts_with('`')
        || text.ends_with('`')
        || (text.starts_with(' ') && text.ends_with(' ') && !text.trim().is_empty())
    {
        " "
    } else {
        ""
    };
    format!("{delim}{pad}{text}{pad}{delim}")
}

fn annotation(label: &str, dest: &str) -> String {
    if !crate::pdf::valid_reference(dest) {
        return label.to_owned();
    }
    link(
        if label.is_empty() {
            "PDF 批注"
        } else {
            label
        },
        dest,
        "",
        false,
    )
}

fn mark(node: &Value, rich: bool) -> String {
    let types = node["TextMarkType"].as_str().unwrap_or_default();
    let has = |name: &str| types.split_whitespace().any(|t| t == name);
    let field = if has("inline-math") {
        "TextMarkInlineMathContent"
    } else {
        "TextMarkTextContent"
    };
    let raw = node[field].as_str().unwrap_or_default();
    // Lute stores entities in mark fields, but not NodeText or display
    // equations. Decode exactly once before choosing Markdown delimiters.
    let decoded = decode_entities(raw)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let text = decoded.as_str();
    let mut value = if has("inline-math") {
        if rich {
            text.split('\n')
                .map(|line| format!("${}$", line.replace('&', "&amp;").replace('<', "&lt;")))
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            format!("${text}$")
        }
    } else if has("code") {
        // Close the span before a table line break so <br> is not
        // displayed as part of the code itself.
        text.split('\n')
            .map(code_span)
            .collect::<Vec<_>>()
            .join("\n")
    } else if has("tag") {
        format!("#{}#", escape(text))
    } else {
        escape(text)
    };
    if has("block-ref")
        && let Some(id) = node["TextMarkBlockRefID"].as_str()
    {
        if value.is_empty() {
            value = escape(id)
        }
        value = link(&value, &format!("siyuan://blocks/{id}"), "", false);
    } else if has("file-annotation-ref")
        && let Some(dest) = node["TextMarkFileAnnotationRefID"].as_str()
    {
        value = annotation(&value, dest);
    } else if has("a")
        && let Some(dest) = node["TextMarkAHref"].as_str()
    {
        value = link(
            &value,
            dest,
            node["TextMarkATitle"].as_str().unwrap_or_default(),
            false,
        );
    }
    for (ty, open, close) in [
        ("strong", "**", "**"),
        ("em", "*", "*"),
        ("s", "~~", "~~"),
        ("mark", "==", "=="),
        ("kbd", "<kbd>", "</kbd>"),
        ("u", "<u>", "</u>"),
        ("sub", "<sub>", "</sub>"),
        ("sup", "<sup>", "</sup>"),
    ] {
        if has(ty) && !value.trim().is_empty() {
            let left = value.len() - value.trim_start().len();
            let right = value.trim_end().len();
            value.insert_str(right, close);
            value.insert_str(left, open);
        }
    }
    value
}

fn code_block(node: &Value) -> String {
    let text = child_text(node, "NodeCodeBlockCode");
    let delim = ticks(text, 3);
    let info = children(node)
        .iter()
        .find(|n| kind(n) == "NodeCodeBlockFenceInfoMarker");
    let language = node["CodeBlockInfo"]
        .as_str()
        .or_else(|| info?["CodeBlockInfo"].as_str())
        .and_then(|s| STANDARD.decode(s).ok())
        .and_then(|v| String::from_utf8(v).ok())
        .unwrap_or_else(|| info.map(data).unwrap_or_default().into());
    let language = language
        .split_whitespace()
        .next()
        .filter(|s| !s.contains('`'))
        .unwrap_or_default();
    let ending = if text.ends_with('\n') { "" } else { "\n" };
    format!("{delim}{language}\n{text}{ending}{delim}")
}

/// Newer Lute versions persist the marker byte, which takes precedence
/// over the legacy boolean. Preserve custom ASCII states such as [-].
pub(crate) fn task_prefix(item: &Value, list_task: bool, checked: char) -> String {
    let marker = children(item)
        .iter()
        .find(|n| kind(n) == "NodeTaskListItemMarker");
    let value = if let Some(marker) = marker {
        match marker["TaskListItemMarker"].as_u64() {
            Some(88 | 120) => checked,
            Some(ascii @ 32..=126) => ascii as u8 as char,
            _ => match data(marker).as_bytes() {
                [b'[', b'x' | b'X', b']'] => checked,
                [b'[', c @ 32..=126, b']'] => *c as char,
                _ if marker["TaskListItemChecked"] == true => checked,
                _ => ' ',
            },
        }
    } else if list_task || item["ListData"]["Typ"] == 3 {
        if item["ListData"]["Checked"] == true {
            checked
        } else {
            ' '
        }
    } else {
        return String::new();
    };
    format!("[{value}] ")
}

fn list(node: &Value) -> String {
    let mut lines = Vec::new();
    let list = &node["ListData"];
    let mut number = list["Start"].as_u64().unwrap_or(1);
    for item in children(node) {
        let details = &item["ListData"];
        let ty = details["Typ"].as_u64().or_else(|| list["Typ"].as_u64());
        let marker = if ty == Some(1) {
            let current = details["Num"].as_u64().unwrap_or(number);
            number = current.saturating_add(1);
            format!("{current}. ")
        } else {
            "- ".into()
        };
        let task = task_prefix(item, ty == Some(3), 'x');
        let indent = " ".repeat(marker.len());
        let body = join(item, "\n").replace('\n', &format!("\n{indent}"));
        lines.push(format!("{marker}{task}{body}"));
    }
    lines.join("\n")
}

// Only visible inline data belongs in titles and table projections.
// Never copy arbitrary HTML, style declarations, memo contents or IAL.
fn rich_inline(node: &Value) -> String {
    match kind(node) {
        "NodeBr" | "NodeHardBreak" | "NodeSoftBreak" => "\n".into(),
        "NodeTextMark" => mark(node, true),
        "NodeHTMLEntity" => escape(&decode_entities(data(node))),
        "NodeEmojiUnicode" => escape(data(node)),
        "NodeEmojiImg" => escape(child_text(node, "NodeEmojiAlias")),
        "NodeImage" | "NodeLink" => render(node),
        "NodeKramdownSpanIAL" | "NodeKramdownBlockIAL" => String::new(),
        k if k.ends_with("Marker") => String::new(),
        _ if !children(node).is_empty() => children(node).iter().map(rich_inline).collect(),
        "NodeText"
        | "NodeBackslashContent"
        | "NodeEmojiAlias"
        | "NodeLinkText"
        | "NodeBlockRefText"
        | "NodeBlockRefDynamicText"
        | "NodeFileAnnotationRefText"
        | "NodeCodeSpanContent"
        | "NodeInlineMathContent" => escape(data(node)),
        _ => String::new(),
    }
}

// The authoritative source may be newer than the persisted projection.
// CommonMark treats SiYuan IAL, memo metadata and references as ordinary
// text. Exclude that syntax *before* accepting its simple event subset.
pub(crate) fn simple_cell(source: &str) -> Option<String> {
    use pulldown_cmark::{Event, Parser, Tag, TagEnd};
    fn unsupported(text: &str) -> bool {
        text.contains(['<', '>', '{', '}', '[', ']', '=', '`', '$', '~', '#'])
            || text.contains("((")
            || text.contains("inline-memo")
            || text.contains("TextMarkInlineMemoContent")
    }
    if unsupported(source) {
        return None;
    }
    let mut out = String::new();
    let mut list = None;
    for event in Parser::new(source) {
        match event {
            Event::Start(Tag::Paragraph) => {}
            Event::Start(Tag::List(first)) if list.is_none() => list = Some(first),
            Event::End(TagEnd::List(_)) => list = None,
            Event::Start(Tag::Item) => match list.as_mut()? {
                Some(number) => {
                    out.push_str(&format!("{number}. "));
                    *number += 1;
                }
                None => out.push_str("- "),
            },
            Event::End(TagEnd::Item | TagEnd::Paragraph) => {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            Event::HardBreak | Event::SoftBreak => out.push('\n'),
            Event::Start(Tag::Strong) | Event::End(TagEnd::Strong) => out.push_str("**"),
            Event::Start(Tag::Emphasis) | Event::End(TagEnd::Emphasis) => out.push('*'),
            Event::Text(text) if !unsupported(&text) => out.push_str(&escape(&text)),
            _ => return None,
        }
    }
    if out.ends_with('\n') {
        out.pop();
    }
    Some(out)
}

fn cell_markdown(cell: &Value) -> String {
    let body = if let Some(source) = rich_table::source(cell) {
        simple_cell(source).unwrap_or_else(|| {
            let projection: String = children(cell).iter().map(rich_inline).collect();
            if projection.trim().is_empty() {
                "[富文本单元格，详见 .sy]".into()
            } else {
                projection
            }
        })
    } else {
        join(cell, "")
    };
    body.replace("\r\n", "\n")
        .replace(['\r', '\n'], "<br>")
        .replace('|', "\\|")
}

fn table(node: &Value) -> String {
    let mut rows = Vec::new();
    let mut width = 0;
    for child in children(node) {
        let group = if kind(child) == "NodeTableHead" {
            children(child)
        } else {
            std::slice::from_ref(child)
        };
        for row in group {
            let cells: Vec<_> = children(row).iter().map(cell_markdown).collect();
            width = width.max(cells.len());
            rows.push(format!("| {} |", cells.join(" | ")));
        }
    }
    if width > 0 {
        let align: Vec<_> = (0..width)
            .map(|i| match node["TableAligns"][i].as_i64() {
                Some(1) => ":---",
                Some(2) => ":---:",
                Some(3) => "---:",
                _ => "---",
            })
            .collect();
        rows.insert(1, format!("| {} |", align.join(" | ")));
    }
    rows.join("\n")
}

fn join(node: &Value, separator: &str) -> String {
    let mut out = String::new();
    for child in children(node) {
        let part = render(child);
        if !part.is_empty() {
            if !out.is_empty() {
                out.push_str(separator);
            }
            out.push_str(&part);
        }
    }
    out
}

pub(crate) fn render(node: &Value) -> String {
    match kind(node) {
        "NodeDocument" | "NodeSuperBlock" | "NodeTabItem" | "NodeTabs" => join(node, "\n\n"),
        "NodeHeading" => format!(
            "{} {}",
            "#".repeat(node["HeadingLevel"].as_u64().unwrap_or(1).clamp(1, 6) as usize),
            join(node, "")
        ),
        "NodeTextMark" => mark(node, false),
        "NodeFileAnnotationRef" => annotation(
            &escape(child_text(node, "NodeFileAnnotationRefText")),
            child_text(node, "NodeFileAnnotationRefID"),
        ),
        "NodeImage" | "NodeLink" => link(
            &escape(child_text(node, "NodeLinkText")),
            child_text(node, "NodeLinkDest"),
            child_text(node, "NodeLinkTitle"),
            kind(node) == "NodeImage",
        ),
        "NodeCodeBlock" => code_block(node),
        "NodeMathBlock" => format!("$$\n{}\n$$", child_text(node, "NodeMathBlockContent")),
        "NodeList" => list(node),
        "NodeTable" => table(node),
        "NodeBlockquote" | "NodeCallout" => {
            format!("> {}", join(node, "\n\n").replace('\n', "\n> "))
        }
        "NodeBr" | "NodeHardBreak" => "  \n".into(),
        "NodeSoftBreak" => "\n".into(),
        "NodeThematicBreak" => "---".into(),
        "NodeKramdownSpanIAL" | "NodeKramdownBlockIAL" => String::new(),
        k if k.ends_with("Marker") => String::new(),
        _ if !children(node).is_empty() => join(node, ""),
        _ => escape(data(node)),
    }
}
